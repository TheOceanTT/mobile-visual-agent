use crate::{
    Options, ask, device,
    driver::{Driver, text},
    live,
    planner::Planner,
    read_json,
    report::{self, error, reason, save, stamp},
    scenario::{Scenario, ScenarioRun, run_case},
    suite, task, visual,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::Command,
    time::{sleep, timeout},
};
use uuid::Uuid;

// Argent 0.38 首次构建 Runner 最多 15 分钟，启动最多 2 分钟。
// 采集工具另需编译、签名及等待 macOS 相机授权。
pub(crate) const IPHONE_RUNNER_START_SECS: u64 = 17 * 60;
pub(crate) const IPHONE_STREAM_START_SECS: u64 = 6 * 60;

pub(crate) fn is_physical_ios(capabilities: &Value) -> bool {
    capabilities["platform"] == "ios" && capabilities["kind"] == "device"
}
impl Options {
    fn validate(&mut self, background: bool) -> Result<Option<Scenario>> {
        if self.driver != crate::native::DriverKind::Argent {
            self.vision_only = true;
            self.live = true;
        }
        ensure!(
            self.vision_only || (self.visual_case.is_none() && !self.allow_actions),
            "invalid_vision_options"
        );
        if self.companion {
            ensure!(
                !background && self.panel.is_none() && self.suite.is_none(),
                "companion_requires_foreground"
            );
            if self.stream_url.is_none() {
                self.live = true;
            }
        }
        if self.observation.is_some() {
            return Ok(None);
        }
        if self.vision_only {
            crate::vision::validate(self, background)?;
            self.mode = "vision".into();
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
                    && !self.allow_crops,
                "task_requires_run_and_app"
            );
            let p = self.planner.get_or_insert("local".to_owned());
            ensure!(p == "local" || self.allow_ui, "ui_permission_required");
            ensure!(
                !self.allow_screen || p == "model" || p == "gemini",
                "screen_requires_model"
            );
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
        if self.mode == "vision" {
            ensure!(
                !phone || d.native.is_some(),
                "visual_foreground_unsupported"
            );
            ensure!(
                report["capabilities"]["automation"] == true,
                "unsupported_device"
            );
            crate::vision::run(self, d, dir, report).await?;
            return Ok(None);
        }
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
                    let mut stream = live::Live::start(
                        &url,
                        self.live && phone,
                        self.live && report["capabilities"]["platform"] == "android",
                    )
                    .await?;
                    if self.companion {
                        stream.companion = Some(
                            crate::companion::Companion::start(stream.gate.clone(), dir, true)
                                .await?,
                        );
                    }
                    d.live = Some(stream);
                }
                if let Some(suite) = &self.suite {
                    suite.execute(self, d, dir, report).await?;
                    return Ok(None);
                }
                let app = if let Some(s) = case {
                    s.app.clone()
                } else if self.natural && !phone {
                    ask::foreground(d, self.app.as_deref()).await?
                } else {
                    self.app.clone().context("task_requires_run_and_app")?
                };
                let mut replacement = None;
                loop {
                    let result = async {
                        if let Some(c) = d.control() {
                            c.wait().await?;
                        }
                        if let Some(s) = case
                            && replacement.is_none()
                        {
                            let planner = if self.mode == "agent" {
                                Planner::Model
                            } else {
                                Planner::Local
                            };
                            run_case(
                                s,
                                ScenarioRun {
                                    driver: d,
                                    app: &app,
                                    planner,
                                    video: self.video,
                                    evidence: self.evidence.then_some(dir),
                                },
                                report,
                            )
                            .await?;
                            return Ok(None);
                        }
                        let planner = match (replacement.is_some(), self.planner.as_deref()) {
                            (false, Some("model")) => Planner::Model,
                            (false, Some("gemini")) => Planner::Gemini,
                            (false, Some("host")) => Planner::Host,
                            _ => Planner::Local,
                        };
                        report["planner"] = if replacement.is_some() {
                            json!("local")
                        } else {
                            json!(self.planner)
                        };
                        let t = task::Task {
                            checks: None,
                            evidence: self.evidence.then_some(dir),
                            app: &app,
                            task: replacement
                                .as_deref()
                                .or(self.task.as_deref())
                                .context("task_required")?,
                            expect: if replacement.is_some() {
                                None
                            } else {
                                self.expect.as_deref()
                            },
                            planner,
                            screen: replacement.is_none() && self.allow_screen,
                            open: replacement.is_none() && (self.open || phone),
                        };
                        if self.companion
                            && replacement.is_none()
                            && matches!(
                                t.planner,
                                Planner::Local | Planner::Model | Planner::Gemini
                            )
                        {
                            return t.session(d, report).await.map(Some);
                        }
                        Ok::<_, anyhow::Error>(Some(t.run(d, report).await?))
                    }
                    .await;
                    let result = match (result, d.control()) {
                        (Ok(readings), Some(control)) => control.finish().await.map(|()| readings),
                        (outcome, _) => outcome,
                    };
                    match result {
                        Err(e) if e.is::<crate::companion::Redirect>() => {
                            replacement = Some(e.downcast::<crate::companion::Redirect>()?.0);
                            if let Some(step) =
                                report["steps"].as_array_mut().and_then(|v| v.last_mut())
                                && step["status"] == "running"
                            {
                                step["status"] = json!("stopped");
                                step["reason"] = json!("operator_redirect");
                            }
                            report["status"] = json!("running");
                            report.as_object_mut().unwrap().remove("reason");
                            report["interventions"] =
                                json!(report["interventions"].as_u64().unwrap_or(0) + 1);
                            d.progress(report)?;
                        }
                        other => {
                            if replacement.is_some() && report["status"] == "pass" {
                                report["status"] = json!("review");
                                report["reason"] = json!("operator_redirect");
                            }
                            return other;
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}
pub(crate) fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(".runs")
}
pub(crate) fn prepare(dir: &Path) -> Result<()> {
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
pub(crate) async fn run(mut opts: Options, background: bool) -> Result<u8> {
    let start = tokio::time::Instant::now();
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
        "driver": if opts.driver!=crate::native::DriverKind::Argent {json!(opts.driver)} else if opts.observation.is_some() && opts.stream_url.is_some() {json!("stream")} else if opts.panel.is_some() {json!("panel")} else {json!("argent")},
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
            Some(if opts.driver==crate::native::DriverKind::Argent{
                Driver::launch(&device, opts.panel.as_deref(), &dir, &id)?
            }else{
                Driver::native(crate::native::Device::new(opts.driver,device.clone(),opts.app.clone().context("visual_app_required")?).await?,&dir)
            })
        };
        let execute = async {
            if let Some(d) = &mut driver {
                if opts.vision_only {
                    d.restrict_to_pixels().await;
                }
                report["capabilities"] = timeout(Duration::from_secs(30), async {match d.native.as_mut() {Some(n)=>n.probe().await,None=>d.call("probe", Value::Null).await}})
                    .await.context("device_discovery_timeout")??;
                d.progress(&report)?;
            }
            if let Some(settings) = &opts.observation {
                settings.execute(&opts, &dir, &id, driver.as_mut(), &mut report).await?;
                return Ok(None);
            }
            let d = driver.as_mut().context("driver_required")?;
            let mut seconds = opts.suite.as_ref().map_or(120, |s| s.timeout_secs());
            if d.native.is_none() && is_physical_ios(&report["capabilities"]) {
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
        report["uiTree"]=d.tree_stats().await;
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
    if opts.vision_only {
        report["elapsedMs"] = json!(start.elapsed().as_millis());
    }
    report["finished"] = json!(stamp());
    if opts.suite.is_some() {
        suite::finish(&dir, &mut report)?;
    }
    save(&dir, &report)?;
    let mut out = json!({"id":id,"status":report["status"],"file":dir.join("report.json")});
    if report["visualCaseSaved"] == true {
        out["visualCase"] = json!(dir.join("visual-case.json"));
    }
    let html = opts.vision_only
        || opts.natural
        || opts.observation.is_some()
        || opts.suite.is_none() && (opts.task.is_some() || opts.case.is_some());
    if html {
        report::write(&dir, &report)?;
    }
    if html || opts.suite.is_some() {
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
