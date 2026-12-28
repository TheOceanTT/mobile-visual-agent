use crate::{live::Frame, visual::Rect};
use anyhow::Result;
use image::RgbaImage;
use serde::Serialize;
use std::{sync::Arc, time::Instant};

const QUIET_MS: u64 = 500;
const CHANGE_PPM: u32 = 100;
pub const MAX_GAP_MS: u64 = 250;

// 每行用 64 位记录水平方向的颜色边缘。保留原始行距，避免小幅滚动被缩图抹掉。
struct Signature {
    edges: Vec<u64>,
    colors: Vec<[u8; 3]>,
}

impl Signature {
    fn read(img: &RgbaImage, region: Rect) -> Result<Self> {
        let (x, y, w, h) = region.bounds(img)?;
        let mut edges = Vec::with_capacity(h as usize);
        let mut colors = Vec::with_capacity(h as usize * 64);
        for row in y..y + h {
            let mut bits = 0u64;
            let mut prev = img.get_pixel(x, row);
            for i in 0..64 {
                let p = img.get_pixel(x + i * w / 64, row);
                if (0..3).any(|c| p[c].abs_diff(prev[c]) >= 40) {
                    bits |= 1 << i;
                }
                colors.push([p[0], p[1], p[2]]);
                prev = p;
            }
            edges.push(bits);
        }
        Ok(Self { edges, colors })
    }

    fn bottom_gap(&self) -> Option<usize> {
        self.edges.iter().rev().position(|v| v.count_ones() >= 2)
    }

    fn change(&self, prev: &Self) -> u32 {
        let n = self
            .colors
            .iter()
            .zip(&prev.colors)
            .filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) >= 24))
            .count();
        (n * 1_000_000 / self.colors.len()) as u32
    }

    fn shift(&self, prev: &Self) -> Option<i32> {
        let h = self.edges.len();
        let limit = (h / 4).min(128) as i32;
        let support: u32 = self
            .edges
            .iter()
            .chain(&prev.edges)
            .map(|v| v.count_ones())
            .sum();
        if support < 32 {
            return None;
        }
        // 位移前后的边缘重合程度。重复纹理、纯色和弱匹配无法可靠定位。
        let mut best = (0, 0);
        let mut second = 0;
        for dy in -limit..=limit {
            let before = &prev.edges[(-dy).max(0) as usize..];
            let after = &self.edges[dy.max(0) as usize..];
            let score: u32 = before
                .iter()
                .zip(after)
                .map(|(a, b)| (a & b).count_ones())
                .sum();
            if score > best.0 {
                second = best.0;
                best = (score, dy);
            } else {
                second = second.max(score);
            }
        }
        (best.0 * 10 >= support * 3 && best.0 > second).then_some(best.1)
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub seq: u64,
    pub ms: u64,
    pub gap_ms: u64,
    pub changed_ppm: u32,
    pub dy: Option<i32>,
    pub bottom_gap_px: Option<usize>,
    pub resumed_after_ms: Option<u64>,
    pub reversed: bool,
    pub reverted: bool,
}

impl Sample {
    pub fn changed(&self) -> bool {
        self.changed_ppm >= CHANGE_PPM
    }
}

#[derive(Clone)]
pub struct Point {
    pub sample: Sample,
    pub frame: Arc<Frame>,
}

pub struct Tracker {
    region: Rect,
    origin: Instant,
    last_change: Option<u64>,
    motion: Option<(i32, u64)>,
    signature: Signature,
    before_change: Option<Signature>,
    pub last: Point,
}

impl Tracker {
    pub fn new(frame: Arc<Frame>, region: Rect, origin: Instant) -> Result<Self> {
        let signature = Signature::read(&frame.pixels, region)?;
        let sample = Sample {
            seq: frame.seq,
            ms: 0,
            gap_ms: 0,
            changed_ppm: 0,
            dy: None,
            bottom_gap_px: signature.bottom_gap(),
            resumed_after_ms: None,
            reversed: false,
            reverted: false,
        };
        Ok(Self {
            region,
            origin,
            last_change: None,
            motion: None,
            signature,
            before_change: None,
            last: Point { frame, sample },
        })
    }

    pub fn push(&mut self, frame: Arc<Frame>) -> Result<Point> {
        let ms = frame.instant.duration_since(self.origin).as_millis() as u64;
        let gap_ms = ms - self.last.sample.ms;
        let mut changed_ppm = 0;
        let mut dy = None;
        let mut reverted = false;
        if !Arc::ptr_eq(&self.last.frame.pixels, &frame.pixels) {
            let next = Signature::read(&frame.pixels, self.region)?;
            changed_ppm = next.change(&self.signature);
            if changed_ppm > 0 {
                dy = next.shift(&self.signature);
            }
            // 快速 A→B→A 即使小于本窗口的最大变化，也单独保留 B 与恢复帧。
            if changed_ppm >= CHANGE_PPM {
                reverted = self.last_change.is_some_and(|t| ms - t <= QUIET_MS)
                    && self
                        .before_change
                        .as_ref()
                        .is_some_and(|base| next.change(base) < CHANGE_PPM);
                self.before_change = Some(std::mem::replace(&mut self.signature, next));
            } else {
                self.signature = next;
            }
        }
        let mut resumed_after_ms = None;
        if changed_ppm >= CHANGE_PPM {
            resumed_after_ms = self
                .last_change
                .replace(ms)
                .map(|t| ms - t)
                .filter(|d| *d >= QUIET_MS);
        }
        let mut reversed = false;
        if let Some(d) = dy.filter(|d| *d != 0) {
            reversed = self
                .motion
                .replace((d, ms))
                .is_some_and(|(prev, t)| ms - t <= QUIET_MS && prev.signum() != d.signum());
        }
        let sample = Sample {
            seq: frame.seq,
            ms,
            gap_ms,
            changed_ppm,
            dy,
            bottom_gap_px: self.signature.bottom_gap(),
            resumed_after_ms,
            reversed,
            reverted,
        };
        Ok(std::mem::replace(&mut self.last, Point { frame, sample }))
    }
}

// 慢请求期间只保留一个可合并窗口。首尾、最显著变化和异常各保留相邻两帧。
pub struct Window {
    pub first: Point,
    peak: Option<(Point, Point)>,
    event: Option<(Point, Point)>,
    pub events: Vec<u64>,
    pub changes: usize,
    pub max_gap_ms: u64,
}

impl Window {
    pub fn new(first: Point) -> Self {
        Self {
            first,
            peak: None,
            event: None,
            events: Vec::new(),
            changes: 0,
            max_gap_ms: 0,
        }
    }

    pub fn add(&mut self, before: Point, now: &Point) {
        let s = &now.sample;
        self.max_gap_ms = self.max_gap_ms.max(s.gap_ms);
        if s.changed() {
            self.changes += 1;
            if self
                .peak
                .as_ref()
                .is_none_or(|(_, p)| s.changed_ppm > p.sample.changed_ppm)
            {
                self.peak = Some((before.clone(), now.clone()));
            }
        }
        let edge_jump = s
            .bottom_gap_px
            .zip(before.sample.bottom_gap_px)
            .is_some_and(|(a, b)| a.abs_diff(b) >= 16);
        if s.changed()
            && (edge_jump
                || s.reverted
                || s.reversed
                || s.resumed_after_ms.is_some()
                || s.dy.is_some_and(|d| d.abs() >= 40))
        {
            self.events.push(s.seq);
            let peak_seq = self.peak.as_ref().map(|(_, p)| p.sample.seq);
            if self
                .event
                .as_ref()
                .is_none_or(|(_, p)| Some(p.sample.seq) == peak_seq)
            {
                self.event = Some((before, now.clone()));
            }
        }
    }

    pub fn ready(&self, last: &Point) -> bool {
        self.trigger(last).is_some()
    }

    pub fn trigger(&self, last: &Point) -> Option<&'static str> {
        let elapsed = last.sample.ms - self.first.sample.ms;
        if !self.events.is_empty() {
            Some("event")
        } else if self.changes > 0 && elapsed >= 2000 {
            Some("activity")
        } else {
            None
        }
    }

    pub fn frames(self, last: Point) -> (Vec<Point>, usize) {
        let mut frames = vec![self.first, last];
        for (before, after) in [self.peak, self.event].into_iter().flatten() {
            frames.extend([before, after]);
        }
        frames.sort_by_key(|p| p.sample.seq);
        frames.dedup_by_key(|p| p.sample.seq);
        let missed = self
            .events
            .iter()
            .filter(|&&seq| {
                !frames
                    .windows(2)
                    .any(|pair| pair[0].sample.seq == seq - 1 && pair[1].sample.seq == seq)
            })
            .count();
        (frames, missed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::time::Duration;

    const FULL: Rect = Rect {
        x: 0.,
        y: 0.,
        width: 1.,
        height: 1.,
    };

    fn frame(start: Instant, seq: u64, ms: u64, offset: u32) -> Arc<Frame> {
        let mut img = RgbaImage::new(64, 120);
        for y in [5, 11, 14, 23, 37, 48, 49, 65, 81, 85] {
            for x in (0..64).step_by(4) {
                img.put_pixel(x, y + offset, Rgba([255; 4]));
            }
        }
        Arc::new(Frame {
            pixels: Arc::new(img),
            received: 0,
            seq,
            key: false,
            instant: start + Duration::from_millis(ms),
        })
    }

    #[test]
    fn track_scroll_reversal_and_resume_across_window_boundaries() {
        let t = Instant::now();
        let mut tracker = Tracker::new(frame(t, 1, 0, 6), FULL, t).unwrap();
        tracker.push(frame(t, 2, 40, 2)).unwrap();
        assert_eq!(tracker.last.sample.dy, Some(-4));
        let mut window = Window::new(tracker.last.clone());
        for (seq, ms, offset) in [
            (3, 80, 6),
            (4, 240, 6),
            (5, 440, 6),
            (6, 640, 6),
            (7, 760, 3),
        ] {
            let before = tracker.push(frame(t, seq, ms, offset)).unwrap();
            window.add(before, &tracker.last);
            if seq == 3 {
                assert!(tracker.last.sample.reversed);
                assert!(tracker.last.sample.reverted);
                assert_eq!(tracker.last.sample.dy, Some(4));
                assert_eq!(tracker.last.sample.bottom_gap_px, Some(28));
            }
        }
        assert_eq!(tracker.last.sample.resumed_after_ms, Some(680));
        assert_eq!(window.events, [3, 7]);
        assert_eq!(window.max_gap_ms, 200);
        assert_eq!(window.changes, 2);
    }

    #[test]
    fn short_local_flash_is_retained_beside_a_larger_change() {
        let t = Instant::now();
        let mut tracker = Tracker::new(frame(t, 1, 0, 0), FULL, t).unwrap();
        let mut window = Window::new(tracker.last.clone());
        for seq in 2..=16 {
            let mut next = frame(t, seq, 40 * seq, 4);
            if seq == 5 {
                let img = Arc::make_mut(&mut Arc::get_mut(&mut next).unwrap().pixels);
                img.put_pixel(1, 1, Rgba([255; 4]));
            }
            let before = tracker.push(next).unwrap();
            window.add(before, &tracker.last);
        }
        let (points, missed) = window.frames(tracker.last);
        assert_eq!(missed, 0);
        assert_eq!(
            points.iter().map(|p| p.sample.seq).collect::<Vec<_>>(),
            [1, 2, 5, 6, 16]
        );
    }

    #[test]
    fn ignore_motion_outside_the_observed_region() {
        let t = Instant::now();
        let mut tracker = Tracker::new(
            frame(t, 1, 0, 0),
            Rect {
                y: 0.9,
                height: 0.1,
                ..FULL
            },
            t,
        )
        .unwrap();
        tracker.push(frame(t, 2, 40, 8)).unwrap();
        assert_eq!(tracker.last.sample.changed_ppm, 0);
        assert_eq!(tracker.last.sample.dy, None);
        assert_eq!(tracker.last.sample.bottom_gap_px, None);
    }
}
