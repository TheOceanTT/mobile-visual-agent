mod tree;
use crate::{
    live::Live,
    visual::{Rect, decode, now},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::LazyLock;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::sync::Mutex;
use tokio::{
    io::{self, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines},
    process::{Child, Command},
    time::timeout,
};

pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    #[serde(default)]
    pub frame: Option<Rect>,
    #[serde(flatten)]
    pub fields: serde_json::Map<String, Value>,
}
pub(crate) static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)密码|验证码|口令|密钥|助记词|passcode|password|secret|one.time.code").unwrap()
});
impl Node {
    pub fn input(&self) -> bool {
        self.get("editable") == true
            && self.get("password") != true
            && !self.label("kind").to_ascii_lowercase().contains("secure")
            && !self.sensitive()
    }
    pub fn sensitive(&self) -> bool {
        SENSITIVE.is_match(self.label("label")) || SENSITIVE.is_match(self.label("identifier"))
    }

    pub fn get(&self, key: &str) -> &Value {
        self.fields.get(key).unwrap_or(&Value::Null)
    }
    pub fn label(&self, key: &str) -> &str {
        self.get(key).as_str().unwrap_or("").trim()
    }
    pub fn usable(&self) -> bool {
        self.get("disabled") != true && self.get("hittable") != false
    }
}

struct Wire {
    pixels_only: bool,
    trees: tree::Trees,
    input: Lines<BufReader<Box<dyn AsyncRead + Unpin + Send>>>,
    output: Option<Box<dyn AsyncWrite + Unpin + Send>>,
}
impl Wire {
    pub async fn receive(&mut self) -> Result<Value> {
        let line = self
            .input
            .next_line()
            .await?
            .context("driver_disconnected")?;
        let v: Value = serde_json::from_str(&line).context("invalid_driver_response")?;
        if let Some(e) = v["error"].as_str() {
            bail!("{}", e)
        }
        Ok(v)
    }
    pub async fn send(&mut self, v: Value) -> Result<()> {
        if self.pixels_only {
            ensure!(
                match v["op"].as_str() {
                    Some("probe" | "visualForeground" | "streamUrl" | "capture") => true,
                    Some("perform") =>
                        v["args"].get("ref").is_none()
                            && matches!(
                                v["args"]["operation"]["action"].as_str(),
                                Some("tap" | "longPress" | "swipe" | "scroll")
                            ),
                    _ => false,
                },
                "vision_operation_forbidden"
            );
        }
        let mut bytes = serde_json::to_vec(&v)?;
        bytes.push(b'\n');
        let output = self.output.as_mut().context("driver_disconnected")?;
        output.write_all(&bytes).await?;
        output.flush().await?;
        Ok(())
    }
    pub async fn call(&mut self, op: &str, args: Value) -> Result<Value> {
        if matches!(op, "perform" | "open" | "replay") {
            self.trees.invalidate();
        }
        self.send(json!({"op":op,"args":args})).await?;
        let mut result = self.receive().await?;
        Ok(result["value"].take())
    }
}
pub struct Driver {
    wire: Option<Arc<Mutex<Wire>>>,
    pub native: Option<crate::native::Device>,
    pub live: Option<Live>,
    child: Option<Child>,
    dir: Option<std::path::PathBuf>,
    pub batch: bool,
    pub monitor: bool,
    pub library: bool,
}
impl Driver {
    pub fn native(device: crate::native::Device, dir: &Path) -> Self {
        Self {
            native: Some(device),
            wire: None,
            live: None,
            child: None,
            dir: Some(dir.into()),
            batch: false,
            monitor: false,
            library: false,
        }
    }
    pub async fn restrict_to_pixels(&self) {
        if let Some(wire) = &self.wire {
            wire.lock().await.pixels_only = true;
        }
    }
    pub fn launch(device: &str, panel: Option<&Path>, dir: &Path, id: &str) -> Result<Self> {
        let mut cmd = Command::new("node");
        cmd.arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/driver/bridge.mjs"
        ))
        .arg(device)
        .env("ARGENT_SESSION", id)
        .env("ARGENT_ARTIFACTS_DIR", dir.join("artifacts"))
        .env_remove("GEMINI_API_KEY")
        .env_remove("VISION_TOKEN")
        .env_remove("MOBILE_AGENT_CHILD_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
        // 终端中断由 Rust 处理，桥接进程收到 EOF 后仍需释放设备。
        #[cfg(unix)]
        cmd.process_group(0);
        if let Some(p) = panel {
            cmd.arg(p).arg(dir);
        }
        let mut child = cmd.spawn().context("driver_start_failed")?;
        let input: Box<dyn AsyncRead + Unpin + Send> = Box::new(child.stdout.take().unwrap());
        let output = Box::new(child.stdin.take().unwrap());
        Ok(Self {
            native: None,
            wire: Some(Arc::new(Mutex::new(Wire {
                pixels_only: false,
                trees: Default::default(),
                input: BufReader::new(input).lines(),
                output: Some(output),
            }))),
            live: None,
            child: Some(child),
            dir: Some(dir.into()),
            batch: panel.is_some(),
            monitor: panel.is_some(),
            library: false,
        })
    }
    pub fn library() -> Self {
        let input: Box<dyn AsyncRead + Unpin + Send> = Box::new(io::stdin());
        Self {
            native: None,
            wire: Some(Arc::new(Mutex::new(Wire {
                pixels_only: false,
                trees: Default::default(),
                input: BufReader::new(input).lines(),
                output: Some(Box::new(io::stdout())),
            }))),
            live: None,
            child: None,
            dir: None,
            batch: false,
            monitor: false,
            library: true,
        }
    }
    pub fn progress(&self, v: &Value) -> Result<()> {
        if let Some(dir) = &self.dir {
            crate::report::save(dir, v)?;
        }
        Ok(())
    }
    pub fn live_progress(
        &self,
        report: &Value,
        watched: bool,
    ) -> impl FnMut(&Value) -> Result<()> + use<> {
        let mut state = self
            .dir
            .clone()
            .filter(|_| watched)
            .map(|dir| (dir, report.clone()));
        let mut last = None;
        move |step| {
            let Some((dir, snapshot)) = &mut state else {
                return Ok(());
            };
            let now = std::time::Instant::now();
            if last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(100)) {
                return Ok(());
            }
            // 保留已经完成的步骤，只替换正在采样的步骤。
            snapshot["steps"].as_array_mut().unwrap().push(step.clone());
            crate::report::save(dir, snapshot)?;
            snapshot["steps"].as_array_mut().unwrap().pop();
            last = Some(now);
            Ok(())
        }
    }
    pub async fn receive(&self) -> Result<Value> {
        self.wire
            .as_ref()
            .context("vision_operation_forbidden")?
            .lock()
            .await
            .receive()
            .await
    }
    pub async fn send(&self, v: Value) -> Result<()> {
        self.wire
            .as_ref()
            .context("vision_operation_forbidden")?
            .lock()
            .await
            .send(v)
            .await
    }
    pub async fn call(&self, op: &str, args: Value) -> Result<Value> {
        self.wire
            .as_ref()
            .context("vision_operation_forbidden")?
            .lock()
            .await
            .call(op, args)
            .await
    }
    pub async fn image(&mut self, regions: Option<Vec<Rect>>) -> Result<Arc<image::RgbaImage>> {
        if let Some(live) = &mut self.live {
            return Ok(live.next(regions).await?.pixels.clone());
        }
        Ok(Arc::new(decode(&self.capture().await?)?))
    }
    pub async fn close(&mut self) -> Result<Option<String>> {
        if let Some(n) = &mut self.native {
            n.close().await?;
            return Ok(None);
        }
        let Some(child) = &mut self.child else {
            return Ok(None);
        };
        let mut wire = self
            .wire
            .as_ref()
            .context("vision_operation_forbidden")?
            .lock()
            .await;
        // 关闭 stdin 文件描述符，桥接进程才能收到 EOF 并释放设备锁。
        drop(wire.output.take());
        // 取消任务时可能还有未消费的响应，只有最后一行是 Argent 的清理结果。
        let last = timeout(Duration::from_secs(38), async {
            let mut last = None;
            while let Some(line) = wire.input.next_line().await? {
                last = Some(line);
            }
            ensure!(child.wait().await?.success(), "driver_shutdown_failed");
            Ok::<_, anyhow::Error>(last)
        })
        .await
        .context("driver_shutdown_timeout")??;
        if self.batch {
            return Ok(None);
        }
        let cleanup: Value = serde_json::from_str(&last.context("argent_release_unconfirmed")?)
            .context("argent_release_unconfirmed")?;
        match text(&cleanup, "argentRelease") {
            status @ ("released" | "not_held" | "not_used") => Ok(Some(status.into())),
            "failed" => bail!("{}", text(&cleanup, "cleanupError")),
            _ => bail!("argent_release_unconfirmed"),
        }
    }
    pub async fn capture(&mut self) -> Result<Vec<u8>> {
        let b = self.call("capture", Value::Null).await?;
        Ok(STANDARD.decode(b.as_str().context("missing_screenshot")?)?)
    }
    pub fn control(&self) -> Option<&crate::companion::Control> {
        self.live.as_ref().and_then(Live::control)
    }
    pub async fn checkpoint(&self) -> Result<()> {
        if let Some(dir) = &self.dir {
            ensure!(!dir.join("stop").try_exists()?, "stop_requested");
        }
        if self.library {
            self.call("checkStop", Value::Null).await?;
        }
        Ok(())
    }
    pub async fn perform(&self, node: &Node, action: crate::action::Action<'_>) -> Result<()> {
        let args = json!({"frame":node.frame,"ref":node.get("ref"),"operation":action});
        let Some(live) = &self.live else {
            self.call("perform", args).await?;
            return Ok(());
        };
        self.dispatch_at(live, node.frame.context("invalid_bounds")?, args, None)
            .await
    }

    pub async fn visual_action(
        &self,
        rect: Rect,
        action: crate::action::Action<'_>,
        generation: u64,
    ) -> Result<()> {
        let live = self.live.as_ref().context("live_required")?;
        if let Some(n) = &self.native {
            let gesture = n.gesture(rect, action)?;
            live.gate.check(rect)?;
            if let Some(c) = self.control() {
                c.commit_at(Some(generation))?;
            }
            n.dispatch(gesture).await?;
            if let Some(c) = self.control() {
                c.phase("observing");
            }
            return Ok(());
        }
        self.dispatch_at(
            live,
            rect,
            json!({"frame":rect,"operation":action}),
            Some(generation),
        )
        .await
    }
    async fn dispatch_at(
        &self,
        live: &Live,
        rect: Rect,
        args: Value,
        generation: Option<u64>,
    ) -> Result<()> {
        let gate = live.gate.clone();
        let control = live.control().cloned();

        let wire = self.wire.clone().context("vision_operation_forbidden")?;
        let dir = self.dir.clone();
        // 动作通道保持单飞。外层取消会丢弃 JoinSet，不能留下等待派发的点击。
        let mut actions = tokio::task::JoinSet::new();
        actions.spawn(async move {
            let mut port = wire.lock().await;
            if let Some(path) = dir {
                ensure!(!path.join("stop").try_exists()?, "stop_requested");
            }
            gate.check(rect)?;
            if let Some(c) = &control {
                c.commit_at(generation)?;
            }
            port.call("perform", args).await?;
            if let Some(c) = &control {
                c.phase("observing");
            }
            Ok::<_, anyhow::Error>(())
        });
        actions.join_next().await.context("action_cancelled")??
    }
    // 截图按到达顺序交付，不能等批次结束后再打时间戳。
    pub async fn stream(
        &mut self,
        reference: Option<&Value>,
        mut frame: impl FnMut(&[u8], i64) -> Result<()>,
    ) -> Result<()> {
        if !self.monitor && reference.is_none() {
            return frame(&self.capture().await?, now());
        }
        self.send(json!({"op":if reference.is_some(){"tapAndCapture"}else{"monitor"},"args":{"ref":reference}})).await?;
        let mut status = Ok(());
        loop {
            let v = self.receive().await?;
            let Some(bytes) = v["frame"].as_str() else {
                return status;
            };
            if status.is_ok() {
                status = frame(
                    &STANDARD.decode(bytes)?,
                    v["written"].as_i64().context("invalid_frame_clock")?,
                );
            }
        }
    }
}
