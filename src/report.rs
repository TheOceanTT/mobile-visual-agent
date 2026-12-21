use crate::{ask, driver::text};
use anyhow::Result;
use base64::{engine::general_purpose::STANDARD, write::EncoderWriter};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::Path,
};

pub fn write(dir: &Path, report: &Value) -> Result<()> {
    let mut data = json!({});
    for key in [
        "status",
        "mode",
        "started",
        "reason",
        "durationMs",
        "samples",
        "summary",
        "windows",
        "replays",
    ] {
        data[key] = report[key].clone();
    }
    data["steps"] = Value::Array(
        report["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|step| json!({"action":step["action"],"status":step["status"]}))
            .collect(),
    );
    data["source"] = report["stream"]["source"].clone();
    data["answer"] = json!(ask::answer(report, &Value::Null));
    let mut frames = BTreeSet::new();
    for list in ["windows", "replays"] {
        for w in report[list].as_array().into_iter().flatten() {
            if w["evidence"].is_array() {
                frames.extend(
                    w["frames"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64),
                );
            }
        }
    }
    let tmp = dir.join("report.html.tmp");
    let mut out = BufWriter::new(File::create(&tmp)?);
    let (head, tail) = include_str!("report.html")
        .split_once("<!--DATA-->")
        .unwrap();
    out.write_all(head.as_bytes())?;
    let payload = serde_json::to_string(&data)?.replace('<', "\\u003c");
    write!(
        out,
        r#"<script id="data" type="application/json">{payload}</script>"#
    )?;
    // 只内嵌本轮明确授权且已成功写入的证据。流式编码不在内存中复制整段录像。
    for seq in frames {
        let path = dir.join(format!("frame-{seq}.png"));
        if path.try_exists()? {
            write!(
                out,
                r#"<script type="application/octet-stream" id="frame-{seq}">data:image/png;base64,"#
            )?;
            embed(&mut out, &path)?;
        }
    }
    if text(report, "video") == "observation.mp4" {
        write!(
            out,
            r#"<script type="application/octet-stream" id="movie">data:video/mp4;base64,"#
        )?;
        embed(&mut out, &dir.join("observation.mp4"))?;
    }
    out.write_all(tail.as_bytes())?;
    out.flush()?;
    drop(out);
    fs::rename(tmp, dir.join("report.html"))?;
    Ok(())
}

fn embed(out: &mut impl Write, path: &Path) -> Result<()> {
    let mut encoder = EncoderWriter::new(&mut *out, &STANDARD);
    io::copy(&mut File::open(path)?, &mut encoder)?;
    encoder.finish()?;
    drop(encoder);
    out.write_all(b"</script>")?;
    Ok(())
}
