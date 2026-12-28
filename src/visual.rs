use anyhow::{Context, Result, ensure};
use image::{ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Cursor,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::process::Command;

const CHANNEL_DELTA: u8 = 24;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn contains(self, child: Self) -> bool {
        child.valid()
            && child.x >= self.x
            && child.y >= self.y
            && child.x + child.width <= self.x + self.width + 1e-9
            && child.y + child.height <= self.y + self.height + 1e-9
    }
    pub fn valid(self) -> bool {
        self.x >= 0.
            && self.y >= 0.
            && self.width > 0.
            && self.height > 0.
            && self.x + self.width <= 1.
            && self.y + self.height <= 1.
    }
    pub fn bounds(self, img: &RgbaImage) -> Result<(u32, u32, u32, u32)> {
        ensure!(self.valid(), "invalid_bounds");
        let w = img.width() as f64;
        let h = img.height() as f64;
        let x = (self.x * w).floor() as u32;
        let y = (self.y * h).floor() as u32;
        let width = ((self.x + self.width) * w).ceil() as u32 - x;
        let height = ((self.y + self.height) * h).ceil() as u32 - y;
        ensure!(width > 0 && height > 0, "invalid_bounds");
        Ok((x, y, width, height))
    }
    pub fn changed(self, a: &RgbaImage, b: &RgbaImage) -> Result<bool> {
        ensure!(a.dimensions() == b.dimensions(), "geometry_changed");
        let (x, y, width, height) = self.bounds(a)?;
        for row in y..y + height {
            let start = ((row * a.width() + x) * 4) as usize;
            let end = start + width as usize * 4;
            if a.as_raw()[start..end]
                .chunks_exact(4)
                .zip(b.as_raw()[start..end].chunks_exact(4))
                .any(|(l, r)| (0..3).any(|i| l[i].abs_diff(r[i]) >= CHANNEL_DELTA))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn crop(self, img: &RgbaImage) -> Result<RgbaImage> {
        let (x, y, width, height) = self.bounds(img)?;
        Ok(image::imageops::crop_imm(img, x, y, width, height).to_image())
    }
}
pub fn normalize(image: RgbaImage, base: &RgbaImage) -> RgbaImage {
    if image.dimensions() == base.dimensions() {
        image
    } else {
        image::imageops::resize(
            &image,
            base.width(),
            base.height(),
            image::imageops::FilterType::Triangle,
        )
    }
}
pub fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    Ok(image::load_from_memory_with_format(bytes, ImageFormat::Png)?.into_rgba8())
}
pub fn png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut b = Cursor::new(Vec::new());
    img.write_to(&mut b, ImageFormat::Png)?;
    Ok(b.into_inner())
}
pub fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_millis() as i64
}

pub fn difference(a: &RgbaImage, b: &RgbaImage) -> Result<f64> {
    ensure!(a.dimensions() == b.dimensions(), "geometry_changed");
    let changed = a
        .pixels()
        .zip(b.pixels())
        .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) >= CHANNEL_DELTA))
        .count();
    Ok(changed as f64 / (a.width() as f64 * a.height() as f64))
}
const WINDOW: i64 = 2000;
const GAP: i64 = 250;
#[derive(Serialize)]
struct Sample {
    seq: i64,
    ms: i64,
    delta: f64,
    state: &'static str,
}
fn review(reason: &str) -> Value {
    json!({"status":"review","reason":reason})
}
fn assess(samples: Vec<Sample>, covered: bool, short: &str) -> Value {
    let mut largest = 0;
    let mut last = 0;
    let mut first = None;
    let mut uncertain = false;
    for s in &samples {
        largest = largest.max(s.ms - last);
        last = s.ms;
        if s.state == "before" {
            first.get_or_insert(s.seq);
        }
        uncertain |= s.state != "after" || s.delta < 0.02;
    }
    largest = largest.max(WINDOW - last);
    let (status, reason) = if first.is_some() {
        ("fail", Some("visual_reverted"))
    } else if uncertain {
        ("review", Some("visual_unconfirmed"))
    } else if largest > GAP {
        ("review", Some("sampling_gap"))
    } else if !covered {
        ("review", Some(short))
    } else {
        ("pass", None)
    };
    json!({"status":status,"reason":reason,"firstDifference":first,"largestGap":largest,"windowMs":WINDOW,"maxGapMs":GAP,"samples":samples})
}
// 同一步内正文和动作区域共用预算。逐帧时间戳独立保留，连续相同的像素只存一份。
const PATCH_BUDGET: usize = 64 * 1024 * 1024;

struct Frame {
    ms: i64,
    decoded: i64,
    delta: f64,
    patch: Option<Arc<RgbaImage>>,
}

#[derive(Default)]
struct Series {
    frames: Vec<Frame>,
}
impl Series {
    fn record(
        &mut self,
        ms: i64,
        decoded: i64,
        delta: f64,
        patch: Option<RgbaImage>,
        remaining: &mut usize,
    ) {
        let patch = patch.and_then(|image| {
            if let Some(previous) = self.last_patch()
                && **previous == image
            {
                return Some(previous.clone());
            }
            *remaining = remaining.checked_sub(image.len())?;
            Some(Arc::new(image))
        });
        self.frames.push(Frame {
            ms,
            decoded,
            delta,
            patch,
        });
    }
    fn last_patch(&self) -> Option<&Arc<RgbaImage>> {
        self.frames.last()?.patch.as_ref()
    }
    fn evidence(&self, seq: usize) -> Result<Vec<u8>> {
        png(self.frames[seq - 1]
            .patch
            .as_ref()
            .context("missing_failure_frame")?)
    }
}

pub enum WatchMode {
    Reversion,
    White,
    Content(Option<Additional>),
}
pub enum Additional {
    White(Rect),
    Reversion(Rect, RgbaImage),
}
struct Flash {
    seq: usize,
    evidence: Option<Vec<u8>>,
}
pub struct Watch<'a> {
    before: &'a RgbaImage,
    rect: Rect,
    origin: Option<i64>,
    primary: Series,
    button: Series,
    remaining: usize,
    mode: WatchMode,
    first_white: Option<Flash>,
    first_flash: Option<Flash>,
}
fn blank(image: &RgbaImage) -> bool {
    let white = image
        .pixels()
        .filter(|p| p[0] >= 245 && p[1] >= 245 && p[2] >= 245)
        .count();
    white as f64 >= image.width() as f64 * image.height() as f64 * 0.98
}
impl<'a> Watch<'a> {
    pub fn new(before: &'a RgbaImage, rect: Rect, mode: WatchMode) -> Self {
        Self {
            before,
            rect,
            origin: None,
            primary: Series::default(),
            button: Series::default(),
            remaining: PATCH_BUDGET,
            mode,
            first_flash: None,
            first_white: None,
        }
    }
    pub fn patch(&self, img: &RgbaImage) -> Result<RgbaImage> {
        Ok(normalize(self.rect.crop(img)?, self.before))
    }
    pub fn content_changed(&self, patch: &RgbaImage) -> Result<bool> {
        let Some(last) = self.primary.last_patch() else {
            return Ok(!self.primary.frames.is_empty());
        };
        Ok(difference(last, patch)? >= 0.02)
    }
    pub fn relocate(&mut self, rect: Rect) {
        self.rect = rect;
    }
    pub fn receive(
        &mut self,
        bytes: &[u8],
        written: i64,
        step: &mut Value,
        evidence: Option<&Path>,
    ) -> Result<()> {
        self.receive_image(&decode(bytes)?, written, step, evidence)
    }
    pub fn receive_image(
        &mut self,
        img: &RgbaImage,
        written: i64,
        step: &mut Value,
        evidence: Option<&Path>,
    ) -> Result<()> {
        self.receive_patch(img, self.patch(img)?, written, step, evidence)
    }
    pub fn receive_patch(
        &mut self,
        img: &RgbaImage,
        patch: RgbaImage,
        written: i64,
        step: &mut Value,
        evidence: Option<&Path>,
    ) -> Result<()> {
        let origin = *self.origin.get_or_insert(written);
        let ms = written - origin;
        let decoded = now() - origin;
        let delta = difference(self.before, &patch)?;
        let seq = self.primary.frames.len() + 1;
        if matches!(self.mode, WatchMode::Content(_)) && self.first_flash.is_none() && blank(&patch)
        {
            self.first_flash = Some(Flash {
                seq,
                evidence: evidence.map(|_| png(&patch)).transpose()?,
            });
        }
        let white_rect = match &self.mode {
            WatchMode::White => Some(self.rect),
            WatchMode::Content(Some(Additional::White(rect))) => Some(*rect),
            WatchMode::Content(Some(Additional::Reversion(rect, before))) => {
                let button = rect.crop(img)?;
                self.button.record(
                    ms,
                    decoded,
                    difference(before, &button)?,
                    Some(button),
                    &mut self.remaining,
                );
                None
            }
            _ => None,
        };
        if let Some(rect) = white_rect
            && self.first_white.is_none()
            && blank(img)
        {
            self.first_white = Some(Flash {
                seq,
                evidence: evidence.map(|_| png(&rect.crop(img)?)).transpose()?,
            });
        }
        let digest = hash(&patch);
        let mut entry = json!({"seq":seq,"ms":ms,"decodedMs":decoded,"delta":delta,"hash":digest});
        if let Some(dir) = evidence
            && step["live"]
                .as_array()
                .and_then(|a| a.last())
                .is_none_or(|v| v["hash"] != digest)
        {
            let name = format!("{}-live-{seq}.png", step["index"]);
            std::fs::write(dir.join(&name), png(&patch)?)?;
            entry["evidence"] = json!(name);
        }
        step["live"].as_array_mut().unwrap().push(entry);
        self.primary.record(
            ms,
            decoded,
            delta,
            (!matches!(self.mode, WatchMode::White)).then_some(patch),
            &mut self.remaining,
        );
        Ok(())
    }

    pub fn failure_crop(&mut self, result: &Value) -> Result<Vec<u8>> {
        let seq = result["firstDifference"]
            .as_u64()
            .context("missing_failure_frame")? as usize;
        if result["source"] == "reversion" && result["checks"].is_object() {
            return self.button.evidence(seq);
        }
        // 正文终态断言也可能失败，此时 reason 会变化，仍按首次异常帧取证。
        let flash = if result["reason"] == "white_screen" {
            self.first_white.as_mut()
        } else {
            self.first_flash.as_mut()
        };
        if let Some(f) = flash.filter(|f| f.seq == seq) {
            return f.evidence.take().context("missing_failure_frame");
        }
        self.primary.evidence(seq)
    }
    fn white_result(&self) -> Value {
        if let Some(flash) = &self.first_white {
            return json!({"status":"fail","reason":"white_screen","firstDifference":flash.seq});
        }
        let frames = &self.primary.frames;
        if frames.last().is_none_or(|f| f.ms < WINDOW) {
            return review("short_stream");
        }
        if frames.windows(2).any(|f| {
            f[1].ms <= f[0].ms || f[1].ms - f[0].ms > GAP || f[1].decoded - f[0].decoded > GAP
        }) || frames.iter().any(|f| f.decoded - f.ms > GAP)
        {
            return review("sampling_gap");
        }
        json!({"status":"pass","windowMs":WINDOW})
    }
    pub fn finish(&self, after: &RgbaImage) -> Result<Value> {
        if let Some(flash) = &self.first_flash
            && !blank(self.before)
            && !blank(after)
        {
            return Ok(json!({"status":"fail","reason":"white_flash","firstDifference":flash.seq}));
        }
        if matches!(self.mode, WatchMode::White) {
            return Ok(self.white_result());
        }
        self.primary.reversion(self.before, after)
    }

    pub fn combine(&self, content: Value, screen: &RgbaImage) -> Result<Value> {
        let WatchMode::Content(Some(check)) = &self.mode else {
            return Ok(content);
        };
        let (name, extra) = match check {
            Additional::White(_) => ("white", self.white_result()),
            Additional::Reversion(rect, before) => (
                "reversion",
                self.button.reversion(before, &rect.crop(screen)?)?,
            ),
        };
        let priority = |v: &Value| match v["status"].as_str() {
            Some("fail") => 2,
            Some("review") => 1,
            _ => 0,
        };
        let (source, mut result) = if priority(&extra) >= priority(&content) {
            (name, extra.clone())
        } else {
            ("content", content.clone())
        };
        result["source"] = json!(source);
        result["checks"] = json!({"content":content, (name):extra});
        Ok(result)
    }
}

impl Series {
    fn reversion(&self, before: &RgbaImage, after: &RgbaImage) -> Result<Value> {
        let sep = difference(before, after)?;
        if sep < 0.02 {
            return Ok(review("visual_unconfirmed"));
        }
        let (mut start, mut last, mut delivery, mut lag, mut covered) =
            (None, None, 0i64, 0i64, false);
        let mut samples = vec![];
        // 用最终样式定位观察起点，避免把触摸高亮当成选中。
        for (i, f) in self.frames.iter().enumerate() {
            if f.decoded < f.ms - 1 || i > 0 && f.ms <= self.frames[i - 1].ms {
                return Ok(review("invalid_frame_clock"));
            }
            let Some(patch) = &f.patch else {
                // 已经观察到的回退仍然有效，缺帧只能阻止通过。
                if samples.iter().any(|s: &Sample| s.state == "before") {
                    return Ok(assess(samples, false, "frame_budget_exceeded"));
                }
                return Ok(review("frame_budget_exceeded"));
            };
            let selected = difference(after, patch)? <= sep * 0.3;
            if selected {
                start.get_or_insert(f.ms);
            }
            let Some(t) = start else { continue };
            if let Some(prev) = last {
                delivery = delivery.max(f.decoded - prev);
            }
            last = Some(f.decoded);
            lag = lag.max(f.decoded - f.ms);
            let ms = f.ms - t;
            if ms <= WINDOW {
                samples.push(Sample {
                    seq: i as i64 + 1,
                    ms,
                    delta: f.delta,
                    state: if selected {
                        "after"
                    } else if f.delta <= sep * 0.25 {
                        "before"
                    } else {
                        "unknown"
                    },
                });
            }
            if ms >= WINDOW {
                covered = true;
                break;
            }
        }
        if start.is_none() {
            return Ok(review("visual_unconfirmed"));
        }
        let mut result = assess(samples, covered, "short_stream");
        if result["status"] == "pass" && delivery.max(lag) > GAP {
            result["status"] = json!("review");
            result["reason"] = json!("delivery_gap");
        }
        result["start"] = json!(start);
        result["largestDeliveryGap"] = json!(delivery);
        result["maxLagMs"] = json!(lag);
        Ok(result)
    }
}

fn distance(a: &[u8], b: &[u8]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y) as u64)
        .sum::<u64>() as f64
        / a.len() as f64
}
fn assess_clip(times: &[i64], pixels: &[&[u8]]) -> Result<Value> {
    ensure!(
        !times.is_empty() && times.len() == pixels.len() && times.windows(2).all(|p| p[1] > p[0]),
        "invalid_video_timeline"
    );
    let before = pixels[0];
    let after = pixels[pixels.len() - 1];
    let sep = distance(before, after);
    if sep < 4. {
        return Ok(review("no_visual_transition"));
    }
    let mut start = None;
    let mut samples = vec![];
    for (&pts, p) in times.iter().zip(pixels) {
        let delta = distance(before, p) / sep;
        let selected = distance(after, p) / sep < 0.3;
        if selected {
            start.get_or_insert(pts);
        }
        let Some(t) = start else { continue };
        if pts - t > WINDOW {
            break;
        }
        samples.push(Sample {
            seq: pts,
            ms: pts - t,
            delta,
            state: if selected {
                "after"
            } else if delta < 0.25 {
                "before"
            } else {
                "unknown"
            },
        });
    }
    let mut v = assess(
        samples,
        start.is_some_and(|s| times[times.len() - 1] - s >= WINDOW),
        "short_recording",
    );
    v["startPts"] = json!(start);
    v["decoded"] = json!(times.len());
    Ok(v)
}
pub async fn read_clip(clip: Value, r: Rect) -> Result<Value> {
    let path = clip["path"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing_video"))?;
    let result = async {
        if clip["warning"] == true {
            return Ok(review("recording_warning"));
        }
        let filter = format!(
            "crop=iw*{}:ih*{}:iw*{}:ih*{},scale=64:32,format=rgb24,showinfo",
            r.width, r.height, r.x, r.y
        );
        let out = Command::new("ffmpeg")
            .env_remove("GEMINI_API_KEY")
            .kill_on_drop(true)
            .args([
                "-nostdin",
                "-hide_banner",
                "-i",
                path,
                "-an",
                "-vf",
                &filter,
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .await?;
        ensure!(out.status.success(), "video_decode_failed");
        let times = regex::Regex::new(r"pts_time:\s*([-.\de+]+)")?
            .captures_iter(&String::from_utf8_lossy(&out.stderr))
            .map(|m| m[1].parse::<f64>().map(|t| (t * 1000.).round() as i64))
            .collect::<Result<Vec<_>, _>>()?;
        let size = 64 * 32 * 3;
        ensure!(
            times.len() * size == out.stdout.len(),
            "invalid_video_timeline"
        );
        assess_clip(&times, &out.stdout.chunks_exact(size).collect::<Vec<_>>())
    }
    .await;
    if clip["remove"] == true {
        std::fs::remove_file(path)?
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn measure(count: usize, omit: &[usize], revert: Option<usize>, lag: i64) -> Value {
        let img = |v| RgbaImage::from_pixel(8, 8, image::Rgba([v; 4]));
        let old = img(50);
        let new = img(230);
        let mut w = Watch::new(
            &old,
            Rect {
                x: 0.,
                y: 0.,
                width: 1.,
                height: 1.,
            },
            WatchMode::Reversion,
        );
        let mut step = json!({"live":[]});
        for i in 0..count {
            if !omit.contains(&i) {
                w.receive(
                    &png(if Some(i) == revert { &old } else { &new }).unwrap(),
                    (100 * i) as i64,
                    &mut step,
                    None,
                )
                .unwrap();
                let f = w.primary.frames.last_mut().unwrap();
                f.decoded = f.ms + lag;
            }
        }
        w.finish(&new).unwrap()
    }
    const FULL: Rect = Rect {
        x: 0.,
        y: 0.,
        width: 1.,
        height: 1.,
    };

    #[test]
    fn repeated_pixels_keep_all_timestamps_under_budget() {
        let old = RgbaImage::new(8, 8);
        let new = RgbaImage::from_pixel(8, 8, image::Rgba([200; 4]));
        let mut watch = Watch::new(&old, FULL, WatchMode::Reversion);
        watch.remaining = new.len();
        let mut step = json!({"live":[]});
        for i in 0..=20 {
            watch.receive_image(&new, i * 100, &mut step, None).unwrap();
            watch.primary.frames.last_mut().unwrap().decoded = i * 100;
        }
        assert_eq!(watch.remaining, 0);
        let result = watch.finish(&new).unwrap();
        assert_eq!(result["status"], "pass");
        assert_eq!(result["samples"].as_array().unwrap().len(), 21);
    }

    #[test]
    fn budget_cannot_hide_failure_or_produce_pass() {
        let old = RgbaImage::new(8, 8);
        let new = RgbaImage::from_pixel(8, 8, image::Rgba([200; 4]));
        for (capacity, expected) in [(1, "frame_budget_exceeded"), (2, "visual_reverted")] {
            let mut watch = Watch::new(&old, FULL, WatchMode::Reversion);
            watch.remaining = new.len() * capacity;
            let mut step = json!({"live":[]});
            for (i, img) in [&new, &old, &new].iter().enumerate() {
                watch
                    .receive_image(img, i as i64 * 100, &mut step, None)
                    .unwrap();
            }
            assert_eq!(watch.remaining, 0);
            assert!(watch.primary.last_patch().is_none());
            let result = watch.finish(&new).unwrap();
            assert_eq!(result["reason"], expected);
            if capacity == 2 {
                assert_eq!(decode(&watch.failure_crop(&result).unwrap()).unwrap(), old);
            } else {
                assert_eq!(result["status"], "review");
            }
        }
    }

    #[test]
    fn white_screen_is_checked_even_without_cached_pixels() {
        let old = RgbaImage::new(8, 8);
        let white = RgbaImage::from_pixel(8, 8, image::Rgba([255; 4]));
        let mut watch = Watch::new(
            &old,
            FULL,
            WatchMode::Content(Some(Additional::White(FULL))),
        );
        watch.remaining = 0;
        watch
            .receive_image(&white, 0, &mut json!({"live":[]}), None)
            .unwrap();
        let result = watch
            .combine(watch.finish(&white).unwrap(), &white)
            .unwrap();
        assert_eq!(
            result["checks"]["content"]["reason"],
            "frame_budget_exceeded"
        );
        assert_eq!(result["reason"], "white_screen");
        assert_eq!(result["status"], "fail");
    }

    #[test]
    fn full_window() {
        let v = measure(22, &[], None, 20);
        assert_eq!(v["status"], "pass");
        assert_eq!(v["samples"].as_array().unwrap().len(), 21);
        assert_eq!(v["largestGap"], 100);
    }
    #[test]
    fn one_reversal() {
        let v = measure(22, &[], Some(9), 20);
        assert_eq!(v["status"], "fail");
        assert_eq!(v["firstDifference"], 10);
    }
    #[test]
    fn gaps() {
        assert_eq!(measure(22, &[6, 7], None, 20)["reason"], "sampling_gap");
        assert_eq!(measure(20, &[], None, 20)["reason"], "short_stream");
        assert_eq!(measure(22, &[], None, 300)["reason"], "delivery_gap");
    }
    #[test]
    fn video() {
        let mut ts: Vec<_> = (0..26).map(|i| i * 100).collect();
        let mut p = vec![&[255u8][..]; 26];
        p[0] = &[0];
        assert_eq!(assess_clip(&ts, &p).unwrap()["status"], "pass");
        p[9] = &[0];
        assert_eq!(assess_clip(&ts, &p).unwrap()["firstDifference"], 900);
        p[9] = &[255];
        ts.drain(4..8);
        p.drain(4..8);
        assert_eq!(assess_clip(&ts, &p).unwrap()["reason"], "sampling_gap");
    }
}
