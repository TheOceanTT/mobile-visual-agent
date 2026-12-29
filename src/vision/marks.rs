use crate::visual::Rect;
use image::{Rgba, RgbaImage};

// 编号仅存在于发给模型的副本中。原帧仍用于匹配、门禁与回放。
pub(super) fn annotate(source: &RgbaImage) -> (RgbaImage, Vec<Rect>) {
    let (w, h) = source.dimensions();
    let mut seen = vec![false; (w * h) as usize];
    let mut stack = vec![];
    let mut boxes = vec![];
    for y in 0..h {
        for x in 0..w {
            let index = (y * w + x) as usize;
            if seen[index] {
                continue;
            }
            let seed = source.get_pixel(x, y);
            let (mut left, mut top, mut right, mut bottom) = (x, y, x, y);
            seen[index] = true;
            stack.push((x, y));
            let mut count = 0;
            while let Some((a, b)) = stack.pop() {
                left = left.min(a);
                top = top.min(b);
                right = right.max(a);
                bottom = bottom.max(b);
                count += 1;
                for (nx, ny) in [
                    (a.wrapping_sub(1), b),
                    (a + 1, b),
                    (a, b.wrapping_sub(1)),
                    (a, b + 1),
                ] {
                    if nx >= w || ny >= h {
                        continue;
                    }
                    let i = (ny * w + nx) as usize;
                    if !seen[i]
                        && (0..3).all(|c| source.get_pixel(nx, ny)[c].abs_diff(seed[c]) < 34)
                    {
                        seen[i] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            let width = right - left + 1;
            let height = bottom - top + 1;
            let area = width * height;
            if width >= w / 12
                && height >= h / 24
                && width >= 14
                && height >= 12
                && area <= w * h / 3
                && area >= w * h / 200
                && count * 100 >= area * 45
                && count * 100 < area * 99
            {
                boxes.push((left, top, width, height));
            }
        }
    }
    boxes.sort_by_key(|&(_, _, w, h)| std::cmp::Reverse(w * h));
    boxes.truncate(16);
    boxes.sort_by_key(|&(x, y, _, _)| (y, x));
    let mut img = source.clone();
    let mut marks = vec![];
    for (x, y, bw, bh) in boxes {
        let rect = Rect {
            x: (x as f64 + 0.01) / w as f64,
            y: (y as f64 + 0.01) / h as f64,
            width: (bw as f64 - 0.02) / w as f64,
            height: (bh as f64 - 0.02) / h as f64,
        };
        marks.push(rect);
        let color = Rgba([170, 0, 174, 255]);
        for a in x..x + bw {
            img.put_pixel(a, y, color);
            img.put_pixel(a, y + bh - 1, color);
        }
        for b in y..y + bh {
            img.put_pixel(x, b, color);
            img.put_pixel(x + bw - 1, b, color);
        }
    }
    if marks.is_empty() {
        return (img, marks);
    }
    // 小屏上的角标很容易与旁边的控件混淆。将编号与裁片单独排在原图右边。
    let row = 80u32;
    let mut sheet = RgbaImage::from_pixel(
        w + 256,
        h.max(marks.len() as u32 * row),
        Rgba([241, 241, 248, 255]),
    );
    image::imageops::replace(&mut sheet, &img, 0, 0);
    for (i, rect) in marks.iter().enumerate() {
        let crop = rect.crop(source).expect("bounds from pixels");
        let thumb = image::imageops::thumbnail(&crop, 166, 68);
        let oy = i as u32 * row;
        image::imageops::replace(&mut sheet, &thumb, (w + 84).into(), (oy + 6).into());
        let color = Rgba([115, 0, 138, 255]);
        let scale = 7;
        let digits = (i + 1).to_string();
        let label_w = (4 * digits.len() as u32 + 1) * scale;
        let ox = w + 6;
        let oy = oy + 14;
        let faces = [
            0o75557u16, 0o26227, 0o71747, 0o71717, 0o55711, 0o74717, 0o74757, 0o71111, 0o75757,
            0o75717,
        ];
        for a in 0..label_w {
            for b in 0..scale * 7 {
                let (u, v) = (a / scale, b / scale);
                let on = u % 4 != 0
                    && (1..=5).contains(&v)
                    && faces[(digits.as_bytes()[(u / 4) as usize] - b'0') as usize]
                        & (1 << ((5 - v) * 3 + 3 - u % 4))
                        != 0;
                sheet.put_pixel(ox + a, oy + b, if on { Rgba([255; 4]) } else { color });
            }
        }
    }
    (sheet, marks)
}

#[cfg(target_os = "macos")]
pub(super) fn captions(img: &RgbaImage, marks: &[Rect]) -> anyhow::Result<Vec<String>> {
    use anyhow::Context;
    use objc2::{AnyThread, rc::autoreleasepool};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest};
    let lines = autoreleasepool(|_| -> anyhow::Result<Vec<_>> {
        let data = NSData::with_bytes(&crate::visual::png(img)?);
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            &data,
            &NSDictionary::new(),
        );
        // Vision 的构造与归一化 CGRect 访问器没有指针参数，识别对象只在本次调用内使用。
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&[
            NSString::from_str("en-US"),
            NSString::from_str("zh-Hans"),
        ]));
        request.setUsesLanguageCorrection(false);
        handler
            .performRequests_error(&NSArray::<VNRequest>::from_slice(&[&request]))
            .map_err(|_| anyhow::anyhow!("vision_ocr_failed"))?;
        let mut lines = Vec::new();
        for obs in request.results().context("invalid_ocr_result")?.iter() {
            let Some(first) = obs.topCandidates(1).firstObject() else {
                continue;
            };
            let r = unsafe { obs.boundingBox() };
            lines.push((
                first.string().to_string(),
                r.origin.x,
                1. - r.origin.y - r.size.height,
                r.size.width,
                r.size.height,
            ));
        }
        Ok(lines)
    })?;
    Ok(marks
        .iter()
        .map(|r| {
            lines
                .iter()
                .filter(|(_, x, y, w, h)| {
                    let a = x + w / 2.;
                    let b = y + h / 2.;
                    (r.x..r.x + r.width).contains(&a) && (r.y..r.y + r.height).contains(&b)
                })
                .map(|(s, ..)| s.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect())
}
