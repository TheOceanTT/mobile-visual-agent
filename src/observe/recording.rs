use super::temporal::Point;
use crate::visual::Rect;
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{io::AsyncWriteExt, process::Command, sync::mpsc, task::JoinSet};

const FPS: u64 = 30;

pub struct Recording {
    input: mpsc::Sender<Point>,
    worker: JoinSet<Result<()>>,
}

struct Partial(PathBuf);
impl Drop for Partial {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Recording {
    pub fn start(dir: &Path, region: Rect, first: Point, duration_ms: u64) -> Result<Self> {
        let (_, _, w, h) = region.bounds(&first.frame.pixels)?;
        let path = dir.join("observation.mp4");
        let temp = Partial(dir.join("observation.part.mp4"));
        let mut child = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
                &format!("{w}x{h}"),
                "-framerate",
                &FPS.to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-pix_fmt",
                "yuv420p",
                "-g",
                "30",
                "-movflags",
                "+faststart",
            ])
            .arg(&temp.0)
            .env_remove("GEMINI_API_KEY")
            .env_remove("VISION_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("recording_start_failed")?;
        let mut stdin = child.stdin.take().context("recording_pipe_failed")?;
        let (input, mut rx) = mpsc::channel::<Point>(8);
        let mut worker = JoinSet::new();
        worker.spawn(async move {
            let mut prev = first;
            let mut tick = 0;
            loop {
                let next = rx.recv().await;
                // 按解码到达时间重采样，仅回放使用固定帧率，原始样本仍按实际时间统计。
                let until = next.as_ref().map_or(duration_ms, |p| p.sample.ms);
                if tick * 1000 < until * FPS {
                    let crop = region.crop(&prev.frame.pixels)?;
                    while tick * 1000 < until * FPS {
                        stdin
                            .write_all(crop.as_raw())
                            .await
                            .context("recording_write_failed")?;
                        tick += 1;
                    }
                }
                let Some(point) = next else { break };
                prev = point;
            }
            drop(stdin);
            ensure!(child.wait().await?.success(), "recording_encode_failed");
            std::fs::rename(&temp.0, path).context("recording_save_failed")?;
            Ok(())
        });
        Ok(Self { input, worker })
    }

    pub fn push(&self, point: &Point) -> Result<()> {
        self.input.try_send(point.clone()).map_err(|e| match e {
            mpsc::error::TrySendError::Full(_) => anyhow::anyhow!("recording_overrun"),
            mpsc::error::TrySendError::Closed(_) => anyhow::anyhow!("recording_encode_failed"),
        })
    }

    pub async fn finish(mut self) -> Result<()> {
        drop(self.input);
        self.worker
            .join_next()
            .await
            .context("recording_cancelled")??
    }
}
