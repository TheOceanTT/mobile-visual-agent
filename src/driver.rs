use crate::visual::{Rect, now};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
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
impl Node {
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

pub struct Driver {
    input: Lines<BufReader<Box<dyn AsyncRead + Unpin>>>,
    output: Box<dyn AsyncWrite + Unpin>,
    child: Option<Child>,
    dir: Option<std::path::PathBuf>,
    pub batch: bool,
    pub monitor: bool,
    pub library: bool,
}
impl Driver {
    pub fn launch(device: &str, panel: Option<&Path>, dir: &Path, id: &str) -> Result<Self> {
        let mut cmd = Command::new("node");
        cmd.arg(concat!(env!("CARGO_MANIFEST_DIR"), "/src/bridge.mjs"))
            .arg(device)
            .env("ARGENT_SESSION", id)
            .env("ARGENT_ARTIFACTS_DIR", dir.join("artifacts"))
            .env_remove("VISION_TOKEN")
            .env_remove("MOBILE_AGENT_CHILD_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        if let Some(p) = panel {
            cmd.arg(p).arg(dir);
        }
        let mut child = cmd.spawn().context("driver_start_failed")?;
        let input: Box<dyn AsyncRead + Unpin> = Box::new(child.stdout.take().unwrap());
        let output = Box::new(child.stdin.take().unwrap());
        Ok(Self {
            input: BufReader::new(input).lines(),
            output,
            child: Some(child),
            dir: Some(dir.into()),
            batch: panel.is_some(),
            monitor: panel.is_some(),
            library: false,
        })
    }
    pub fn library() -> Self {
        let input: Box<dyn AsyncRead + Unpin> = Box::new(io::stdin());
        Self {
            input: BufReader::new(input).lines(),
            output: Box::new(io::stdout()),
            child: None,
            dir: None,
            batch: false,
            monitor: false,
            library: true,
        }
    }
    pub fn progress(&self, v: &Value) -> Result<()> {
        if let Some(dir) = &self.dir {
            crate::save(dir, v)?;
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
            crate::save(dir, snapshot)?;
            snapshot["steps"].as_array_mut().unwrap().pop();
            last = Some(now);
            Ok(())
        }
    }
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
        let mut bytes = serde_json::to_vec(&v)?;
        bytes.push(b'\n');
        self.output.write_all(&bytes).await?;
        self.output.flush().await?;
        Ok(())
    }
    pub async fn call(&mut self, op: &str, args: Value) -> Result<Value> {
        self.send(json!({"op":op,"args":args})).await?;
        let mut result = self.receive().await?;
        Ok(result["value"].take())
    }
    pub async fn close(&mut self) -> Result<()> {
        if let Some(child) = &mut self.child {
            self.output.shutdown().await?;
            ensure!(
                timeout(Duration::from_secs(32), async {
                    while self.input.next_line().await?.is_some() {}
                    child.wait().await
                })
                .await??
                .success(),
                "driver_shutdown_failed"
            );
        }
        Ok(())
    }
    pub async fn nodes(&mut self, app: &str) -> Result<Vec<Node>> {
        let mut tree = self.call("tree", Value::Null).await?;
        ensure!(tree["app"] == app, "wrong_foreground");
        ensure!(tree["alert"] != true, "alert_present");
        ensure!(tree["truncated"] != true, "truncated_tree");
        serde_json::from_value(tree["nodes"].take()).context("invalid_tree")
    }
    pub async fn capture(&mut self) -> Result<Vec<u8>> {
        let b = self.call("capture", Value::Null).await?;
        Ok(STANDARD.decode(b.as_str().context("missing_screenshot")?)?)
    }
    pub async fn checkpoint(&mut self) -> Result<()> {
        if let Some(dir) = &self.dir {
            ensure!(!dir.join("stop").try_exists()?, "stop_requested");
        }
        if self.library {
            self.call("checkStop", Value::Null).await?;
        }
        Ok(())
    }
    pub async fn tap(&mut self, node: &Node) -> Result<()> {
        self.call("tap", json!({"frame":node.frame,"ref":node.get("ref")}))
            .await?;
        Ok(())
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
