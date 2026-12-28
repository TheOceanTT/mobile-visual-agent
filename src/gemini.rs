use crate::visual::{Rect, png};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::RgbaImage;
use serde_json::{Value, json};
use std::{env, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::Mutex,
    time::timeout,
};

pub const MODEL: &str = "gemini-live-1";

pub fn check_key() -> Result<()> {
    ensure!(
        env::var("GEMINI_API_KEY").is_ok_and(|key| !key.trim().is_empty()),
        "missing_gemini_api_key"
    );
    Ok(())
}

// 每个执行目标独占会话。分流、定位与选区观察隔离，避免把整屏上下文带入局部分析。
pub struct Session {
    _child: Child,
    started: tokio::sync::Notify,
    input: Mutex<ChildStdin>,
    output: Mutex<Lines<BufReader<ChildStdout>>>,
}

pub enum Prompt<'a> {
    Task(&'a str),
    Planning { screen: bool },
    Observation,
    Vision,
}

impl Session {
    pub async fn open(prompt: Prompt<'_>) -> Result<Arc<Self>> {
        let vision = matches!(prompt, Prompt::Vision);
        let route = matches!(prompt, Prompt::Task(crate::ask::ROUTE));
        let proactive = matches!(prompt, Prompt::Planning { screen: true });
        let (system, observation) = match prompt {
            Prompt::Task(system) => (system, false),
            Prompt::Planning { .. } => (include_str!("task/prompt.txt"), false),
            Prompt::Vision => (crate::vision::plan::PROMPT, false),
            Prompt::Observation => (include_str!("observe/prompt.txt"), true),
        };
        let mut child = Command::new("node")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/src/gemini.mjs"))
            .env_remove("ARGENT_AUTH_TOKEN")
            .env_remove("VISION_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("gemini_start_failed")?;
        let session = Arc::new(Self {
            input: Mutex::new(child.stdin.take().unwrap()),
            output: Mutex::new(BufReader::new(child.stdout.take().unwrap()).lines()),
            _child: child,
            started: tokio::sync::Notify::new(),
        });
        session
            .send(json!({"system":system, "model":MODEL, "observation":observation,"proactive":proactive,"route":route,"vision":vision}))
            .await?;
        let ready = timeout(Duration::from_secs(15), session.read())
            .await
            .context("gemini_setup_timeout")??;
        ensure!(ready["ready"] == true, "gemini_protocol_error");
        Ok(session)
    }

    async fn send(&self, msg: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&msg)?;
        bytes.push(b'\n');
        self.input
            .lock()
            .await
            .write_all(&bytes)
            .await
            .context("gemini_disconnected")
    }

    async fn read(&self) -> Result<Value> {
        let line = self
            .output
            .lock()
            .await
            .next_line()
            .await?
            .context("gemini_disconnected")?;
        let msg: Value = serde_json::from_str(&line).context("gemini_protocol_error")?;
        if let Some(code) = msg["error"].as_str() {
            bail!("{code}");
        }
        Ok(msg)
    }

    pub async fn once(prompt: Prompt<'_>, content: &Value) -> Result<String> {
        let session = Self::open(prompt).await?;
        let reply = session.request(content).await?;
        session.finish().await?;
        Ok(reply)
    }

    pub async fn preview(&self, frame: Arc<RgbaImage>, region: Rect) -> Result<()> {
        let preview = tokio::task::spawn_blocking(move || -> Result<_> {
            Ok(STANDARD.encode(png(&region.crop(&frame)?)?))
        })
        .await??;
        self.send(json!({"preview":preview})).await
    }

    // 第一次通过应用和页面检查、提交决策请求后才开始跟帧。只取最新画面，不积压视频。
    pub async fn follow(
        &self,
        feed: crate::live::Feed,
        control: Option<crate::companion::Control>,
        work: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        let pump = async {
            tokio::select! {
                _=&mut stopped=>return Ok(()),
                _=self.started.notified()=>{}
            }
            let mut previous = feed.latest()?.pixels.clone();
            loop {
                tokio::select! {
                    _=&mut stopped=>return Ok(()),
                    _=tokio::time::sleep(Duration::from_secs(1))=>{}
                }
                if control.as_ref().is_some_and(|c| !c.can_stream()) {
                    continue;
                }
                let frame = feed.latest()?;
                if Arc::ptr_eq(&frame.pixels, &previous) {
                    continue;
                }
                previous = frame.pixels.clone();
                self.preview(
                    previous.clone(),
                    Rect {
                        x: 0.,
                        y: 0.,
                        width: 1.,
                        height: 1.,
                    },
                )
                .await?;
            }
        };
        // 等待正在写入的预览完成，避免截断子进程的一行消息，也不能中途丢弃设备回执。
        let (result, stream): (_, Result<()>) = tokio::join!(
            async {
                let result = work.await;
                drop(stop);
                result
            },
            pump
        );
        result?;
        stream
    }

    pub async fn change(&self) -> Result<()> {
        ensure!(
            self.read().await?["changed"] == true,
            "gemini_protocol_error"
        );
        Ok(())
    }

    // 主动提示不携带操作权限，也不能被当作下一轮的结果。
    async fn response(&self) -> Result<Value> {
        loop {
            let message = self.read().await?;
            if message["changed"] != true {
                return Ok(message);
            }
        }
    }

    pub async fn request(&self, content: &Value) -> Result<String> {
        self.send(json!({"content":content})).await?;
        self.started.notify_one();
        let reply = self.response().await?;
        Ok(reply["result"]
            .as_str()
            .context("gemini_protocol_error")?
            .to_owned())
    }

    pub async fn finish(&self) -> Result<Value> {
        self.send(json!({"finish":true})).await?;
        let receipt = timeout(Duration::from_secs(5), self.response())
            .await
            .context("gemini_close_timeout")??;
        ensure!(receipt["videoFrames"].is_u64(), "gemini_protocol_error");
        Ok(receipt)
    }
}
