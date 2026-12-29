use super::geometry::{Gesture, Point};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use openh264::{decoder::Decoder, formats::YUVSource};
use regex::Regex;
use skyphone::{
    adb::Adb,
    gestures::{GestureStep, POINTER_FINGER_0, TouchPhase},
    scrcpy::{
        self, ScrcpyGuard,
        control::ControlHandle,
        protocol::{VideoPacket, read_video_packet},
    },
};
use std::sync::OnceLock;
use tokio::net::TcpStream;

pub async fn serial(requested: Option<&str>) -> Result<String> {
    let adb = Adb::discover(None).context("adb_required")?;
    let all = adb.online_serials().await.context("device_list_failed")?;
    if let Some(s) = requested {
        ensure!(all.iter().any(|d| d == s), "device_unavailable");
        return Ok(s.into());
    }
    ensure!(!all.is_empty(), "device_unavailable");
    ensure!(all.len() == 1, "ambiguous_device");
    Ok(all[0].clone())
}

pub struct Android {
    adb: Adb,
    serial: String,
    session: Option<(ScrcpyGuard, ControlHandle)>,
    size: std::sync::Arc<OnceLock<Point>>,
}
impl Android {
    pub fn new(serial: String) -> Result<Self> {
        Ok(Self {
            adb: Adb::discover(None).context("adb_required")?,
            serial,
            session: None,
            size: Default::default(),
        })
    }
    pub async fn video(&mut self) -> Result<Video> {
        let s = scrcpy::start_scrcpy(&self.adb, &self.serial, scrcpy::ScrcpyConfig::default())
            .await
            .context("scrcpy_start_failed")?;
        self.session = Some((s.guard, s.control));
        Ok(Video {
            tcp: s.video,
            decoder: Decoder::new()?,
            config: vec![],
            size: self.size.clone(),
        })
    }
    pub async fn close(&mut self) {
        if let Some((mut guard, _)) = self.session.take() {
            guard.cleanup().await;
        }
    }
    pub async fn screen(&self) -> Result<String> {
        Ok(STANDARD.encode(
            self.adb
                .screenshot_png(&self.serial)
                .await
                .context("screenshot_failed")?,
        ))
    }
    pub async fn foreground(&self) -> Result<String> {
        let text = self
            .adb
            .shell(&self.serial, "dumpsys window displays")
            .await
            .context("foreground_unknown")?;
        focused(&text)
    }
    pub async fn metrics(&self) -> Result<(Point, u8)> {
        let text = self
            .adb
            .shell(&self.serial, "dumpsys input")
            .await
            .context("unknown_orientation")?;
        let rotation = Regex::new(r"(?m)^\s*SurfaceOrientation:\s*([0-3])\s*$")?
            .captures(&text)
            .context("unknown_orientation")?[1]
            .parse()?;
        Ok((*self.size.get().context("invalid_geometry")?, rotation))
    }
    pub async fn perform(&self, gesture: Gesture) -> Result<()> {
        let control = &self.session.as_ref().context("scrcpy_not_started")?.1;
        write_gesture(
            control,
            *self.size.get().context("invalid_geometry")?,
            gesture,
        )
        .await
    }
}

async fn write_gesture(control: &ControlHandle, (w, h): Point, gesture: Gesture) -> Result<()> {
    match gesture {
        Gesture::Tap((x, y)) => control.tap_pixel(x, y, w, h).await,
        _ => control.run_gesture_sequence(path(gesture), w, h).await,
    }
    .context("scrcpy_input_failed")
}
fn focused(text: &str) -> Result<String> {
    let unique = |pattern: &str| -> Result<String> {
        let re = Regex::new(pattern)?;
        let mut entries = re.captures_iter(text);
        let name = entries.next().context("foreground_unknown")?[1].to_owned();
        ensure!(entries.next().is_none(), "foreground_unknown");
        Ok(name)
    };
    let window = unique(r"mCurrentFocus=Window\{[^\n}]*?\bu\d+\s+([\w.]+)/")?;
    let app = unique(r"mFocusedApp=ActivityRecord\{[^\n}]*?\bu\d+\s+([\w.]+)/")?;
    ensure!(window == app, "foreground_unknown");
    Ok(app)
}
fn path(gesture: Gesture) -> Vec<GestureStep> {
    let step = |(x, y), phase, delay_after_ms| GestureStep {
        pointer_id: POINTER_FINGER_0,
        phase,
        x,
        y,
        delay_after_ms,
    };
    match gesture {
        Gesture::Hold(p) => vec![step(p, TouchPhase::Down, 800), step(p, TouchPhase::Up, 0)],
        Gesture::Swipe(a, b) => {
            let mut steps = vec![step(a, TouchPhase::Down, 16)];
            for i in 1..=21 {
                let mix = |a: u32, b: u32| (a * (21 - i) + b * i) / 21;
                steps.push(step((mix(a.0, b.0), mix(a.1, b.1)), TouchPhase::Move, 16));
            }
            steps.push(step(b, TouchPhase::Up, 0));
            steps
        }
        Gesture::Tap(_) => unreachable!(),
    }
}

pub struct Video {
    tcp: TcpStream,
    decoder: Decoder,
    config: Vec<u8>,
    size: std::sync::Arc<OnceLock<Point>>,
}
impl Video {
    pub async fn next(&mut self) -> Result<image::RgbaImage> {
        loop {
            match read_video_packet(&mut self.tcp)
                .await?
                .context("stream_disconnected")?
            {
                VideoPacket::StreamMeta { width, height } => {
                    ensure!(
                        *self.size.get_or_init(|| (width, height)) == (width, height),
                        "geometry_changed"
                    );
                }
                VideoPacket::CodecConfig { data } => self.config = data.to_vec(),
                VideoPacket::Frame { data, .. } => {
                    let packet = if self.config.is_empty() {
                        data
                    } else {
                        self.config.extend_from_slice(&data);
                        std::mem::take(&mut self.config).into()
                    };
                    if let Some(yuv) = self.decoder.decode(&packet)? {
                        let (w, h) = yuv.dimensions();
                        let dims = (w as u32, h as u32);
                        ensure!(*self.size.get_or_init(|| dims) == dims, "geometry_changed");
                        let mut frame = image::RgbaImage::new(dims.0, dims.1);
                        yuv.write_rgba8(frame.as_mut());
                        return Ok(frame);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_and_finger_path() -> Result<()> {
        let window = "mCurrentFocus=Window{abc u0 org.example/.Home}\nmFocusedApp=ActivityRecord{ab u0 org.example/.Home}";
        assert_eq!(focused(window)?, "org.example");
        assert!(focused(&window.replacen("org.example", "alert", 1)).is_err());
        let swipe = path(Gesture::Swipe((200, 700), (200, 50)));
        assert_eq!(swipe.first().unwrap().phase, TouchPhase::Down);
        assert_eq!(swipe.last().unwrap().phase, TouchPhase::Up);
        assert_eq!(swipe.last().unwrap().y, 50);
        assert_eq!(path(Gesture::Hold((5, 9)))[0].delay_after_ms, 800);
        Ok(())
    }

    #[tokio::test]
    async fn scrcpy_packets_decode_and_rotation_invalidates_stream() -> Result<()> {
        use openh264::{
            encoder::Encoder,
            formats::{RgbSliceU8, YUVBuffer},
        };
        use skyphone::scrcpy::protocol::{FLAG_KEYFRAME, FLAG_STREAM_META};
        use tokio::{io::AsyncWriteExt, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let tcp = TcpStream::connect(listener.local_addr()?).await?;
        let (mut tx, _) = listener.accept().await?;
        let mut video = Video {
            tcp,
            decoder: Decoder::new()?,
            config: vec![],
            size: Default::default(),
        };
        let rgb = [255; 96 * 64 * 3];
        let yuv = YUVBuffer::from_rgb_source(RgbSliceU8::new(&rgb, (96, 64)));
        let bytes = Encoder::new()?.encode(&yuv)?.to_vec();
        tx.write_u64(FLAG_STREAM_META | 96).await?;
        tx.write_u32(64).await?;
        tx.write_u64(FLAG_KEYFRAME).await?;
        tx.write_u32(bytes.len() as u32).await?;
        tx.write_all(&bytes).await?;
        tx.write_u64(FLAG_STREAM_META | 64).await?;
        tx.write_u32(96).await?;
        tx.shutdown().await?;
        let frame = video.next().await?;
        assert_eq!(frame.dimensions(), (96, 64));
        assert!(frame.get_pixel(0, 0)[0] > 235);
        assert_eq!(
            video.next().await.unwrap_err().to_string(),
            "geometry_changed"
        );
        Ok(())
    }

    #[tokio::test]
    async fn scrcpy_control_uses_stream_pixels_for_down_and_up() -> Result<()> {
        use tokio::{io::AsyncReadExt, net::TcpListener};
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let (reader, writer) = TcpStream::connect(listener.local_addr()?)
            .await?
            .into_split();
        let (mut device, _) = listener.accept().await?;
        let control = ControlHandle::new(reader, writer, false);
        write_gesture(&control, (480, 960), Gesture::Tap((120, 700))).await?;
        let mut packet = [0; 64];
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            device.read_exact(&mut packet),
        )
        .await??;
        for (i, part) in packet.chunks_exact(32).enumerate() {
            assert_eq!(&part[0..2], &[2, i as u8]);
            assert_eq!(&part[10..14], &120u32.to_be_bytes());
            assert_eq!(&part[14..18], &700u32.to_be_bytes());
            assert_eq!(&part[18..20], &480u16.to_be_bytes());
            assert_eq!(&part[20..22], &960u16.to_be_bytes());
        }
        Ok(())
    }
}
