use super::geometry::{Gesture, Point};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{
        TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{Mutex, mpsc},
    task::JoinHandle,
    time::{Duration, timeout},
};

pub fn address() -> Result<String> {
    let port = match std::env::var("MVA_XCTEST_PORT") {
        Ok(s) => s.parse::<u16>().context("invalid_xctest_port")?,
        Err(std::env::VarError::NotPresent) => 8715,
        Err(_) => bail!("invalid_xctest_port"),
    };
    ensure!(port > 0, "invalid_xctest_port");
    Ok(format!("127.0.0.1:{port}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, untagged)]
enum Response {
    Geometry {
        width: u32,
        height: u32,
        rotation: u8,
    },
    Ack {
        ack: String,
    },
    Error {
        error: String,
    },
}
impl Response {
    fn checked(self) -> Result<Self> {
        match self {
            Self::Error { error } => bail!(match error.as_str() {
                "wrong_foreground" => "wrong_foreground",
                "geometry_changed" => "geometry_changed",
                "unknown_orientation" => "unknown_orientation",
                "invalid_bounds" => "invalid_bounds",
                "xctest_unauthorized" => "xctest_unauthorized",
                _ => "xctest_protocol",
            }),
            ok => Ok(ok),
        }
    }
}

async fn write_request(tx: &mut OwnedWriteHalf, request: &Value) -> Result<()> {
    let data = serde_json::to_vec(request)?;
    ensure!(data.len() <= 4096, "xctest_protocol");
    tx.write_u32(data.len() as u32)
        .await
        .context("xctest_disconnected")?;
    tx.write_all(&data).await.context("xctest_disconnected")
}

struct Control {
    tx: OwnedWriteHalf,
    rx: mpsc::Receiver<Result<Response>>,
}
impl Control {
    async fn exchange(&mut self, request: Value) -> Result<Response> {
        write_request(&mut self.tx, &request).await?;
        self.rx.recv().await.context("xctest_disconnected")?
    }
}

pub struct Video(mpsc::Receiver<Result<Vec<u8>>>);
impl Video {
    pub async fn next(&mut self) -> Result<image::RgbaImage> {
        let bytes = self.0.recv().await.context("xctest_disconnected")??;
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(640);
        limits.max_image_height = Some(2048);
        reader.limits(limits);
        Ok(reader.decode().context("invalid_jpeg")?.into_rgba8())
    }
}

pub struct Runner {
    control: Mutex<Option<Control>>,
    reader: JoinHandle<()>,
    video: Option<Video>,
    pub metrics: (Point, u8),
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl Runner {
    pub async fn connect(address: &str, app: &str) -> Result<Self> {
        let token = std::env::var("MVA_XCTEST_TOKEN").context("missing_xctest_token")?;
        ensure!((32..=256).contains(&token.len()), "invalid_xctest_token");
        timeout(Duration::from_secs(8), Self::open(address, app, &token))
            .await
            .context("xctest_timeout")?
    }
    async fn open(address: &str, app: &str, token: &str) -> Result<Self> {
        let socket = TcpStream::connect(address)
            .await
            .context("xctest_unavailable")?;
        socket.set_nodelay(true)?;
        let (mut read, mut tx) = socket.into_split();
        // 握手成功后才允许视频。端口、应用、坐标和视频属于同一条连接。
        write_request(
            &mut tx,
            &json!({"operation":"open","app":app,"token":token}),
        )
        .await?;
        let (false, bytes) = packet(&mut read).await? else {
            bail!("xctest_protocol")
        };
        let Response::Geometry {
            width,
            height,
            rotation,
        } = serde_json::from_slice::<Response>(&bytes)
            .context("xctest_protocol")?
            .checked()?
        else {
            bail!("xctest_protocol")
        };
        ensure!(
            rotation < 4 && (2..=16384).contains(&width) && (2..=16384).contains(&height),
            "invalid_geometry"
        );
        let (replies, rx) = mpsc::channel(1);
        let (frames, video) = mpsc::channel(3);
        let reader = tokio::spawn(async move {
            let failure = loop {
                let (is_frame, bytes) = match packet(&mut read).await {
                    Ok(packet) => packet,
                    Err(e) => break e,
                };
                if is_frame {
                    if frames.is_closed() {
                        continue;
                    }
                    // 预留最后一个槽位传递异常，积压时停止而不跳过中间变化。
                    if frames.capacity() <= 1 {
                        break anyhow::anyhow!("stream_buffer_overrun");
                    }
                    let _ = frames.try_send(Ok(bytes));
                } else {
                    let response = match serde_json::from_slice::<Response>(&bytes) {
                        Ok(response) => response,
                        Err(_) => break anyhow::anyhow!("xctest_protocol"),
                    };
                    let response = match response.checked() {
                        Ok(response) => response,
                        Err(e) => break e,
                    };
                    if replies.try_send(Ok(response)).is_err() {
                        break anyhow::anyhow!("xctest_protocol");
                    }
                }
            };
            let _ = replies.try_send(Err(anyhow::anyhow!(failure.to_string())));
            let _ = frames.try_send(Err(failure));
        });
        Ok(Self {
            control: Mutex::new(Some(Control { tx, rx })),
            reader,
            video: Some(Video(video)),
            metrics: ((width, height), rotation),
        })
    }
    pub fn video(&mut self) -> Result<Video> {
        self.video.take().context("xctest_already_streaming")
    }
    pub async fn command(&self, request: Value) -> Result<()> {
        let operation = request["operation"]
            .as_str()
            .context("xctest_protocol")?
            .to_owned();
        let mut slot = self.control.lock().await;
        // 取消或超时后不再复用连接，以免迟到的回执被认作下一次操作成功。
        let mut control = slot.take().context("xctest_disconnected")?;
        let result = timeout(Duration::from_secs(8), control.exchange(request))
            .await
            .context("xctest_timeout")??;
        ensure!(
            matches!(result,Response::Ack{ack} if ack==operation),
            "xctest_protocol"
        );
        if operation != "close" {
            *slot = Some(control);
        }
        Ok(())
    }
    pub async fn perform(&self, gesture: Gesture) -> Result<()> {
        self.command(match gesture {
            Gesture::Tap(start) => json!({"operation":"tap","start":start}),
            Gesture::Hold(start) => json!({"operation":"hold","start":start}),
            Gesture::Swipe(start, end) => json!({"operation":"swipe","start":start,"end":end}),
        })
        .await
    }
}

async fn packet(rx: &mut OwnedReadHalf) -> Result<(bool, Vec<u8>)> {
    let header = rx.read_u32().await.context("xctest_disconnected")?;
    let video = header >> 31 != 0;
    let len = (header & 0x7fff_ffff) as usize;
    ensure!(
        (1..=if video { 16 * 1024 * 1024 } else { 4096 }).contains(&len),
        "xctest_protocol"
    );
    let mut bytes = vec![0; len];
    rx.read_exact(&mut bytes)
        .await
        .context("xctest_disconnected")?;
    Ok((video, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "需要已启动的 MVARunner 和前台应用，只在本机验证流，不派发动作"]
    async fn runner_smoke() -> Result<()> {
        let app = std::env::var("APP")?;
        let mut runner = Runner::connect(&address()?, &app).await?;
        let mut video = runner.video()?;
        let (input, rotation) = runner.metrics;
        for _ in 0..3 {
            let image = timeout(Duration::from_secs(5), video.next()).await??;
            super::super::GeometrySnapshot::new(image.dimensions(), input, rotation)?;
            runner.command(json!({"operation":"status"})).await?;
        }
        runner.command(json!({"operation":"close"})).await?;
        Ok(())
    }
}
