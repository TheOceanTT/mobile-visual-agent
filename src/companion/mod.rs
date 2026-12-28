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

#[derive(Debug)]
pub enum Interrupt {
    Refresh,
    Temporary(String),
}
impl std::fmt::Display for Interrupt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("session_interrupted")
    }
}
impl std::error::Error for Interrupt {}

enum Instruction {
    Replace(String),
    Temporary(String),
}

#[derive(Default)]
struct State {
    vision: bool,
    save: Option<bool>,
    paused: bool,
    stopped: bool,
    pending: Option<Instruction>,
    session: bool,
    model: bool,
    temporary: bool,
    refresh: bool,
    answering: bool,
    monitoring: bool,
    event: Option<Value>,
    readings: Option<String>,
    phase: &'static str,
    action: String,
    approval: Option<String>,
    generation: u64,
    target: Option<Rect>,
    focus: Option<Rect>,
    error: Option<String>,
    replay: Option<tokio::sync::mpsc::Sender<String>>,
    answer: Option<String>,
}
#[derive(Clone, Default)]
pub struct Control {
    state: Arc<Mutex<State>>,
    wake: Arc<tokio::sync::Notify>,
}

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
            .env_remove("GEMINI_API_KEY")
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
            let mut state = control.state.lock().unwrap();
            state.phase = "ready";
            state.paused = true;
        }
        eprintln!("Companion {url}");
        let handle = control.clone();
        let stop = dir.join("stop");
        let server = tokio::spawn(async move {
            let serve = async {
                let mut viewers = false;
                let mut last_seq = None;
                let mut last_state = Value::Null;
                let mut tick = tokio::time::interval(Duration::from_millis(33));
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut encoding = tokio::task::JoinSet::new();
                loop {
                    // 预览只编码最新一帧，接管指令不会排在图片编码队列后面。
                    let line = tokio::select! {
                        biased;
                        line = input.next_line() => match line? {
                            Some(line) => line,
                            None => break,
                        },
                        result = encoding.join_next(), if !encoding.is_empty() => {
                            let (mut data, image): (Value, String) = result.unwrap()??;
                            last_seq = data["seq"].as_u64();
                            last_state = data.clone();
                            data["image"] = json!(image);
                            send(&mut output, &data).await?;
                            continue;
                        }
                        _ = tick.tick(), if viewers && encoding.is_empty() => {
                            let (frame, data) = handle.snapshot(&gate, interactive)?;
                            if Some(frame.seq) != last_seq {
                                encoding.spawn_blocking(move || -> Result<_> {
                                    Ok((data, thumbnail(&frame)?))
                                });
                            } else if data != last_state {
                                send(&mut output, &data).await?;
                                last_state = data;
                            }
                            continue;
                        }
                    };
                    let req: Value = serde_json::from_str(&line)?;
                    let action = req["action"].as_str().context("invalid_control")?;
                    // 先关闭派发门禁，等本机服务写完 HTTP 回执再唤醒退出路径。
                    if action == "stopFlushed" && req["request"].is_null() {
                        std::fs::write(&stop, "")?;
                        handle.wake.notify_one();
                        continue;
                    }
                    if action == "viewers" && req["request"].is_null() {
                        viewers = req["active"] == true;
                        last_seq = None;
                        continue;
                    }
                    let mut reply = if action == "frame" {
                        handle
                            .frame(&gate, interactive, req["seq"].as_u64())
                            .await?
                    } else {
                        match handle.command(action, req["text"].as_str(), interactive) {
                            Ok(()) if action == "stop" => json!({"ok":true,"stopping":true}),
                            Ok(()) => json!({"ok":true}),
                            Err(e) => json!({"error":crate::report::reason(&e)}),
                        }
                    };
                    reply["request"] = req["request"].clone();
                    send(&mut output, &reply).await?;
                }
                bail!("companion_disconnected")
            };
            let result: Result<()> = serve.await;
            if let Err(e) = result {
                handle.state.lock().unwrap().error = Some(crate::report::reason(&e));
                handle.wake.notify_one();
            }
            drop(child);
        });
        Ok(Self { control, server })
    }
}
async fn send(output: &mut tokio::process::ChildStdin, data: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(data)?;
    bytes.push(b'\n');
    output.write_all(&bytes).await?;
    Ok(())
}

fn thumbnail(frame: &crate::live::Frame) -> Result<String> {
    let img = frame.pixels.as_ref();
    let (w, h) = img.dimensions();
    let scale = (540.0 / w as f64).min(960.0 / h as f64);
    let bytes = if scale < 1.0 {
        let dim = |x| (x as f64 * scale).round().max(1.) as u32;
        png(&image::imageops::thumbnail(img, dim(w), dim(h)))?
    } else {
        png(img)?
    };
    Ok(STANDARD.encode(bytes))
}

impl Control {
    pub fn enable_replay(&self, sender: tokio::sync::mpsc::Sender<String>) {
        self.state.lock().unwrap().replay = Some(sender);
    }
    pub fn answer(&self, value: &str) {
        let mut s = self.state.lock().unwrap();
        s.answer = Some(value.into());
        s.answering = false;
    }
    pub fn start_session(&self, model: bool) {
        let mut s = self.state.lock().unwrap();
        s.session = true;
        s.model = model;
    }
    pub fn monitoring(&self) -> bool {
        self.state.lock().unwrap().monitoring
    }
    pub fn event(&self, event: Value) {
        self.state.lock().unwrap().event = Some(event);
    }
    pub fn complete_temporary(&self, readings: &[Value]) {
        let mut s = self.state.lock().unwrap();
        s.temporary = false;
        s.paused = true;
        s.phase = "suspended";
        s.readings = Some(
            readings
                .iter()
                .map(|r| {
                    format!(
                        "{} {}",
                        crate::driver::text(r, "label"),
                        crate::driver::text(r, "value")
                    )
                })
                .collect::<Vec<_>>()
                .join(" · "),
        );
        s.action.clear();
        s.target = None;
        s.focus = None;
    }
    fn snapshot(&self, gate: &Gate, interactive: bool) -> Result<(Arc<crate::live::Frame>, Value)> {
        let (frame, data) = {
            let s = self.state.lock().unwrap();
            let guarded = matches!(s.phase, "approval" | "preview" | "checking" | "planning");
            let (frame, changed) = gate.preview(if guarded { s.target } else { None })?;
            let data = json!({
                "seq":frame.seq,"phase":s.phase,"action":s.action,"target":s.target,"approval":s.approval,"focus":s.focus,
                "paused":s.paused,"pending":s.pending.is_some(),"interactive":interactive,
                "vision":s.vision,"session":s.session,"model":s.model,"temporary":s.temporary,
                "monitoring":s.monitoring,"answering":s.answering,"event":s.event,"readings":s.readings,
                "replay":s.replay.is_some(),"answer":s.answer,"changed":changed
            });
            (frame, data)
        };
        Ok((frame, data))
    }
    async fn frame(&self, gate: &Gate, interactive: bool, seq: Option<u64>) -> Result<Value> {
        let (frame, mut data) = self.snapshot(gate, interactive)?;
        if seq != Some(frame.seq) {
            data["image"] = json!(tokio::task::spawn_blocking(move || thumbnail(&frame)).await??);
        }
        Ok(data)
    }
    fn command(&self, action: &str, text: Option<&str>, interactive: bool) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        ensure!(!s.stopped, "stop_requested");
        ensure!(
            s.phase != "finished" || action == "stop",
            "session_finished"
        );
        match action {
            "stop" => s.stopped = true,
            "saveCase" | "discardCase"
                if s.vision && s.phase == "saveCase" && s.save.is_none() && !s.paused =>
            {
                s.save = Some(action == "saveCase");
            }
            "approve" if interactive => {
                ensure!(
                    s.phase == "approval"
                        && !s.paused
                        && !s.refresh
                        && s.pending.is_none()
                        && s.approval.is_some()
                        && s.approval.as_deref() == text,
                    "invalid_approval"
                );
                s.approval = None;
            }
            "pause" if interactive => {
                s.generation += 1;
                s.paused = true;
                s.refresh = s.refresh
                    || s.session
                        && matches!(
                            s.phase,
                            "locating" | "planning" | "approval" | "preview" | "checking"
                        );
            }
            "resume" if interactive || s.phase == "ready" => {
                ensure!(!s.answering, "question_pending");
                s.paused = false;
            }
            "watch" | "unwatch" if s.session && s.replay.is_some() => {
                s.monitoring = action == "watch";
            }
            "question" if !interactive || s.session => {
                ensure!(!s.answering, "question_pending");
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
                if s.session {
                    s.generation += 1;
                    s.answering = true;
                    s.paused = true;
                    s.refresh = s.refresh
                        || matches!(
                            s.phase,
                            "locating" | "planning" | "approval" | "preview" | "checking"
                        );
                }
            }
            "temporary" | "say" if interactive && !s.vision => {
                ensure!(!s.answering, "question_pending");
                ensure!(s.pending.is_none(), "instruction_pending");
                let task = text.context("invalid_task")?.trim();
                ensure!(!task.is_empty() && task.len() <= 2048, "invalid_task");
                let instruction = if action == "temporary" {
                    ensure!(s.session && !s.temporary, "temporary_unavailable");
                    if !s.model {
                        validate_commands(task)?;
                    }
                    Instruction::Temporary(task.to_owned())
                } else {
                    validate_commands(task)?;
                    Instruction::Replace(task.to_owned())
                };
                s.generation += 1;
                s.pending = Some(instruction);
                s.paused = false;
            }
            _ => bail!("invalid_control"),
        }
        if action != "stop" {
            self.wake.notify_one();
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
        let mut s = self.state.lock().unwrap();
        s.approval = None;
        s.phase = phase;
        s.readings = None;
        s.action = action.to_owned();
        s.target = target;
        s.focus = focus;
    }
    pub fn focus(&self, rect: Rect) {
        self.state.lock().unwrap().focus = Some(rect);
    }
    pub fn phase(&self, phase: &'static str) {
        self.state.lock().unwrap().phase = phase;
    }
    fn check(s: &mut State) -> Result<()> {
        if let Some(error) = &s.error {
            bail!("{error}")
        }
        ensure!(!s.stopped, "stop_requested");
        if let Some(task) = s.pending.take() {
            s.refresh = false;
            match task {
                Instruction::Replace(text) => {
                    s.session = false;
                    s.temporary = false;
                    s.replay = None;
                    return Err(Redirect(text).into());
                }
                Instruction::Temporary(text) => {
                    s.temporary = true;
                    return Err(Interrupt::Temporary(text).into());
                }
            }
        }
        if std::mem::take(&mut s.refresh) {
            return Err(Interrupt::Refresh.into());
        }
        Ok(())
    }
    pub async fn interruption(&self) -> anyhow::Error {
        loop {
            if let Err(e) = Self::check(&mut self.state.lock().unwrap()) {
                return e;
            }
            self.wake.notified().await;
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
                let mut s = self.state.lock().unwrap();
                Self::check(&mut s)?;
                if !s.paused {
                    // 最后一次取指令和关闭入口必须原子完成，否则已确认的插话会落在两者之间。
                    if finishing {
                        s.phase = "finished";
                    }
                    return Ok(());
                }
            }
            self.wake.notified().await;
        }
    }
    pub fn vision(&self) {
        self.state.lock().unwrap().vision = true;
    }
    pub async fn confirm_save(&self) -> Result<bool> {
        self.show("saveCase", "", None, None);
        loop {
            {
                let mut s = self.state.lock().unwrap();
                Self::check(&mut s)?;
                if let Some(save) = s.save {
                    return Ok(save);
                }
            }
            self.wake.notified().await;
        }
    }
    pub fn can_stream(&self) -> bool {
        let s = self.state.lock().unwrap();
        !s.paused && !s.stopped && !s.refresh && s.pending.is_none() && s.error.is_none()
    }
    pub fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    pub async fn preview(&self, action: &str, node: &crate::driver::Node) -> Result<&'static str> {
        let label = node.label("label");
        let id = node.label("identifier");
        let approval = action == "type" || crate::task::RISK.is_match(&format!("{label} {id}"));
        let fast = matches!(action, "scroll" | "swipe")
            || action == "tap"
                && ([label, id].iter().any(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "back" | "backbutton" | "返回" | "上一级"
                    )
                }) || [node.label("kind"), node.label("role")]
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case("tab")));
        self.guard_action(action, node.frame, approval, fast).await
    }

    pub async fn guard_action(
        &self,
        action: &str,
        frame: Option<Rect>,
        approval: bool,
        fast: bool,
    ) -> Result<&'static str> {
        self.show("checking", action, frame, None);
        let gate = if approval {
            {
                let mut s = self.state.lock().unwrap();
                s.phase = "approval";
                s.approval = Some(uuid::Uuid::new_v4().to_string());
            }
            loop {
                {
                    let mut s = self.state.lock().unwrap();
                    Self::check(&mut s)?;
                    if s.approval.is_none() {
                        break;
                    }
                }
                self.wake.notified().await;
            }
            "approval"
        } else if fast {
            "fast"
        } else {
            self.phase("preview");
            tokio::select! {
                e = self.interruption() => return Err(e),
                _ = sleep(Duration::from_millis(750)) => {}
            }
            "preview"
        };
        self.wait().await?;
        self.phase("checking");
        Ok(gate)
    }
    // 与接管请求共用同一把锁，明确区分尚可阻止的动作和已经交给设备的动作。
    pub fn commit_at(&self, generation: Option<u64>) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        Self::check(&mut s)?;
        ensure!(
            generation.is_none_or(|v| v == s.generation),
            "visual_interrupted"
        );
        if s.paused && s.session {
            return Err(Interrupt::Refresh.into());
        }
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
