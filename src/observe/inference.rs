use super::history::Replay;
use super::temporal::{Point, Sample, Window};
use crate::{
    planner::{VisionModel, image_part},
    visual::{Rect, png},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, time::Duration};
use tokio::{
    task::JoinSet,
    time::{Instant, timeout},
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Finding {
    Normal,
    Idle,
    Uncertain,
    Stall,
    Detached,
    Jump,
    Flicker,
    Other,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Decision {
    finding: Finding,
    from_seq: u64,
    to_seq: u64,
}

impl Decision {
    fn parse(reply: &str, frames: &[u64]) -> Result<Self> {
        let d: Self = serde_json::from_str(reply).context("invalid_model_reply")?;
        ensure!(
            d.from_seq < d.to_seq && frames.contains(&d.from_seq) && frames.contains(&d.to_seq),
            "invalid_observation_range"
        );
        Ok(d)
    }
}

pub struct Scheduler {
    model: VisionModel,
    task: String,
    region: Rect,
    evidence: Option<PathBuf>,
    pending: JoinSet<Result<Decision>>,
    previous: Option<Decision>,
    replaying: bool,
    pub replay_anomaly: bool,
    pub normal: usize,
    pub failures: Vec<Value>,
    pub uncovered: usize,
    pub uncertain: usize,
    pub requests: usize,
    next_submit: Option<Instant>,
}

impl Scheduler {
    pub fn new(model: VisionModel, task: String, region: Rect, evidence: Option<PathBuf>) -> Self {
        Self {
            model,
            task,
            region,
            evidence,
            pending: JoinSet::new(),
            previous: None,
            replaying: false,
            replay_anomaly: false,
            normal: 0,
            failures: Vec::new(),
            uncovered: 0,
            uncertain: 0,
            requests: 0,
            next_submit: None,
        }
    }

    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    // 按变化出帧的手机在事件后可能静止，不能靠下一帧唤醒限频中的请求。
    pub fn deadline(&self, window: &Window, last: &Point) -> Option<Instant> {
        if self.busy() || !(self.requests == 0 && last.sample.ms >= 1000 || window.ready(last)) {
            return None;
        }
        Some(self.next_submit.unwrap_or_else(Instant::now))
    }

    pub async fn due(deadline: Option<Instant>) {
        match deadline {
            Some(t) if t > Instant::now() => tokio::time::sleep_until(t).await,
            Some(_) => (),
            None => std::future::pending().await,
        }
    }

    pub fn submit(&mut self, window: Window, last: &Point, samples: &[Sample], report: &mut Value) {
        assert!(!self.busy());
        self.next_submit = Some(Instant::now() + Duration::from_millis(250));
        let mut info = json!({
            "startMs": window.first.sample.ms, "endMs": last.sample.ms,
            "trigger":window.trigger(last).unwrap_or(if self.requests == 0 {"baseline"} else {"tail"}),
            "changes":window.changes, "eventFrames":window.events,
            "maxGapMs":window.max_gap_ms,
        });
        let (points, missed) = window.frames(last.clone());
        self.uncovered += missed;
        info["uncoveredEvents"] = json!(missed);
        self.send(points, info, None, samples, report);
    }

    pub fn replay(
        &mut self,
        replay: Replay,
        samples: &[Sample],
        report: &mut Value,
    ) -> Option<&'static str> {
        let mut info = json!({"startMs":replay.points[0].sample.ms,
            "endMs":replay.points.last().unwrap().sample.ms});
        if replay.points.len() < 2 {
            let answer = "最近五秒可回看的画面不足，请稍后重试。";
            eprintln!("{answer}");
            info["answer"] = json!(answer);
            info["reason"] = json!("insufficient_frames");
            info["result"] = json!({"finding":"uncertain"});
            report["replays"].as_array_mut().unwrap().push(info);
            return Some(answer);
        }
        self.send(replay.points, info, Some(replay.question), samples, report);
        None
    }

    fn send(
        &mut self,
        points: Vec<Point>,
        mut info: Value,
        question: Option<String>,
        samples: &[Sample],
        report: &mut Value,
    ) {
        self.replaying = question.is_some();
        // 按序号取本窗口新增的样本，最多发送 16 段轨迹，避免慢请求造成上下文无限增长。
        let start = (points[0].sample.seq - samples[0].seq + 1) as usize;
        let end = (points.last().unwrap().sample.seq - samples[0].seq) as usize;
        let current = &samples[start..=end];
        let trajectory: Vec<_> = current.chunks(current.len().div_ceil(16)).map(|chunk| {
            let end = chunk.last().unwrap();
            json!({"ms":end.ms, "changes":chunk.iter().filter(|s|s.changed()).count(),
                "dy":chunk.iter().filter_map(|s|s.dy).sum::<i32>(),
                "bottomGapPx":end.bottom_gap_px, "pauseMs":chunk.iter().filter_map(|s|s.resumed_after_ms).max()})
        }).collect();
        let frames: Vec<_> = points.iter().map(|p| p.sample.seq).collect();
        info["frames"] = json!(frames);
        let context = json!({"task":self.task, "previous":self.previous, "window":info, "trajectory":trajectory,"followup":question});
        let evidence = self.evidence.clone();
        if evidence.is_some() {
            info["evidence"] = json!(
                frames
                    .iter()
                    .map(|n| format!("frame-{n}.png"))
                    .collect::<Vec<_>>()
            );
        }
        let key = if self.replaying { "replays" } else { "windows" };
        report[key].as_array_mut().unwrap().push(info);
        if !self.replaying {
            self.requests += 1;
        }
        let model = self.model.clone();
        let region = self.region;
        self.pending.spawn(async move {
            let content = tokio::task::spawn_blocking(move || {
                let mut content = vec![json!({"type":"text","text":context.to_string()})];
                for p in points {
                    let bytes = png(&region.crop(&p.frame.pixels)?)?;
                    if let Some(dir) = &evidence {
                        fs::write(dir.join(format!("frame-{}.png", p.sample.seq)), &bytes)?;
                    }
                    content.push(json!({"type":"text","text":serde_json::to_string(&p.sample)?}));
                    content.push(image_part(&bytes));
                }
                Ok::<_, anyhow::Error>(content)
            })
            .await??;
            let reply = timeout(Duration::from_secs(45), model.observe(content))
                .await
                .context("decision_timeout")??;
            Decision::parse(&reply, &frames)
        });
    }

    pub async fn receive(
        &mut self,
        samples: &[Sample],
        report: &mut Value,
    ) -> Result<Option<String>> {
        let result = self
            .pending
            .join_next()
            .await
            .context("missing_observation")?;
        let d = result??;
        if self.replaying {
            self.replay_anomaly |= !matches!(
                d.finding,
                Finding::Normal | Finding::Idle | Finding::Uncertain
            );
            let window = report["replays"]
                .as_array_mut()
                .unwrap()
                .last_mut()
                .unwrap();
            window["result"] = json!(d);
            let answer = format!(
                "回看 {}–{} 毫秒的画面，{}。",
                window["startMs"],
                window["endMs"],
                crate::ask::finding(window["result"]["finding"].as_str().unwrap())
            );
            eprintln!("{answer}");
            window["answer"] = json!(answer);
            return Ok(Some(answer));
        }
        self.previous = Some(d);
        let window = report["windows"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        window["result"] = json!(d);
        match d.finding {
            Finding::Normal if window["changes"] != 0 => self.normal += 1,
            Finding::Idle | Finding::Normal => {}
            Finding::Uncertain => self.uncertain += 1,
            _ => self.failures.push(json!({"finding":d.finding,
                "fromMs":samples[(d.from_seq - samples[0].seq) as usize].ms,
                "toMs":samples[(d.to_seq - samples[0].seq) as usize].ms})),
        }
        Ok(None)
    }
}
