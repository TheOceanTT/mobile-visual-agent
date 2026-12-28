mod history;
mod inference;
mod monitor;
mod recording;
pub(crate) use monitor::monitor;
mod temporal;

use crate::{
    Options, driver::Driver, live::Live, planner::VisionModel, report::save, visual::Rect,
};
use anyhow::{Context, Result, ensure};
use inference::Scheduler;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use temporal::{MAX_GAP_MS, Tracker, Window};
use tokio::time::{sleep_until, timeout};

#[derive(clap::Args)]
pub struct Args {
    /// Describe the visible behavior to check
    #[arg(long)]
    task: String,
    /// Discover a live device stream using local Argent
    #[arg(long, conflicts_with = "stream_url")]
    live: bool,
    /// Show a private local live viewer and wait for Start
    #[arg(long)]
    companion: bool,

    #[arg(long, requires = "live")]
    device: Option<String>,
    /// Read loopback MJPEG or H.264 directly, without a device driver
    #[arg(long)]
    stream_url: Option<String>,
    /// Use Gemini Live with GEMINI_API_KEY instead of VISION_URL
    #[arg(long)]
    gemini: bool,
    /// Permit sending the task and selected frames to the selected model
    #[arg(long)]
    allow_screen: bool,
    /// Also save the selected PNGs in the run directory
    #[arg(long)]
    evidence: bool,
    /// Save a silent recording of the observation region
    #[arg(long)]
    video: bool,
    #[arg(long, default_value_t=30, value_parser=clap::value_parser!(u64).range(2..=300))]
    seconds: u64,
    /// Normalized x,y,width,height. Limits both analysis and uploads
    #[arg(long, default_value="0,0,1,1", value_parser=parse_region)]
    region: Rect,
}

fn parse_region(s: &str) -> Result<Rect> {
    let values = s
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<f64>, _>>()?;
    let [x, y, width, height] = values[..] else {
        anyhow::bail!("invalid_region")
    };
    let region = Rect {
        x,
        y,
        width,
        height,
    };
    ensure!(region.valid(), "invalid_region");
    Ok(region)
}

pub struct Settings {
    model: VisionModel,
    task: String,
    region: Option<Rect>,
    seconds: u64,
}

pub async fn start(args: Args) -> Result<u8> {
    ensure!(args.allow_screen, "screen_permission_required");
    ensure!(!args.task.trim().is_empty(), "task_required");
    let device = if let Some(url) = &args.stream_url {
        crate::live::format(url)?;
        Some(format!("stream:{url}"))
    } else {
        ensure!(args.live, "stream_required");
        args.device
    };
    let settings = Settings {
        model: if args.gemini {
            VisionModel::gemini()?
        } else {
            VisionModel::configured()?
        },
        task: args.task,
        region: Some(args.region),
        seconds: args.seconds,
    };
    crate::runner::run(
        Options {
            mode: "observe".into(),
            companion: args.companion,
            device,
            stream_url: args.stream_url,
            evidence: args.evidence,
            video: args.video,
            observation: Some(settings),
            ..Default::default()
        },
        false,
    )
    .await
}

impl Settings {
    pub fn automatic(model: VisionModel, task: &str, seconds: u64) -> Self {
        Self {
            model,
            task: task.into(),
            seconds,
            region: None,
        }
    }

    pub async fn execute(
        &self,
        opts: &Options,
        dir: &Path,
        id: &str,
        driver: Option<&mut Driver>,
        report: &mut Value,
    ) -> Result<()> {
        let on_change = crate::runner::is_physical_ios(&report["capabilities"]);
        let url = match &opts.stream_url {
            Some(url) => url.clone(),
            None => {
                let driver = driver.as_deref().context("driver_required")?;
                let mut seconds = 30;
                if on_change {
                    seconds += crate::runner::IPHONE_STREAM_START_SECS;
                    if opts.app.is_some() {
                        seconds += crate::runner::IPHONE_RUNNER_START_SECS;
                    }
                }
                let url = timeout(Duration::from_secs(seconds), async {
                    if opts.vision_only
                        && let Some(app) = &opts.app
                    {
                        crate::vision::foreground(driver, app).await?;
                    } else if let Some(app) = &opts.app {
                        if on_change && opts.allow_navigation && opts.allow_ui {
                            driver.call("open", json!(app)).await?;
                        }
                        crate::ask::foreground(driver, Some(app)).await?;
                    }
                    driver.call("streamUrl", Value::Null).await
                })
                .await
                .context("stream_discovery_timeout")??;
                url.as_str().context("invalid_stream_url")?.to_owned()
            }
        };
        let android = opts.stream_url.is_none() && report["capabilities"]["platform"] == "android";
        let mut live = Live::start(&url, on_change, android).await?;
        let on_change = live.on_change();
        if opts.companion {
            let panel = crate::companion::Companion::start(live.gate.clone(), dir, false).await?;
            timeout(Duration::from_secs(120), panel.control.wait())
                .await
                .context("companion_start_timeout")??;
            panel.control.phase("locating");
            live.companion = Some(panel);
        }
        let (mut live, region) = match self.region {
            Some(region) => (live, region),
            None => {
                crate::ask::prepare(&self.model, &self.task, live, driver, opts, report).await?
            }
        };
        let mut model = self.model.clone();
        let session = if let VisionModel::Gemini(slot) = &mut model {
            let session = crate::gemini::Session::open(crate::gemini::Prompt::Observation).await?;
            *slot = Some(session.clone());
            report["model"] = json!(crate::gemini::MODEL);
            Some(session)
        } else {
            None
        };
        let first = if opts.natural || opts.companion || session.is_some() {
            live.next(None).await?
        } else {
            live.after(0).await?
        };
        // 定位期间页面可能一直没变。观察窗口从定位完成时开始，不能扣掉推理耗时。
        let origin = if on_change {
            std::time::Instant::now()
        } else {
            first.instant
        };
        let deadline = origin + Duration::from_secs(self.seconds);
        let mut tracker = Tracker::new(first, region, origin)?;
        let recording = opts
            .video
            .then(|| {
                recording::Recording::start(dir, region, tracker.last.clone(), self.seconds * 1000)
            })
            .transpose()?;
        let mut window = Window::new(tracker.last.clone());
        let mut samples = vec![tracker.last.sample.clone()];
        let mut scheduler = Scheduler::new(
            model,
            self.task.clone(),
            region,
            opts.evidence.then(|| dir.to_owned()),
        );
        report["windows"] = json!([]);
        report["region"] = json!(region);
        report["durationMs"] = json!(self.seconds * 1000);
        save(dir, report)?;
        if opts.natural {
            eprintln!("已开始观察，共 {} 秒。现在可以触发待测行为。", self.seconds);
        } else {
            eprintln!("Observing {}s  {id}", self.seconds);
        }
        let mut history = (opts.natural || opts.companion)
            .then(|| history::History::start(&tracker.last, live.control(), opts.natural));
        let mut replay = None;
        if history.is_some() {
            report["replays"] = json!([]);
        }
        if let Some(c) = live.control() {
            c.show("observing", "observe", None, Some(region));
        }
        // 视频上传和窗口推理互不等待。编码落后时跳过预览，不堆积旧画面。
        let mut preview = tokio::task::JoinSet::new();
        let mut ticks = tokio::time::interval(Duration::from_secs(1));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let capture = async {
            loop {
                let due = scheduler.deadline(&window, &tracker.last);
                tokio::select! {
                    biased;
                    _ = sleep_until(deadline.into()) => break,
                    Some(sent) = preview.join_next(), if !preview.is_empty() => sent??,
                    _ = ticks.tick(), if session.is_some() && preview.is_empty() => {
                        let stream = session.as_ref().unwrap().clone();
                        let pixels = tracker.last.frame.pixels.clone();
                        preview.spawn(async move { stream.preview(pixels, region).await });
                    }
                    result = scheduler.receive(&samples,report), if scheduler.busy() => {
                        if let (Some(c), Some(answer)) = (live.control(), result?) {
                            c.answer(&answer);
                        }
                        save(dir,report)?;
                    },
                    Some(query) = async { history.as_mut()?.next(&tracker.last, origin).await },
                        if replay.is_none() => replay = Some(query),
                    _ = Scheduler::due(due) => {
                        let batch = std::mem::replace(&mut window, Window::new(tracker.last.clone()));
                        scheduler.submit(batch, &tracker.last, &samples, report);
                        save(dir, report)?;
                    },
                    next = live.after(tracker.last.sample.seq) => {
                        let frame = next?;
                        if frame.instant > deadline { break; }
                        let prev = tracker.push(frame)?;
                        if let Some(video)=&recording {video.push(&tracker.last)?;}
                        if let Some(h)=&mut history{
                            h.record(&prev,&tracker.last);
                        }
                        window.add(prev,&tracker.last);
                        samples.push(tracker.last.sample.clone());
                    }
                }
                // 首次请求建立视觉基线。后续静止时不重复询问，推理积压时合并窗口。
                if !scheduler.busy()
                    && let Some(query) = replay.take()
                {
                    let answer = scheduler.replay(query, &samples, report);
                    if let (Some(c), Some(answer)) = (live.control(), answer) {
                        c.answer(answer);
                    }
                    save(dir, report)?;
                }
            }
            live.health()
        }
        .await;
        let queued = history
            .as_mut()
            .and_then(|h| h.close(&tracker.last, origin));
        report["stream"] = live.describe();
        drop(live);
        let max_gap = samples
            .iter()
            .map(|s| s.gap_ms)
            .max()
            .unwrap_or(0)
            .max(self.seconds * 1000 - tracker.last.sample.ms);
        let changes = samples.iter().filter(|s| s.changed()).count();
        report["summary"] = json!({"frames":samples.len(),"changedFrames":changes,
            "maxGapMs":max_gap,"reversals":samples.iter().filter(|s|s.reversed).count(),
            "resumptions":samples.iter().filter(|s|s.resumed_after_ms.is_some()).count()});
        report["samples"] = json!(samples);
        capture?;
        if let Some(sent) = preview.join_next().await {
            sent??;
        }
        if let Some(video) = recording {
            video.finish().await?;
            report["video"] = json!("observation.mp4");
        }
        save(dir, report)?;
        if scheduler.busy() {
            scheduler.receive(&samples, report).await?;
        }
        for query in replay.into_iter().chain(queued) {
            scheduler.replay(query, &samples, report);
            if scheduler.busy() {
                scheduler.receive(&samples, report).await?;
            }
        }
        let quiet_tail = changes > 0 && tracker.last.sample.ms - window.first.sample.ms >= 500;
        if tracker.last.sample.seq > window.first.sample.seq
            && (window.changes > 0 || quiet_tail || scheduler.requests == 0)
        {
            scheduler.submit(window, &tracker.last, &samples, report);
            scheduler.receive(&samples, report).await?;
        }
        if let Some(session) = session {
            report["gemini"] = session.finish().await?;
        }
        let summary = &mut report["summary"];
        summary["requests"] = json!(scheduler.requests);
        summary["anomalies"] = json!(scheduler.failures.len());
        summary["findings"] = json!(scheduler.failures);
        summary["uncoveredEvents"] = json!(scheduler.uncovered);
        let (status, reason) = if !scheduler.failures.is_empty() {
            ("fail", Some("visual_anomaly"))
        } else if scheduler.replay_anomaly {
            ("review", Some("replay_anomaly"))
        } else if on_change && changes == 0 {
            ("review", Some("no_observed_activity"))
        } else if max_gap > MAX_GAP_MS {
            ("review", Some("sampling_gap"))
        } else if scheduler.uncovered > 0 {
            ("review", Some("incomplete_evidence"))
        } else if changes == 0 || scheduler.normal == 0 && scheduler.uncertain == 0 {
            ("review", Some("no_observed_activity"))
        } else if scheduler.uncertain > 0 {
            ("review", Some("visual_unconfirmed"))
        } else {
            ("pass", None)
        };
        report["status"] = json!(status);
        if let Some(reason) = reason {
            report["reason"] = json!(reason);
        }
        Ok(())
    }
}
