use crate::{
    live::Gate,
    task::validate_commands,
    visual::{Rect, png},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    task::JoinHandle,
    time::sleep,
};

#[derive(Debug)]
pub struct Redirect(pub String);
impl std::fmt::Display for Redirect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("operator_redirect")
    }
}
impl std::error::Error for Redirect {}

#[derive(Default)]
struct State {
    paused: bool,
    stopped: bool,
    pending: Option<String>,
    phase: &'static str,
    action: String,
    target: Option<Rect>,
    focus: Option<Rect>,
    error: Option<String>,
    replay: Option<tokio::sync::mpsc::Sender<String>>,
    answer: Option<String>,
}
#[derive(Clone, Default)]
pub struct Control(Arc<Mutex<State>>);

pub struct Companion {
    pub control: Control,
    server: JoinHandle<()>,
}
impl Drop for Companion {
    fn drop(&mut self) {
        self.server.abort();
    }
}
impl Companion {
    pub async fn start(gate: Gate, dir: &Path, interactive: bool) -> Result<Self> {
        let mut child = Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/companion/server.mjs"
            ))
            .env_remove("VISION_TOKEN")
            .env_remove("ARGENT_AUTH_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("companion_start_failed")?;
        let mut input = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut output = child.stdin.take().unwrap();
        let url = input.next_line().await?.context("companion_start_failed")?;
        let control = Control::default();
        {
            let mut state = control.0.lock().unwrap();
            state.phase = "ready";
            state.paused = true;
        }
        eprintln!("Companion {url}");
        let handle = control.clone();
        let stop = dir.join("stop");
        let server = tokio::spawn(async move {
            let serve = async {
                while let Some(line) = input.next_line().await? {
                    let req: Value = serde_json::from_str(&line)?;
                    let action = req["action"].as_str().context("invalid_control")?;
                    let mut reply = if action == "frame" {
                        handle
                            .frame(&gate, interactive, req["seq"].as_u64())
                            .await?
                    } else {
                        match handle.command(action, req["text"].as_str(), interactive) {
                            Ok(()) => {
                                if action == "stop" {
                                    std::fs::write(&stop, "")?;
                                }
                                json!({"ok":true})
                            }
                            Err(e) => json!({"error":crate::report::reason(&e)}),
                        }
                    };
                    reply["request"] = req["request"].clone();
                    let mut bytes = serde_json::to_vec(&reply)?;
                    bytes.push(b'\n');
                    output.write_all(&bytes).await?;
                }
                bail!("companion_disconnected")
            };
            let result: Result<()> = serve.await;
            if let Err(e) = result {
                handle.0.lock().unwrap().error = Some(crate::report::reason(&e));
            }
            drop(child);
        });
        Ok(Self { control, server })
    }
}
impl Control {
    pub fn enable_replay(&self, sender: tokio::sync::mpsc::Sender<String>) {
        self.0.lock().unwrap().replay = Some(sender);
    }
    pub fn answer(&self, value: &str) {
        self.0.lock().unwrap().answer = Some(value.into());
    }
    async fn frame(&self, gate: &Gate, interactive: bool, seq: Option<u64>) -> Result<Value> {
        let (frame, mut data) = {
            let s = self.0.lock().unwrap();
            let guarded = matches!(s.phase, "preview" | "checking" | "planning");
            let (frame, changed) = gate.preview(if guarded { s.target } else { None })?;
            let data = json!({
                "seq":frame.seq,"phase":s.phase,"action":s.action,"target":s.target,"focus":s.focus,
                "paused":s.paused,"pending":s.pending.is_some(),"interactive":interactive,
                "replay":s.replay.is_some(),"answer":s.answer,"changed":changed
            });
            (frame, data)
        };
        if seq != Some(frame.seq) {
            // 只按需编码最新帧，缩图不占用采集线程或帧缓冲锁。
            data["image"] = tokio::task::spawn_blocking(move || -> Result<Value> {
                let img = frame.pixels.as_ref();
                let (w, h) = img.dimensions();
                let scale = (540.0 / w as f64).min(960.0 / h as f64);
                let bytes = if scale < 1.0 {
                    let dim = |x| (x as f64 * scale).round().max(1.) as u32;
                    png(&image::imageops::thumbnail(img, dim(w), dim(h)))?
                } else {
                    png(img)?
                };
                Ok(json!(STANDARD.encode(bytes)))
            })
            .await??;
        }
        Ok(data)
    }
    fn command(&self, action: &str, text: Option<&str>, interactive: bool) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        ensure!(!s.stopped, "stop_requested");
        ensure!(s.phase != "finished", "session_finished");
        match action {
            "stop" => s.stopped = true,
            "pause" if interactive => s.paused = true,
            "resume" if interactive || s.phase == "ready" => s.paused = false,
            "question" if !interactive => {
                let question = text.context("invalid_task")?.trim();
                ensure!(
                    !question.is_empty() && question.len() <= 2048,
                    "invalid_task"
                );
                s.replay
                    .as_ref()
                    .context("observation_not_started")?
                    .try_send(question.to_owned())
                    .context("question_pending")?;
                s.answer = None;
            }
            "say" if interactive => {
                ensure!(s.pending.is_none(), "instruction_pending");
                let task = text.context("invalid_task")?.trim();
                ensure!(!task.is_empty() && task.len() <= 2048, "invalid_task");
                validate_commands(task)?;
                s.pending = Some(task.to_owned());
                s.paused = false;
            }
            _ => bail!("invalid_control"),
        }
        Ok(())
    }
    pub fn show(
        &self,
        phase: &'static str,
        action: &str,
        target: Option<Rect>,
        focus: Option<Rect>,
    ) {
        let mut s = self.0.lock().unwrap();
        s.phase = phase;
        s.action = action.to_owned();
        s.target = target;
        s.focus = focus;
    }
    pub fn focus(&self, rect: Rect) {
        self.0.lock().unwrap().focus = Some(rect);
    }
    pub fn phase(&self, phase: &'static str) {
        self.0.lock().unwrap().phase = phase;
    }
    fn check(s: &mut State) -> Result<()> {
        if let Some(error) = &s.error {
            bail!("{error}")
        }
        ensure!(!s.stopped, "stop_requested");
        if let Some(task) = s.pending.take() {
            return Err(Redirect(task).into());
        }
        Ok(())
    }
    pub async fn interruption(&self) -> anyhow::Error {
        loop {
            if let Err(e) = Self::check(&mut self.0.lock().unwrap()) {
                return e;
            }
            sleep(Duration::from_millis(30)).await;
        }
    }
    pub async fn wait(&self) -> Result<()> {
        self.wait_for_resume(false).await
    }
    pub async fn finish(&self) -> Result<()> {
        self.wait_for_resume(true).await
    }
    async fn wait_for_resume(&self, finishing: bool) -> Result<()> {
        loop {
            {
                let mut s = self.0.lock().unwrap();
                Self::check(&mut s)?;
                if !s.paused {
                    // 最后一次取指令和关闭入口必须原子完成，否则已确认的插话会落在两者之间。
                    if finishing {
                        s.phase = "finished";
                    }
                    return Ok(());
                }
            }
            sleep(Duration::from_millis(30)).await;
        }
    }
    pub async fn preview(&self, action: &str, rect: Option<Rect>) -> Result<()> {
        self.show("preview", action, rect, None);
        sleep(Duration::from_millis(750)).await;
        self.wait().await?;
        self.phase("checking");
        Ok(())
    }
    // 与接管请求共用同一把锁，明确区分尚可阻止的动作和已经交给设备的动作。
    pub fn commit(&self) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        Self::check(&mut s)?;
        ensure!(!s.paused, "operator_paused");
        s.phase = "sent";
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn finish_consumes_redirect_or_closes_input() {
        let control = Control::default();
        control.command("say", Some("确认打开"), true).unwrap();
        let redirect = control
            .finish()
            .await
            .unwrap_err()
            .downcast::<Redirect>()
            .unwrap();
        assert_eq!(redirect.0, "确认打开");
        control.finish().await.unwrap();
        let rejected = control.command("say", Some("确认打开"), true).unwrap_err();
        assert_eq!(rejected.to_string(), "session_finished");
    }
}
