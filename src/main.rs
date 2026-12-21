mod ask;
mod device;
mod driver;
mod live;
mod matrix;
mod observe;
mod planner;
mod report;
mod scenario;
mod suite;
mod task;
mod visual;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use driver::{Driver, text};
use planner::Planner;
use scenario::{Scenario, ScenarioRun};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{ExitCode, Stdio},
    time::Duration,
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

#[derive(Parser)]
#[command(about = "Mobile UI automation and visual checks")]
struct Cli {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Describe a phone task or a continuous visual check in one sentence
    Ask(ask::Args),
    /// Run an Excel, CSV or Markdown test suite on one device
    Test(suite::Args),
    /// Watch a live stream with a multimodal model, without controlling the device
    Observe(observe::Args),
    Validate {
        #[arg(long)]
        case: PathBuf,
    },
    Run(Options),
    Submit(Options),
    Status {
        id: Uuid,
    },
    Stop {
        id: Uuid,
    },
    Matrix {
        file: PathBuf,
    },
    #[command(hide = true)]
    Library,
    #[command(hide = true)]
    CheckInput,
}
#[derive(Args, Default)]
struct Options {
    #[arg(skip)]
    natural: bool,
    #[arg(skip)]
    json_output: bool,
    #[arg(skip)]
    allow_navigation: bool,
    #[arg(skip)]
    suite: Option<suite::Suite>,
    #[arg(skip)]
    observation: Option<observe::Settings>,
    #[arg(skip)]
    platform: Option<device::Platform>,
    #[arg(long)]
    device: Option<String>,
    #[arg(long)]
    panel: Option<PathBuf>,
    #[arg(long, conflicts_with_all = ["panel", "stream_url"], help = "Discover the selected device's live stream through local Argent")]
    live: bool,
    #[arg(
        long,
        help = "Local video source: HTTP multipart MJPEG or TCP Annex B H.264"
    )]
    stream_url: Option<String>,
    #[arg(long)]
    case: Option<PathBuf>,
    #[arg(long)]
    app: Option<String>,
    #[arg(long)]
    labels: bool,
    #[arg(long,default_value="hybrid",value_parser=["hybrid","agent","probe","inspect","replay"])]
    mode: String,
    #[arg(long)]
    task: Option<String>,
    #[arg(long,value_parser=["local","host","model"])]
    planner: Option<String>,
    #[arg(long)]
    expect: Option<String>,
    #[arg(long)]
    open: bool,
    #[arg(long)]
    allow_ui: bool,
    #[arg(long)]
    allow_screen: bool,
    #[arg(long)]
    video: bool,
    #[arg(long)]
    evidence: bool,
    #[arg(long)]
    file: Option<String>,
    #[arg(long)]
    allow_crops: bool,
}
fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(path).context("file_read_failed")?).context("invalid_json")
}
fn stamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn save(dir: &Path, v: &Value) -> Result<()> {
    let tmp = dir.join("report.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    fs::rename(tmp, dir.join("report.json"))?;
    Ok(())
}
fn begin_step(report: &mut Value) -> &mut Value {
    let steps = report["steps"].as_array_mut().unwrap();
    steps.push(json!({"index":steps.len()+1,"status":"running","monitored":0}));
    steps.last_mut().unwrap()
}
// Argent 0.38 首次构建 Runner 最多 15 分钟，启动最多 2 分钟。
// 采集工具另需编译、签名及等待 macOS 相机授权。
const IPHONE_RUNNER_START_SECS: u64 = 17 * 60;
const IPHONE_STREAM_START_SECS: u64 = 6 * 60;

fn is_physical_ios(capabilities: &Value) -> bool {
    capabilities["platform"] == "ios" && capabilities["kind"] == "device"
}
fn reason(e: &anyhow::Error) -> String {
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
fn error(report: &mut Value, e: &anyhow::Error) {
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
async fn run_case(s: &Scenario, mut engine: ScenarioRun<'_>, report: &mut Value) -> Result<()> {
    report["scenario"] = json!(s.name);
    let mut verdict = "pass";
    for spec in &s.steps {
        let mut publish = engine
            .driver
            .live_progress(report, spec.watch == Some(true));
        let step = begin_step(report);
        let status = engine.run_step(spec, step, &mut publish).await?;
        step["status"] = json!(status);
        engine.driver.progress(report)?;
        if status == "fail" {
            verdict = "fail";
            break;
        }
        if status == "review" {
            verdict = "review";
        }
    }
    report["status"] = json!(verdict);
    Ok(())
}

async fn library() -> Result<u8> {
    let mut d = Driver::library();
    let v = d.receive().await?;
    d.batch = v["batch"] == true;
    d.monitor = v["monitor"] == true;
    let mut report = json!({"status":"running","steps":[]});
    let result = timeout(Duration::from_secs(120), async {
        let planner = if v["callback"] == true {
            Planner::Callback
        } else {
            Planner::Local
        };
        if v["case"] != Value::Null {
            let s = Scenario::parse(v["case"].clone())?;
            run_case(
                &s,
                ScenarioRun {
                    app: &s.app,
                    driver: &mut d,
                    planner,
                    video: v["video"] == true,
                    evidence: v["evidenceDir"].as_str().map(Path::new),
                },
                &mut report,
            )
            .await?;
            Ok(vec![])
        } else {
            let input = &v["input"];
            task::Task {
                checks: None,
                app: text(input, "app"),
                task: text(input, "task"),
                expect: input["expect"].as_str(),
                planner,
                screen: v["sendScreen"] == true,
                open: v["open"] == true,
            }
            .run(&mut d, &mut report)
            .await
        }
    })
    .await
    .context("run_timeout")
    .and_then(|r| r);
    if let Err(e) = &result {
        error(&mut report, e)
    }
    d.send(json!({"op":"finish","report":report,"readings":result.as_ref().ok(),"error":result.as_ref().err().map(reason)})).await?;
    Ok(0)
}

impl Options {
    fn validate(&mut self, background: bool) -> Result<Option<Scenario>> {
        if self.observation.is_some() {
            return Ok(None);
        }
        if self.task.is_some() || self.suite.is_some() {
            ensure!(
                !background
                    && (self.app.is_some() || self.natural)
                    && self.mode == "hybrid"
                    && self.case.is_none()
                    && !self.labels
                    && self.file.is_none()
                    && !self.video
                    && (!self.evidence || self.suite.is_some())
                    && !self.allow_crops,
                "task_requires_run_and_app"
            );
            let p = self.planner.get_or_insert("local".to_owned());
            ensure!(p == "local" || self.allow_ui, "ui_permission_required");
            ensure!(!self.allow_screen || p == "model", "screen_requires_model");
            self.mode = if self.suite.is_some() {
                "suite"
            } else {
                "task"
            }
            .into();
        } else {
            ensure!(
                self.planner.is_none()
                    && !self.open
                    && self.expect.is_none()
                    && !self.allow_ui
                    && !self.allow_screen,
                "task_required"
            )
        }
        ensure!(
            self.panel.as_ref().is_none_or(|p| p.is_absolute()),
            "bound_panel_path_required"
        );
        match self.mode.as_str() {
            "inspect" => ensure!(!background && self.app.is_some(), "inspect_requires_app"),
            "task" | "suite" => {}
            _ => ensure!(self.app.is_none() && !self.labels, "app_is_defined_in_case"),
        }
        if self.live || self.stream_url.is_some() {
            ensure!(
                matches!(self.mode.as_str(), "task" | "agent" | "hybrid" | "suite"),
                "stream_requires_task_or_case"
            );
        }
        if let Some(url) = &self.stream_url {
            live::format(url)?;
        }
        if self.mode == "replay" {
            ensure!(
                self.file.is_some() && self.panel.is_none(),
                "argent_recording_required"
            )
        }
        if self.mode == "agent" {
            ensure!(self.allow_crops, "crop_permission_required")
        }
        if matches!(self.mode.as_str(), "hybrid" | "agent") {
            return Ok(Some(Scenario::parse(read_json(
                self.case.as_deref().context("case_required")?,
            )?)?));
        }
        ensure!(self.case.is_none(), "case_not_used_by_mode");
        Ok(None)
    }
    async fn execute(
        &self,
        d: &mut Driver,
        case: Option<&Scenario>,
        dir: &Path,
        report: &mut Value,
    ) -> Result<Option<Vec<Value>>> {
        let phone = is_physical_ios(&report["capabilities"]);
        if phone && !matches!(self.mode.as_str(), "probe" | "replay") {
            if let Some(code) = report["capabilities"]["automationError"].as_str() {
                bail!("{}", code);
            }
            let app = self
                .app
                .as_deref()
                .or_else(|| case.map(|s| s.app.as_str()))
                .context("ios_app_required")?;
            ensure!(!(self.video && self.live), "ios_capture_conflict");
            // task 在校验指令后自行打开应用，其余模式在首次读控件前绑定 Runner。
            if self.task.is_none() {
                d.call("open", json!(app)).await?;
            }
        }
        match self.mode.as_str() {
            "probe" => report["status"] = json!("pass"),
            "inspect" => {
                let nodes = d.nodes(self.app.as_deref().unwrap()).await?;
                let mut selectors = vec![];
                for n in nodes {
                    if n.label("identifier").is_empty()
                        && (!self.labels || n.label("label").is_empty())
                    {
                        continue;
                    }
                    let mut item = json!({"id":n.get("identifier"),"kind":n.get("kind"),"selected":n.get("selected")});
                    if self.labels {
                        item["label"] = n.get("label").clone();
                    }
                    selectors.push(item);
                }
                println!("{}", json!({"selectors":selectors}));
                report["status"] = json!("pass");
            }
            "replay" => {
                let replay = d.call("replay", json!(self.file)).await?;
                report["status"] = json!(if replay["ok"] == true { "pass" } else { "fail" });
                report["replay"] = replay;
            }
            _ => {
                ensure!(
                    report["capabilities"]["automation"] == true,
                    "unsupported_device"
                );
                let source = if self.live {
                    let url = d.call("streamUrl", Value::Null).await?;
                    Some(url.as_str().context("invalid_stream_url")?.to_owned())
                } else {
                    self.stream_url.clone()
                };
                if let Some(url) = source {
                    d.live = Some(live::Live::start(&url, self.live && phone).await?);
                }
                if let Some(suite) = &self.suite {
                    suite.execute(self, d, dir, report).await?;
                } else if let Some(s) = case {
                    let planner = if self.mode == "agent" {
                        Planner::Model
                    } else {
                        Planner::Local
                    };
                    run_case(
                        s,
                        ScenarioRun {
                            driver: d,
                            app: &s.app,
                            planner,
                            video: self.video,
                            evidence: self.evidence.then_some(dir),
                        },
                        report,
                    )
                    .await?;
                } else {
                    let planner = match self.planner.as_deref() {
                        Some("model") => Planner::Model,
                        Some("host") => Planner::Host,
                        _ => Planner::Local,
                    };
                    report["planner"] = json!(self.planner);
                    let app = if self.natural && !phone {
                        ask::foreground(d, self.app.as_deref()).await?
                    } else {
                        self.app.clone().context("task_requires_run_and_app")?
                    };
                    let t = task::Task {
                        checks: None,
                        app: &app,
                        task: self.task.as_deref().unwrap(),
                        expect: self.expect.as_deref(),
                        planner,
                        screen: self.allow_screen,
                        open: self.open || phone,
                    };
                    return Ok(Some(t.run(d, report).await?));
                }
            }
        }
        Ok(None)
    }
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".runs")
}
fn prepare(dir: &Path) -> Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.recursive(true).create(dir)?;
    Ok(())
}
async fn stop_requested(dir: &Path) -> Result<()> {
    let marker = dir.join("stop");
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let terminated = async {
        #[cfg(unix)]
        {
            term.recv().await;
        }
        #[cfg(not(unix))]
        std::future::pending::<()>().await;
    };
    tokio::select! {
    _=tokio::signal::ctrl_c()=>{},
    _=terminated=>{},
    _=async{while !marker.exists(){sleep(Duration::from_millis(80)).await}}=>{}
    }
    Ok(())
}
async fn run(mut opts: Options, background: bool) -> Result<u8> {
    let case = opts.validate(background)?;
    let worker = env::var("MOBILE_AGENT_CHILD_ID")
        .ok()
        .map(|id| Uuid::parse_str(&id))
        .transpose()?;
    let id = worker.unwrap_or_else(Uuid::new_v4).to_string();
    let dir = root().join(&id);
    let device = device::resolve(&opts, background).await?;
    let hash = visual::hash(device.as_bytes());
    let mut report = json!({
        "id": id, "status": "queued", "mode": opts.mode, "deviceHash": hash,
        "driver": if opts.observation.is_some() && opts.stream_url.is_some() {"stream"} else if opts.panel.is_some() {"panel"} else {"argent"},
        "started": stamp(), "steps": [], "released": false
    });
    if let Some(s) = &opts.suite {
        s.initialize(&mut report);
    }
    if worker.is_none() {
        prepare(&dir)?;
        save(&dir, &report)?;
    }
    if background {
        let mut cmd = Command::new(env::current_exe()?);
        cmd.arg("run")
            .args(env::args_os().skip(2))
            .env("MOBILE_AGENT_CHILD_ID", &id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        cmd.process_group(0);
        cmd.spawn().context("worker_start_failed")?;
        println!("{}", json!({"id":id,"status":"queued"}));
        return Ok(0);
    }
    let lock = root().join(format!("{hash}.lock"));
    let mut held = false;
    let result = async {
        use std::io::Write;
        let mut file = fs::File::create_new(&lock).map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::anyhow!("device_busy")
            } else {
                e.into()
            }
        })?;
        held = true;
        file.write_all(id.as_bytes())?;
        report["status"] = json!("running");
        save(&dir, &report)?;
        let mut driver = if opts.observation.is_some() && opts.stream_url.is_some() {
            None
        } else {
            Some(Driver::launch(&device, opts.panel.as_deref(), &dir, &id)?)
        };
        let execute = async {
            if let Some(d) = &driver {
                report["capabilities"] = timeout(Duration::from_secs(30), d.call("probe", Value::Null))
                    .await.context("device_discovery_timeout")??;
                d.progress(&report)?;
            }
            if let Some(settings) = &opts.observation {
                settings.execute(&opts, &dir, &id, driver.as_mut(), &mut report).await?;
                return Ok(None);
            }
            let d = driver.as_mut().context("driver_required")?;
            let mut seconds = opts.suite.as_ref().map_or(120, |s| s.timeout_secs());
            if is_physical_ios(&report["capabilities"]) {
                seconds += IPHONE_RUNNER_START_SECS;
                if opts.live { seconds += IPHONE_STREAM_START_SECS; }
            }
            timeout(
                Duration::from_secs(seconds),
                opts.execute(d, case.as_ref(), &dir, &mut report),
            )
            .await
            .context("run_timeout")?
        };
        let outcome = tokio::select! {
            biased;
            stop = stop_requested(&dir) => stop.and_then(|_| Err(anyhow::anyhow!("stop_requested"))),
            res = execute => res,
        };
        let Some(mut d) = driver else {
            return outcome;
        };
        let stream_status = if let Some(live) = d.live.take() {
            report["stream"] = live.describe();
            live.health()
        } else {
            Ok(())
        };
        let close = d.close().await;
        match &close {
            Ok(Some(status)) => report["argentRelease"] = json!(status),
            Ok(None) => {}
            Err(e) => {
                report["cleanupError"] = json!(reason(e));
                if report["driver"] == "argent" {
                    report["argentRelease"] = json!("failed");
                }
            }
        }
        let readings = outcome?;
        close?;
        stream_status?;
        Ok::<_, anyhow::Error>(readings)
    }.await;
    if held {
        fs::remove_file(&lock)?;
        report["localLockReleased"] = json!(true);
        report["released"] = json!(report["cleanupError"].is_null());
    }
    if let Err(e) = &result {
        error(&mut report, e);
    }
    report["finished"] = json!(stamp());
    if opts.suite.is_some() {
        suite::finish(&dir, &mut report)?;
    }
    save(&dir, &report)?;
    let mut out = json!({"id":id,"status":report["status"],"file":dir.join("report.json")});
    if opts.natural || opts.observation.is_some() {
        report::write(&dir, &report)?;
    }
    if opts.natural || opts.observation.is_some() || opts.suite.is_some() {
        out["html"] = json!(dir.join("report.html"));
    }
    if opts.suite.is_some() || opts.observation.is_some() {
        out["summary"] = report["summary"].clone();
    }
    if let Some(r) = report.get("reason") {
        out["reason"] = r.clone();
    }
    if let Some(e) = report.get("cleanupError") {
        out["cleanupError"] = e.clone();
    }
    if let Ok(Some(readings)) = result {
        out["readings"] = json!(readings);
    }
    if opts.natural {
        out["answer"] = json!(ask::answer(&report, &out));
        if let Some(items) = report["replays"]
            .as_array()
            .filter(|items| !items.is_empty())
        {
            out["replays"] = json!(items);
        }
    }
    if opts.natural && !opts.json_output {
        ask::print_answer(&out);
    } else {
        println!("{out}");
    }
    Ok(match text(&report, "status") {
        "pass" => 0,
        "fail" => 1,
        "review" => 2,
        "stopped" => 4,
        _ => 3,
    })
}
async fn entry() -> Result<u8> {
    let mut args = env::args_os().collect::<Vec<_>>();
    if args.len() == 1
        || (args.len() == 2
            && args[1].to_str().is_some_and(|s| {
                !s.starts_with('-') && (!s.is_ascii() || s.contains(char::is_whitespace))
            }))
    {
        args.insert(1, "ask".into());
    }
    let cli = match Cli::try_parse_from(args) {
        Ok(c) => c,
        Err(e) if !e.use_stderr() => {
            e.print()?;
            return Ok(0);
        }
        Err(_) => bail!("invalid_command"),
    };
    match cli.command {
        Action::Ask(args) => {
            let structured = args.json || ask::enabled("MVA_JSON");
            return match ask::start(args).await {
                Ok(code) => Ok(code),
                Err(e) => {
                    let reason = reason(&e);
                    let answer = ask::explain(&reason);
                    if structured {
                        println!(
                            "{}",
                            json!({"status":"error","reason":reason,"answer":answer})
                        );
                    } else {
                        eprintln!("{answer} ({reason})");
                    }
                    Ok(3)
                }
            };
        }
        Action::Observe(args) => return observe::start(args).await,
        Action::Test(args) => return suite::start(args).await,
        Action::Validate { case } => {
            let s = Scenario::parse(read_json(&case)?)?;
            println!("{}", json!({"valid":true,"steps":s.steps.len()}));
        }
        Action::Run(opts) => return run(opts, false).await,
        Action::Submit(opts) => return run(opts, true).await,
        Action::Stop { id } | Action::Status { id } => {
            let dir = root().join(id.to_string());
            let report = read_json(&dir.join("report.json"))?;
            if matches!(cli.command, Action::Stop { .. }) && report["finished"].is_null() {
                fs::write(dir.join("stop"), "")?;
                println!("{}", json!({"id":id.to_string(),"stopRequested":true}));
            } else {
                println!("{report}");
            }
        }
        Action::Matrix { file } => {
            let result = matrix::run(read_json(&file)?).await;
            if let Err(e) = &result {
                eprintln!("{}", reason(e));
            }
            return result;
        }
        Action::Library => return library().await,
        Action::CheckInput => {
            Scenario::parse(serde_json::from_reader(std::io::stdin())?)?;
        }
    }
    Ok(0)
}
#[tokio::main(flavor = "multi_thread", worker_threads = 3)]
async fn main() -> ExitCode {
    match entry().await {
        Ok(code) => code.into(),
        Err(e) => {
            println!("{}", json!({"status":"error","reason":reason(&e)}));
            3.into()
        }
    }
}
