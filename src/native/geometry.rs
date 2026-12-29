use crate::{
    action::{Action, Direction},
    visual::Rect,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeometrySnapshot {
    pub video: (u32, u32),
    pub input: (u32, u32),
    pub rotation: u8,
}

pub type Point = (u32, u32);
#[derive(Debug, PartialEq)]
pub enum Gesture {
    Tap(Point),
    Hold(Point),
    Swipe(Point, Point),
}

impl GeometrySnapshot {
    // 两端都使用已旋转的屏幕方向。只允许等比例缩放，旋转后必须重新观察，不能旋转旧手势。
    pub fn new(video: Point, input: Point, rotation: u8) -> Result<Self> {
        let (w, h) = video;
        let (x, y) = input;
        ensure!(
            [w, h, x, y].into_iter().all(|v| (2..=16384).contains(&v)) && rotation < 4,
            "invalid_geometry"
        );
        ensure!(
            (w * y).abs_diff(h * x) <= 2 * (x + y + w + h),
            "geometry_changed"
        );
        Ok(Self {
            video,
            input,
            rotation,
        })
    }

    fn point(&self, x: f64, y: f64) -> Point {
        let map = |v: f64, n: u32| ((v * n as f64).round() as u32).min(n - 1);
        (map(x, self.input.0), map(y, self.input.1))
    }

    pub fn gesture(&self, r: Rect, op: Action<'_>) -> Result<Gesture> {
        ensure!(r.valid(), "invalid_bounds");
        let (x, y) = (r.x + r.width / 2., r.y + r.height / 2.);
        Ok(match op {
            Action::Tap => Gesture::Tap(self.point(x, y)),
            Action::LongPress => Gesture::Hold(self.point(x, y)),
            Action::Swipe { direction } | Action::Scroll { direction } => {
                let (dx, dy) = match direction {
                    Direction::Up => (0., -r.height * 0.3),
                    Direction::Down => (0., r.height * 0.3),
                    Direction::Left => (-r.width * 0.3, 0.),
                    Direction::Right => (r.width * 0.3, 0.),
                };
                let (a, b) = (self.point(x - dx, y - dy), self.point(x + dx, y + dy));
                ensure!(a != b, "invalid_bounds");
                Gesture::Swipe(a, b)
            }
            Action::Type { .. } => anyhow::bail!("vision_operation_forbidden"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_oriented_video_to_points_and_rejects_letterboxing() -> Result<()> {
        let r = Rect {
            x: 0.5,
            y: 0.,
            width: 0.5,
            height: 0.5,
        };
        for (video, input, rotation, center) in [
            ((640, 1386), (390, 844), 0, (293, 211)),
            ((844, 390), (844, 390), 1, (633, 98)),
            ((480, 960), (480, 960), 2, (360, 240)),
            ((960, 480), (960, 480), 3, (720, 120)),
        ] {
            let geo = GeometrySnapshot::new(video, input, rotation)?;
            assert_eq!(geo.gesture(r, Action::Tap)?, Gesture::Tap(center));
            assert!(
                matches!(geo.gesture(r,Action::Swipe{direction:Direction::Up})?,Gesture::Swipe((_,a),(_,b)) if a>b)
            );
        }
        assert!(GeometrySnapshot::new((640, 1200), (390, 844), 0).is_err());
        Ok(())
    }
}
