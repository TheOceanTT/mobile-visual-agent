use crate::visual::{Rect, difference, now};
use anyhow::{Context, Result, bail, ensure};
use image::RgbaImage;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::watch,
    task::JoinHandle,
    time::timeout,
};

const STALL: Duration = Duration::from_millis(1000);
const CAPACITY: usize = 8;
const MAX_PIXELS: usize = 2_000_000;

pub struct Frame {
    pub pixels: Arc<RgbaImage>,
    pub received: i64,
    pub seq: u64,
    pub key: bool,
    pub instant: Instant,
}
#[derive(Default)]
struct Buffer {
    on_change: bool,
    frames: VecDeque<Arc<Frame>>,
    key: Option<Arc<Frame>>,
    key_count: u64,
    last_change: u64,
    started: Option<Instant>,
    key_times: VecDeque<(u64, u128)>,
    guard: Option<Guard>,
    error: Option<&'static str>,
}
struct Guard {
    base: Arc<Frame>,
    regions: Vec<(Rect, bool)>,
}
impl Buffer {
    fn latest(&self) -> Result<&Arc<Frame>> {
        if let Some(e) = self.error {
            bail!(e)
        }
        let f = self.frames.back().context("stream_unavailable")?;
        ensure!(
            self.on_change || f.instant.elapsed() <= STALL,
            "stream_stalled"
        );
        Ok(f)
    }
    fn push(&mut self, pixels: RgbaImage) -> Result<Arc<Frame>> {
        let instant = Instant::now();
        let received = now();
        let seq = self.frames.back().map_or(1, |f| f.seq + 1);
        // 静止画面仍记录每次到达，但复用像素和上次区域检查结果。
        let duplicate = self.frames.back().filter(|f| *f.pixels == pixels);
        let key = match (&self.key, duplicate) {
            (_, Some(_)) => false,
            (None, _) => true,
            (Some(last), _) => difference(&last.pixels, &pixels)? >= 0.02,
        };
        if duplicate.is_none() {
            self.last_change = seq;
        }
        if duplicate.is_none()
            && let Some(g) = &mut self.guard
        {
            for (r, changed) in &mut g.regions {
                // 与做决策时的原图比较。回退到旧画面、帧被环形队列淘汰都不能抹去变化。
                if !*changed && r.changed(&g.base.pixels, &pixels)? {
                    *changed = true;
                }
            }
        }
        let f = Arc::new(Frame {
            pixels: duplicate.map_or_else(|| Arc::new(pixels), |f| f.pixels.clone()),
            seq,
            received,
            instant,
            key,
        });
        let start = *self.started.get_or_insert(instant);
        if key {
            self.key_count += 1;
            if self.key_times.len() == CAPACITY {
                self.key_times.pop_front();
            }
            self.key_times
                .push_back((seq, instant.duration_since(start).as_millis()));
            self.key = Some(f.clone());
        }
        if self.frames.len() == CAPACITY {
            self.frames.pop_front();
        }
        self.frames.push_back(f.clone());
        Ok(f)
    }
    fn after(&self, seq: u64) -> Result<Option<Arc<Frame>>> {
        let last = self.latest()?;
        if last.seq <= seq {
            return Ok(None);
        }
        let offset = usize::try_from(last.seq - seq)?;
        ensure!(offset <= self.frames.len(), "stream_buffer_overrun");
        Ok(Some(self.frames[self.frames.len() - offset].clone()))
    }
    fn arm(&mut self, regions: Vec<Rect>) -> Result<Arc<Frame>> {
        let base = self.latest()?.clone();
        self.guard = Some(Guard {
            base: base.clone(),
            regions: regions.into_iter().map(|r| (r, false)).collect(),
        });
        Ok(base)
    }
    fn unchanged(&self, rect: Rect) -> Result<bool> {
        self.latest()?;
        let g = self.guard.as_ref().context("missing_observation")?;
        let (_, changed) = g
            .regions
            .iter()
            .find(|(r, _)| *r == rect)
            .context("stale_target")?;
        Ok(!changed)
    }
    fn check(&self, rect: Rect) -> Result<()> {
        ensure!(self.unchanged(rect)?, "stale_target");
        Ok(())
    }
}

#[derive(Clone)]
pub struct Gate(Arc<Mutex<Buffer>>);
impl Gate {
    pub fn arm(&self, regions: Vec<Rect>) -> Result<Arc<Frame>> {
        self.0.lock().unwrap().arm(regions)
    }
    pub fn region_changed(&self, rect: Rect) -> Result<bool> {
        let buffer = self.0.lock().unwrap();
        let guard = buffer.guard.as_ref().context("missing_observation")?;
        Ok(guard.regions.iter().any(|(r, changed)| {
            *changed
                && r.x < rect.x + rect.width
                && rect.x < r.x + r.width
                && r.y < rect.y + rect.height
                && rect.y < r.y + r.height
        }))
    }
    pub fn preview(&self, target: Option<Rect>) -> Result<(Arc<Frame>, Option<bool>)> {
        let buffer = self.0.lock().unwrap();
        let frame = buffer.latest()?.clone();
        let changed = target.and_then(|rect| {
            buffer
                .guard
                .as_ref()?
                .regions
                .iter()
                .find(|(r, _)| *r == rect)
                .map(|(_, changed)| *changed)
        });
        Ok((frame, changed))
    }
    pub fn check(&self, rect: Rect) -> Result<()> {
        self.0.lock().unwrap().check(rect)
    }
}
pub struct Feed {
    gate: Gate,
    notices: watch::Receiver<u64>,
}
impl Feed {
    pub fn latest(&self) -> Result<Arc<Frame>> {
        Ok(self.gate.0.lock().unwrap().latest()?.clone())
    }
    pub async fn after(&self, seq: u64) -> Result<Arc<Frame>> {
        let mut rx = self.notices.clone();
        loop {
            // 通知只负责唤醒，逐帧复核从环形缓冲区读取，不能跳过中间画面。
            rx.borrow_and_update();
            if let Some(frame) = self.gate.0.lock().unwrap().after(seq)? {
                return Ok(frame);
            }
            rx.changed().await.context("stream_disconnected")?;
        }
    }
}

pub struct Live {
    pub gate: Gate,
    pub companion: Option<crate::companion::Companion>,
    source: &'static str,
    notices: watch::Receiver<u64>,
    task: JoinHandle<()>,
}
impl Drop for Live {
    fn drop(&mut self) {
        self.task.abort()
    }
}
pub fn format(url: &str) -> Result<&'static str> {
    let address = reqwest::Url::parse(url).context("invalid_stream_url")?;
    ensure!(
        matches!(
            address.host_str(),
            Some("127.0.0.1" | "[::1]" | "localhost")
        ) && address.username().is_empty()
            && address.password().is_none()
            && address.query().is_none()
            && address.fragment().is_none(),
        "invalid_stream_url"
    );
    match address.scheme() {
        "http" => Ok("mpjpeg"),
        "tcp" if address.port().is_some() && matches!(address.path(), "" | "/") => Ok("h264"),
        _ => bail!("invalid_stream_url"),
    }
}

impl Live {
    pub async fn native(mut video: crate::native::Video) -> Result<Self> {
        let (source, on_change, gap) = match &video {
            crate::native::Video::Mjpeg(_) => ("wda-mjpeg", false, STALL),
            // XCTest 的同步长按会暂时占用设备端主线程，不能把该间隔误判为断流。
            crate::native::Video::XCTest(_) => ("xctest-jpeg", false, Duration::from_secs(3)),
            #[cfg(feature = "realtime")]
            crate::native::Video::H264(_) => ("scrcpy-h264", true, STALL),
        };
        let state = Arc::new(Mutex::new(Buffer {
            on_change,
            ..Default::default()
        }));
        let gate = Gate(state.clone());
        let (events, notices) = watch::channel(0);
        let task = tokio::spawn(async move {
            let mut size = None;
            let error = loop {
                let next = if on_change && size.is_some() {
                    video.next().await
                } else {
                    match timeout(
                        if size.is_none() {
                            Duration::from_secs(8)
                        } else {
                            gap
                        },
                        video.next(),
                    )
                    .await
                    {
                        Ok(result) => result,
                        Err(_) => break "stream_stalled",
                    }
                };
                let mut img = match next {
                    Ok(img) => img,
                    Err(e) => {
                        break match e.to_string().as_str() {
                            "geometry_changed" => "stream_geometry_changed",
                            "oversize_frame" => "oversize_frame",
                            "invalid_jpeg" => "invalid_jpeg",
                            "stream_buffer_overrun" => "stream_buffer_overrun",
                            "wrong_foreground" => "wrong_foreground",
                            "unknown_orientation" => "unknown_orientation",
                            "xctest_protocol" => "xctest_protocol",
                            _ => "stream_disconnected",
                        };
                    }
                };
                if *size.get_or_insert(img.dimensions()) != img.dimensions() {
                    break "stream_geometry_changed";
                }
                if img.width() > 640 {
                    let h = (img.height() as f64 * 640. / img.width() as f64).round() as u32;
                    img = image::imageops::resize(
                        &img,
                        640,
                        h,
                        image::imageops::FilterType::Triangle,
                    );
                }
                let Ok(frame) = state.lock().unwrap().push(img) else {
                    break "stream_geometry_changed";
                };
                events.send_replace(frame.seq);
            };
            state.lock().unwrap().error = Some(error);
            events.send_replace(0);
        });
        let mut live = Self {
            gate,
            companion: None,
            source,
            notices,
            task,
        };
        live.notices
            .changed()
            .await
            .context("stream_disconnected")?;
        live.health()?;
        Ok(live)
    }
    pub async fn start(url: &str, phone: bool, android: bool) -> Result<Self> {
        let source = format(url)?;
        let reframe = android && source == "mpjpeg";
        let on_change = phone || reframe;
        // 只消费原始到达帧，不按固定帧率补帧。PAM 每帧携带宽高，可检测旋转。
        let mut child = Command::new("ffmpeg")
            .env_remove("GEMINI_API_KEY")
            .kill_on_drop(true)
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-protocol_whitelist",
                if reframe { "pipe" } else { "http,tcp" },
                "-probesize",
                "32",
                "-analyzeduration",
                "0",
                "-threads",
                "1",
                "-flags",
                "low_delay",
                "-f",
                source,
                "-i",
                if reframe { "pipe:0" } else { url },
                "-an",
                "-vf",
                "scale=w=min(640\\,iw):h=-2",
                "-fps_mode",
                "passthrough",
                "-threads",
                "1",
                "-c:v",
                "pam",
                "-pix_fmt",
                "rgba",
                "-flush_packets",
                "1",
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .stdin(if reframe {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("stream_decoder_start_failed")?;
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let state = Arc::new(Mutex::new(Buffer {
            on_change,
            ..Buffer::default()
        }));
        let gate = Gate(state.clone());
        let (events, notices) = watch::channel(0u64);
        let address = url.to_owned();
        let mut input = child.stdin.take();
        let task = tokio::spawn(async move {
            let pump = async {
                match input.as_mut() {
                    Some(pipe) => android_frames(&address, pipe).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(pump);
            let error = loop {
                // USB 真机静止时不一定发送帧。保留首帧超时和断连错误，不合成重复样本。
                let next = async {
                    tokio::select! {
                        result = read_frame(&mut reader)=> result,
                        result = &mut pump=>Err(result.unwrap_err()),
                    }
                };
                let result = if on_change && *events.borrow() != 0 {
                    next.await
                } else {
                    let limit = if *events.borrow() == 0 {
                        Duration::from_secs(6)
                    } else {
                        STALL
                    };
                    let Ok(result) = timeout(limit, next).await else {
                        break "stream_stalled";
                    };
                    result
                };
                let Ok(image) = result else {
                    break "stream_disconnected";
                };
                let Ok(frame) = state.lock().unwrap().push(image) else {
                    break "stream_geometry_changed";
                };
                events.send_replace(frame.seq);
            };
            state.lock().unwrap().error = Some(error);
            events.send_replace(0);
            let _ = child.kill().await;
        });
        let mut live = Self {
            gate,
            companion: None,
            source,
            notices,
            task,
        };
        live.notices
            .changed()
            .await
            .context("stream_disconnected")?;
        live.health()?;
        Ok(live)
    }
    pub fn control(&self) -> Option<&crate::companion::Control> {
        self.companion.as_ref().map(|c| &c.control)
    }
    pub fn unchanged(&self, rect: Rect) -> Result<bool> {
        self.gate.0.lock().unwrap().unchanged(rect)
    }
    pub fn on_change(&self) -> bool {
        self.gate.0.lock().unwrap().on_change
    }
    pub fn health(&self) -> Result<()> {
        self.gate.0.lock().unwrap().latest().map(|_| ())
    }
    pub fn subscribe(&self) -> Feed {
        Feed {
            gate: self.gate.clone(),
            notices: self.notices.clone(),
        }
    }
    pub async fn after(&self, seq: u64) -> Result<Arc<Frame>> {
        self.subscribe().after(seq).await
    }
    pub fn revision(&self) -> Result<u64> {
        let buffer = self.gate.0.lock().unwrap();
        buffer.latest()?;
        Ok(buffer.last_change)
    }
    pub fn seq(&self) -> u64 {
        self.gate
            .0
            .lock()
            .unwrap()
            .frames
            .back()
            .map_or(0, |f| f.seq)
    }
    pub fn describe(&self) -> Value {
        let b = self.gate.0.lock().unwrap();
        let keys: Vec<_> = b
            .key_times
            .iter()
            .map(|(seq, ms)| json!({"seq":seq,"ms":ms}))
            .collect();
        json!({
            "source": self.source, "onChange": b.on_change, "frames": b.frames.back().map(|f|f.seq),
            "buffered": b.frames.len(), "capacity": CAPACITY,
            "keyframes": b.key_count, "recentKeyframes": keys,
            "latestKeyframe": b.key.as_ref().map(|f|f.seq), "error": b.error
        })
    }
    pub async fn next(&mut self, arm: Option<Vec<Rect>>) -> Result<Arc<Frame>> {
        self.health()?;
        // 连续流等待下一帧。按变化推送的真机允许读取最新状态，点击前仍须复核应用和控件。
        if !self.on_change() {
            self.notices.borrow_and_update();
            self.notices
                .changed()
                .await
                .context("stream_disconnected")?;
        }
        let mut state = self.gate.0.lock().unwrap();
        match arm {
            Some(regions) => state.arm(regions),
            None => Ok(state.latest()?.clone()),
        }
    }
    // 大范围变化只触发重新核对控件树，不能让局部动画取消无关的读取任务。
    pub async fn scene_change(&self, since: u64) -> Result<u64> {
        let mut rx = self.notices.clone();
        loop {
            rx.borrow_and_update();
            {
                let buffer = self.gate.0.lock().unwrap();
                buffer.latest()?;
                if let Some(frame) = &buffer.key
                    && frame.seq > since
                {
                    return Ok(frame.seq);
                }
            }
            rx.changed().await.context("stream_disconnected")?;
        }
    }
    pub async fn interruption(&self) -> anyhow::Error {
        match self.control() {
            Some(c) => c.interruption().await,
            None => std::future::pending().await,
        }
    }

    // 内容重复的帧不会触发读树。上限用于仅更新可访问性树、没有新画面的设备。
    pub async fn wake(&self, seq: u64, limit: Duration) -> Result<()> {
        let mut rx = self.notices.clone();
        let event = async {
            loop {
                rx.borrow_and_update();
                {
                    let buffer = self.gate.0.lock().unwrap();
                    buffer.latest()?;
                    if buffer.last_change > seq {
                        return Ok(());
                    }
                }
                rx.changed().await.context("stream_disconnected")?;
            }
        };
        match timeout(limit, event).await {
            Ok(result) => result,
            Err(_) => self.health(),
        }
    }

    pub async fn settle_frame(&mut self) -> Result<()> {
        if self.on_change() {
            self.wake(self.seq(), Duration::from_millis(90)).await
        } else {
            self.next(None).await.map(|_| ())
        }
    }
    pub async fn failure(&self) -> anyhow::Error {
        let mut rx = self.notices.clone();
        loop {
            if let Err(e) = self.health() {
                return e;
            }
            if rx.changed().await.is_err() {
                return anyhow::anyhow!("stream_disconnected");
            }
        }
    }
}

// Android 的 Argent 预览不带 Content-Length。静屏时下一条 multipart 边界可能一直不来，
// 按 JPEG 结束标志补长度，让 FFmpeg 立即交付完整帧，不复制静帧。
async fn android_frames(
    url: &str,
    input: &mut tokio::process::ChildStdin,
) -> Result<std::convert::Infallible> {
    let mut stream = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()?
        .get(url)
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = stream.chunk().await? {
        let mut from = bytes.len().saturating_sub(1);
        bytes.extend_from_slice(&chunk);
        while let Some(pos) = bytes[from..].windows(2).position(|b| b == [0xff, 0xd9]) {
            let end = from + pos + 2;
            let start = bytes[..end]
                .windows(2)
                .position(|b| b == [0xff, 0xd8])
                .context("invalid_jpeg")?;
            input
                .write_all(
                    format!(
                        "--Frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
                        end - start
                    )
                    .as_bytes(),
                )
                .await?;
            input.write_all(&bytes[start..end]).await?;
            input.write_all(b"\r\n").await?;
            bytes.drain(..end);
            from = 0;
        }
        ensure!(bytes.len() <= 16 * 1024 * 1024, "oversize_frame");
    }
    bail!("stream_disconnected")
}

async fn read_frame(r: &mut (impl AsyncBufRead + Unpin)) -> Result<RgbaImage> {
    let mut size = [0usize; 2];
    for prefix in [
        "P7",
        "WIDTH ",
        "HEIGHT ",
        "DEPTH 4",
        "MAXVAL 255",
        "TUPLTYPE RGB_ALPHA",
        "ENDHDR",
    ] {
        let mut line = String::new();
        r.read_line(&mut line).await?;
        let tail = line
            .trim_end()
            .strip_prefix(prefix)
            .context("invalid_pam")?;
        match prefix {
            "WIDTH " => size[0] = tail.parse()?,
            "HEIGHT " => size[1] = tail.parse()?,
            _ => ensure!(tail.is_empty(), "invalid_pam"),
        }
    }
    let [w, h] = size;
    let n = w
        .checked_mul(h)
        .filter(|n| *n > 0 && *n <= MAX_PIXELS)
        .context("invalid_stream_size")?;
    let mut bytes = vec![0; n * 4];
    r.read_exact(&mut bytes).await?;
    RgbaImage::from_raw(w as u32, h as u32, bytes).context("invalid_pam")
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn local_flash_survives_eviction_without_invalidating_other_targets() {
        let left = Rect {
            x: 0.,
            y: 0.,
            width: 0.5,
            height: 1.,
        };
        let right = Rect { x: 0.5, ..left };
        let mut b = Buffer::default();
        let base = RgbaImage::new(20, 10);
        b.push(base.clone()).unwrap();
        b.arm(vec![left, right]).unwrap();
        let mut flash = base.clone();
        flash.put_pixel(3, 3, Rgba([23, 0, 0, 255]));
        b.push(flash.clone()).unwrap();
        b.check(left).unwrap();
        flash.put_pixel(3, 3, Rgba([24, 0, 0, 255]));
        assert!(!b.push(flash).unwrap().key);
        for _ in 0..CAPACITY {
            b.push(base.clone()).unwrap();
        }
        assert_eq!(b.key_count, 1);
        assert_eq!(b.check(left).unwrap_err().to_string(), "stale_target");
        b.check(right).unwrap();
        assert_eq!(b.frames.len(), CAPACITY);
        assert!(Arc::ptr_eq(&b.frames[0].pixels, &b.frames[1].pixels));
        assert!(matches!(b.after(2), Err(e) if e.to_string()=="stream_buffer_overrun"));
        assert_eq!(b.after(3).unwrap().unwrap().seq, 4);
        b.arm(vec![left]).unwrap();
        b.check(left).unwrap();
    }

    #[test]
    fn cumulative_changes_compare_to_last_visual_keyframe() {
        let mut b = Buffer::default();
        let mut img = RgbaImage::new(10, 10);
        assert!(b.push(img.clone()).unwrap().key);
        img.put_pixel(0, 0, Rgba([255; 4]));
        assert!(!b.push(img.clone()).unwrap().key);
        img.put_pixel(1, 0, Rgba([255; 4]));
        assert!(b.push(img.clone()).unwrap().key);
        assert!(!b.push(img).unwrap().key);
        assert_eq!(b.key_count, 2);
        assert_eq!(b.key.unwrap().seq, 3);
    }

    #[test]
    fn reject_remote_urls_credentials_and_unknown_protocols() {
        for url in [
            "http://example.com",
            "tcp://localhost",
            "file:///tmp/a",
            "http://user@localhost/",
            "http://localhost/?token=x",
        ] {
            assert!(format(url).is_err());
        }
    }
}
