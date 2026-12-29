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

pub(crate) fn stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
pub(crate) fn save(dir: &Path, v: &Value) -> Result<()> {
    let tmp = dir.join("report.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    fs::rename(tmp, dir.join("report.json"))?;
    Ok(())
}
pub(crate) fn begin_step(report: &mut Value) -> &mut Value {
    let steps = report["steps"].as_array_mut().unwrap();
    steps.push(json!({"index":steps.len()+1,"status":"running","monitored":0}));
    steps.last_mut().unwrap()
}
pub(crate) fn reason(e: &anyhow::Error) -> String {
    let s = e.to_string();
    if s.len() <= 80
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s
    } else {
        "runtime_error".into()
    }
}
pub(crate) fn error(report: &mut Value, e: &anyhow::Error) {
    let r = reason(e);
    let status = if r == "stop_requested" {
        "stopped"
    } else {
        "error"
    };
    if let Some(s) = report["steps"]
        .as_array_mut()
        .and_then(|steps| steps.last_mut())
        && s["status"] == "running"
    {
        s["status"] = json!(status)
    }
    report["status"] = json!(status);
    report["reason"] = json!(r);
}

pub fn write(dir: &Path, report: &Value) -> Result<()> {
    let mut data = json!({});
    for key in [
        "status",
        "mode",
        "started",
        "finished",
        "interventions",
        "sessionWindows",
        "reason",
        "durationMs",
        "samples",
        "summary",
        "uiTree",
        "vision",
        "driver",
        "elapsedMs",
        "visualCaseSaved",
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
            .map(|step| {
                let process = &step["process"];
                let live = &step["live"];
                let frame_ms = |seq: &Value| {
                    let index = seq.as_u64()?.checked_sub(1)?;
                    live[index as usize]["ms"].as_u64()
                };
                // 页面只需时间与判定，避免把原始控件或整帧数据带入报告。
                let timeline: Vec<_> = process["samples"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|sample| {
                        let ms = frame_ms(&sample["seq"])?;
                        Some(json!({"ms": ms, "state": sample["state"]}))
                    })
                    .collect();
                json!({
                    "beforeSeq":step["beforeSeq"],"receipt":step["receipt"],
                    "proofSeq":step["proofSeq"],"gate":step["gate"], "planned":step["planned"], "prefetched":step["prefetched"],
                    "plannerSession":step["plannerSession"],
                    "timing":step["timing"], "conditional":step["conditional"], "proactive":step["proactive"],
                    "action":step["action"], "status":step["status"], "temporary":step["temporary"],
                    "reason":step["reason"].as_str().or(process["reason"].as_str()),
                    "frames":live.as_array().map(Vec::len),
                    "anomalyMs":frame_ms(&process["firstDifference"]), "timeline":timeline
                })
            })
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
    let template = format!(
        include_str!("report.html"),
        styles = concat!(
            include_str!("../ui/base.css"),
            include_str!("../ui/report.css"),
            include_str!("report.css")
        ),
        mark = include_str!("../ui/mark.svg"),
        script = include_str!("report.js"),
    );
    let (head, tail) = template.split_once("<!--DATA-->").unwrap();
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
    for i in 1..=data["steps"].as_array().unwrap().len() {
        for (tag, name) in [
            ("before", format!("{i}-before.png")),
            ("failure", format!("failure-{i}.png")),
            ("after", format!("{i}-after.png")),
        ] {
            let path = dir.join(name);
            if path.try_exists()? {
                write!(
                    out,
                    r#"<script type="application/octet-stream" id="step-{i}-{tag}">data:image/png;base64,"#
                )?;
                embed(&mut out, &path)?;
            }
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
