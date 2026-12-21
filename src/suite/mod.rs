mod input;
mod report;
use crate::{
    Options,
    driver::{Driver, text},
    planner::Planner,
    task::{Task, baseline},
};
use anyhow::{Context, Result, bail, ensure};
pub use report::finish;
use serde_json::{Value, json};
use std::{
    env,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::time::timeout;

#[derive(clap::Args)]
pub struct Args {
    /// .xlsx (first worksheet), UTF-8 .csv or .md
    file: PathBuf,
    /// Validate the complete suite without connecting to a device
    #[arg(long)]
    check: bool,
    #[arg(long)]
    device: Option<String>,
    #[arg(long)]
    app: Option<String>,
    #[arg(long)]
    panel: Option<PathBuf>,
    #[arg(long,conflicts_with_all=["panel","stream_url"])]
    live: bool,
    #[arg(long)]
    stream_url: Option<String>,
    #[arg(long,default_value="local",value_parser=["local","model"])]
    planner: String,
    #[arg(long)]
    allow_ui: bool,
    #[arg(long)]
    allow_screen: bool,
    /// Save the target crop of a failed visual sample
    #[arg(long)]
    evidence: bool,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Visual {
    Reversion,
    White,
    NoAlert,
}

#[derive(Clone, Copy, Default)]
pub struct Checks<'a> {
    pub visual: Option<Visual>,
    pub selected: bool,
    pub evidence: Option<&'a Path>,
}
struct Case {
    id: String,
    task: String,
    expected: String,
    selected: bool,
    visual: Option<Visual>,
    reset: String,
}
pub struct Suite(Vec<Case>);

pub async fn start(args: Args) -> Result<u8> {
    let cases = input::read(&args.file, args.planner == "local")?;
    if args.check {
        println!("{}", json!({"valid":true,"cases":cases.len()}));
        return Ok(0);
    }
    let app = args
        .app
        .or_else(|| env::var("APP").ok())
        .filter(|s| !s.is_empty())
        .context("app_required")?;
    let opts = Options {
        device: args.device,
        app: Some(app),
        panel: args.panel,
        live: args.live,
        stream_url: args.stream_url,
        mode: "hybrid".into(),
        planner: Some(args.planner),
        allow_ui: args.allow_ui,
        allow_screen: args.allow_screen,
        evidence: args.evidence,
        suite: Some(Suite(cases)),
        ..Default::default()
    };
    crate::runner::run(opts, false).await
}

impl Suite {
    pub fn timeout_secs(&self) -> u64 {
        30 + 180 * self.0.len() as u64
    }
    pub fn initialize(&self, report: &mut Value) {
        report["cases"] = Value::Array(
            self.0
                .iter()
                .map(|c| json!({"id":c.id,"status":"pending","visual":c.visual,"steps":[]}))
                .collect(),
        );
    }

    pub async fn execute(
        &self,
        opts: &Options,
        d: &mut Driver,
        dir: &Path,
        report: &mut Value,
    ) -> Result<()> {
        let app = opts.app.as_deref().context("app_required")?;
        report["planner"] = json!(opts.planner);
        let home = baseline(d, app).await?;
        let mut verdict = "pass";
        for (index, case) in self.0.iter().enumerate() {
            d.checkpoint().await?;
            let started = Instant::now();
            let folder = dir.join(format!("case-{}", index + 1));
            if opts.evidence {
                crate::runner::prepare(&folder)?;
            }
            report["cases"][index]["status"] = json!("running");
            d.progress(report)?;
            let row = &mut report["cases"][index];
            let job = Task {
                app,
                task: &case.task,
                expect: Some(&case.expected),
                planner: if opts.planner.as_deref() == Some("model") {
                    Planner::Model
                } else {
                    Planner::Local
                },
                screen: opts.allow_screen,
                open: false,
                evidence: None,
                checks: Some(Checks {
                    visual: case.visual,
                    selected: case.selected,
                    evidence: opts.evidence.then_some(folder.as_path()),
                }),
            };
            let result = timeout(Duration::from_secs(120), job.run(d, row))
                .await
                .context("case_timeout")?;
            if let Err(err) = result {
                crate::report::error(row, &err);
                // 通道失步或回执不明时不能再发动作。普通断言失败可在恢复后继续。
                if !matches!(
                    crate::report::reason(&err).as_str(),
                    "target_not_found"
                        | "ambiguous_selector"
                        | "no_readable_value"
                        | "change_unconfirmed"
                        | "stale_target"
                        | "alert_present"
                ) || row["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["receipt"] == "unknown")
                {
                    return Err(err);
                }
                row["status"] = json!("fail");
            }
            evaluate(row, case.visual);
            match text(row, "status") {
                "fail" => verdict = "fail",
                "review" if verdict == "pass" => verdict = "review",
                _ => {}
            }
            row["durationMs"] = json!(started.elapsed().as_millis());
            row["recovery"] = json!({"status":"running","steps":[]});
            let recovery = &mut row["recovery"];
            let reset = timeout(
                Duration::from_secs(60),
                restore(d, app, &home, &case.reset, recovery),
            )
            .await
            .context("recovery_timeout")
            .and_then(|x| x);
            if let Err(err) = reset {
                crate::report::error(recovery, &err);
                bail!("recovery_failed")
            }
            recovery["status"] = json!("pass");
            d.progress(report)?;
        }
        report["status"] = json!(verdict);
        Ok(())
    }
}

fn evaluate(row: &mut Value, visual: Option<Visual>) {
    let requested = json!(visual);
    let mut seen = false;
    let mut result = None;
    for step in row["steps"].as_array().unwrap() {
        let process = &step["process"];
        if !process.is_object() {
            continue;
        }
        seen |= process["source"] == requested
            || requested
                .as_str()
                .is_some_and(|name| process["checks"][name].is_object());
        if process["status"] == "fail" || process["status"] == "review" && result.is_none() {
            result = Some((process["status"].clone(), process["reason"].clone()));
        }
    }
    if row["status"] == "pass" {
        if let Some((status, reason)) = result {
            row["status"] = status;
            row["reason"] = reason;
        } else if !seen && matches!(visual, Some(Visual::White | Visual::Reversion)) {
            row["status"] = json!("review");
            row["reason"] = json!("no_visual_samples");
        }
    }
}

async fn restore(
    d: &mut Driver,
    app: &str,
    home: &[Value],
    reset: &str,
    report: &mut Value,
) -> Result<()> {
    // 只复用已有的安全导航指令。回到同一个应用不代表已经回到起始页。
    for attempt in 0..=8 {
        if baseline(d, app).await? == home {
            return Ok(());
        }
        ensure!(
            attempt < 8 && (attempt == 0 || reset.is_empty()),
            "baseline_not_restored"
        );
        let back = Task {
            app,
            task: if reset.is_empty() { "返回" } else { reset },
            expect: None,
            planner: Planner::Local,
            screen: false,
            open: false,
            checks: Some(Checks::default()),
            evidence: None,
        };
        back.run(d, report).await?;
    }
    bail!("baseline_not_restored")
}
