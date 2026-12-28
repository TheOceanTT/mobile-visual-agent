use crate::visual::{Rect, decode, difference, png};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Patch {
    pub rect: Rect,
    png: String,
}

impl Patch {
    pub fn capture(rect: Rect, image: &RgbaImage) -> Result<Self> {
        Ok(Self {
            rect,
            png: STANDARD.encode(png(&rect.crop(image)?)?),
        })
    }

    pub fn load(&self, screen: &RgbaImage) -> Result<Template> {
        let (x, y, w, h) = self.rect.bounds(screen)?;
        let bytes = STANDARD.decode(&self.png).context("invalid_visual_case")?;
        ensure!(
            bytes.len() >= 24
                && bytes[16..20] == w.to_be_bytes()
                && bytes[20..24] == h.to_be_bytes(),
            "invalid_visual_case"
        );
        Template::new(decode(&bytes)?, x, y, self.rect)
    }
}

pub(super) struct Template {
    rect: Rect,
    image: RgbaImage,
    origin: (u32, u32),
    samples: Vec<(u32, u32, u8)>,
}

fn gray(img: &RgbaImage, x: u32, y: u32) -> u8 {
    let [r, g, b, _] = img.get_pixel(x, y).0;
    ((r as u16 + 2 * g as u16 + b as u16) / 4) as u8
}

pub(super) fn validate_rect(r: Rect, img: &RgbaImage) -> Result<()> {
    let (_, _, w, h) = r.bounds(img)?;
    ensure!(
        w >= 6 && h >= 6 && r.width * r.height <= 0.8,
        "invalid_visual_bounds"
    );
    Ok(())
}

// 一张卡片只替换标题或缩略图时，全框均值会淹没差异。分块验证，避免把旧标题当成新结果。
pub(super) fn changed(a: &RgbaImage, b: &RgbaImage) -> Result<bool> {
    if difference(a, b)? > 0.04 {
        return Ok(true);
    }
    let (w, h) = a.dimensions();
    let mut counts = [0u32; 16];
    for (x, y, pixel) in a.enumerate_pixels() {
        if (0..3).any(|k| pixel[k].abs_diff(b.get_pixel(x, y)[k]) >= 24) {
            counts[((y * 4 / h) * 4 + x * 4 / w) as usize] += 1;
        }
    }
    Ok(counts.into_iter().any(|n| n >= 9 && n * 100 > w * h))
}

impl Template {
    pub fn at(rect: Rect, img: &RgbaImage) -> Result<Self> {
        validate_rect(rect, img)?;
        let (x, y, _, _) = rect.bounds(img)?;
        Self::new(rect.crop(img)?, x, y, rect)
    }

    fn new(image: RgbaImage, x: u32, y: u32, rect: Rect) -> Result<Self> {
        let (w, h) = image.dimensions();
        ensure!(w >= 6 && h >= 6, "invalid_visual_bounds");
        let mut samples = vec![];
        for i in 0..10 {
            for j in 0..10 {
                let u = (2 * i + 1) * w / 20;
                let v = (2 * j + 1) * h / 20;
                samples.push((u, v, gray(&image, u, v)));
            }
        }
        let avg = samples.iter().map(|s| s.2 as u32).sum::<u32>() / 100;
        samples.sort_by_key(|s| std::cmp::Reverse(s.2.abs_diff(avg as u8)));
        ensure!(
            samples[3].2.abs_diff(avg as u8) >= 24,
            "visual_low_contrast"
        );
        Ok(Self {
            rect,
            image,
            origin: (x, y),
            samples,
        })
    }

    pub fn rect(&self) -> Rect {
        self.rect
    }
    pub fn matches(&self, img: &RgbaImage) -> Result<bool> {
        let (w, h) = self.image.dimensions();
        let (x, y) = self.origin;
        ensure!(
            x + w <= img.width() && y + h <= img.height(),
            "geometry_changed"
        );
        Ok(!changed(
            &self.image,
            &image::imageops::crop_imm(img, x, y, w, h).to_image(),
        )?)
    }

    fn score(&self, img: &RgbaImage, x: u32, y: u32) -> u32 {
        let mut error = 0;
        for &(u, v, g) in &self.samples {
            error += u32::from(g.abs_diff(gray(img, x + u, y + v)));
            if error > 1200 {
                break;
            }
        }
        error
    }

    // 先用稀疏亮度找候选，再比对整块 RGB。相隔较远的相似目标不能按距离猜。
    pub fn locate(&self, img: &RgbaImage) -> Result<Option<Rect>> {
        let (w, h) = self.image.dimensions();
        let (sw, sh) = img.dimensions();
        ensure!(w <= sw && h <= sh, "geometry_changed");
        let mut best = None;
        let mut score = 1201;
        let mut inspect = |x: u32, y: u32| -> Result<()> {
            let cost = self.score(img, x, y);
            if cost > 1200 {
                return Ok(());
            }
            if let Some((px, py)) = best
                && x.abs_diff(px) < w / 2
                && y.abs_diff(py) < h / 2
                && cost >= score
            {
                return Ok(());
            }
            let crop = image::imageops::crop_imm(img, x, y, w, h).to_image();
            if changed(&self.image, &crop)? {
                return Ok(());
            }
            if let Some((px, py)) = best
                && (x.abs_diff(px) >= w / 2 || y.abs_diff(py) >= h / 2)
            {
                bail!("visual_ambiguous")
            }
            best = Some((x, y));
            score = cost;
            Ok(())
        };
        inspect(self.origin.0, self.origin.1)?;
        for y in 0..=sh - h {
            for x in 0..=sw - w {
                inspect(x, y)?;
            }
        }
        Ok(best.map(|(x, y)| Rect {
            x: (x as f64 + 0.01) / sw as f64,
            y: (y as f64 + 0.01) / sh as f64,
            width: (w as f64 - 0.02) / sw as f64,
            height: (h as f64 - 0.02) / sh as f64,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn relocated_target_must_be_unique() -> Result<()> {
        let mut canvas = RgbaImage::new(80, 80);
        let rect = Rect {
            x: 0.,
            y: 0.,
            width: 0.25,
            height: 0.25,
        };
        assert_eq!(
            Template::at(rect, &canvas).err().unwrap().to_string(),
            "visual_low_contrast"
        );
        let tile = RgbaImage::from_fn(20, 20, |x, y| {
            Rgba([if (x + y) % 3 == 0 { 255 } else { 0 }; 4])
        });
        image::imageops::replace(&mut canvas, &tile, 0, 0);
        let template = Patch::capture(rect, &canvas)?.load(&canvas)?;
        canvas.fill(0);
        assert!(template.locate(&canvas)?.is_none());
        image::imageops::replace(&mut canvas, &tile, 45, 35);
        assert_eq!(
            template.locate(&canvas)?.unwrap().bounds(&canvas)?,
            (45, 35, 20, 20)
        );
        image::imageops::replace(&mut canvas, &tile, 0, 0);
        assert_eq!(
            template.locate(&canvas).unwrap_err().to_string(),
            "visual_ambiguous"
        );
        Ok(())
    }
}
