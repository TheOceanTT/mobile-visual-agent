use crate::driver::text;
use anyhow::Result;
use serde_json::{Value, json};
use std::{fmt::Write, fs, path::Path};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
pub fn finish(dir: &Path, report: &mut Value) -> Result<()> {
    let mut counts = json!({"total":report["cases"].as_array().unwrap().len(),"pass":0,"fail":0,"review":0,"error":0,"stopped":0,"skipped":0});
    let mut body = String::new();
    let status = text(report, "status").to_owned();
    let reason = text(report, "reason").to_owned();
    for (i, row) in report["cases"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        if row["status"] == "pending" {
            row["status"] = json!("skipped");
        } else if row["status"] == "running" || row["recovery"]["status"] == "running" {
            let current = if row["status"] == "running" {
                &mut *row
            } else {
                &mut row["recovery"]
            };
            current["status"] = json!(status);
            current["reason"] = json!(reason);
        }
        if matches!(text(&row["recovery"], "status"), "error" | "stopped") {
            row["testStatus"] = row["status"].take();
            row["status"] = row["recovery"]["status"].clone();
        }
        let outcome = text(row, "status");
        counts[outcome] = json!(counts[outcome].as_u64().unwrap() + 1);
        let mut evidence = String::new();
        let mut details = String::new();
        for step in row["steps"].as_array().unwrap() {
            let sample = step["process"]["firstDifference"].as_u64();
            if let Some(seq) = sample {
                let frame = &step["live"][seq as usize - 1];
                let caption = format!("Frame {seq} · {} ms", frame["ms"]);
                if let Some(name) = step["evidence"].as_str() {
                    write!(
                        evidence,
                        "<a href='case-{}/{name}'>{caption}</a><br>",
                        i + 1
                    )?;
                } else {
                    write!(evidence, "{caption}<br>")?;
                }
            }
            write!(
                details,
                "<li>{} · {}",
                escape(text(step, "action")),
                escape(text(step, "status"))
            )?;
            if let Some(samples) = step["live"].as_array() {
                write!(
                    details,
                    "<br>{} samples · {}",
                    samples.len(),
                    escape(text(&step["process"], "status"))
                )?;
            }
            if let Some(checks) = step["process"]["checks"].as_object() {
                for (name, check) in checks {
                    write!(
                        details,
                        "<br>{} · {} {}",
                        escape(name),
                        escape(text(check, "status")),
                        escape(text(check, "reason"))
                    )?;
                }
            }
            details.push_str("</li>");
        }
        if !details.is_empty() {
            write!(
                evidence,
                "<details><summary>Steps</summary><ol>{details}</ol></details>"
            )?;
        }
        let recovery = &row["recovery"];
        write!(
            body,
            "<tr><td data-label='Case'>{}</td><td data-label='Result'><span class='tag {outcome}'>{outcome}</span></td>\
             <td data-label='Check / reason'>{}</td><td data-label='Recovery'>{}</td>\
             <td data-label='Duration'>{}</td><td data-label='Evidence'>{evidence}</td></tr>",
            escape(text(row, "id")),
            escape(format!("{} {}", text(row, "visual"), text(row, "reason")).trim()),
            escape(format!("{} {}", text(recovery, "status"), text(recovery, "reason")).trim()),
            row["durationMs"]
                .as_u64()
                .map_or("—".into(), |t| format!("{t} ms"))
        )?;
    }
    let cards = [
        "total", "pass", "fail", "review", "error", "stopped", "skipped",
    ]
    .map(|k| {
        let tone = if counts[k] == 0 { "" } else { k };
        format!(
            "<div class='{tone}'><small>{k}</small><strong>{}</strong></div>",
            counts[k]
        )
    })
    .join("");
    let html = format!(
        include_str!("report.html"),
        styles = concat!(
            include_str!("../ui/base.css"),
            include_str!("../ui/report.css"),
            include_str!("report.css")
        ),
        mark = include_str!("../ui/mark.svg"),
        status = status,
        started = text(report, "started"),
        reason = escape(&reason),
        cards = cards,
        body = body
    );
    report["summary"] = counts;
    fs::write(dir.join("report.html"), html)?;
    Ok(())
}
