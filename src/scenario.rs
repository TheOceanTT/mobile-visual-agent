use crate::{
    action::{
        Action, Direction, Execution,
        tracking::{Baselines, Tracked, Tracking},
    },
    driver::{Driver, Node},
    planner::{Planner, Proposal, decide},
    selector::Selector,
    visual::*,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use tokio::time::{Duration, Instant, sleep};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Motion {
    target: Selector,
    direction: Direction,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    target: Selector,
    text: String,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum WatchSpec {
    Own(bool),
    Target(Tracking),
}
impl Step {
    fn watched(&self) -> bool {
        matches!(
            self.watch,
            Some(WatchSpec::Own(true) | WatchSpec::Target(_))
        )
    }
    fn action(&self) -> Result<Option<(&Selector, Action<'_>)>> {
        let actions = [
            self.tap.as_ref().map(|s| (s, Action::Tap)),
            self.long_press.as_ref().map(|s| (s, Action::LongPress)),
            self.swipe.as_ref().map(|s| {
                (
                    &s.target,
                    Action::Swipe {
                        direction: s.direction,
                    },
                )
            }),
            self.scroll.as_ref().map(|s| {
                (
                    &s.target,
                    Action::Scroll {
                        direction: s.direction,
                    },
                )
            }),
            self.input
                .as_ref()
                .map(|s| (&s.target, Action::Type { text: &s.text })),
        ];
        let mut items = actions.into_iter().flatten();
        let action = items.next();
        ensure!(items.next().is_none(), "invalid_step");
        Ok(action)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    tap: Option<Selector>,
    expect: Vec<Selector>,
    #[serde(default, rename = "expectAbsent")]
    absent: Vec<Selector>,
    instruction: Option<String>,
    watch: Option<WatchSpec>,
    #[serde(rename = "longPress")]
    long_press: Option<Selector>,
    swipe: Option<Motion>,
    scroll: Option<Motion>,
    #[serde(rename = "type")]
    input: Option<Input>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    version: u8,
    pub name: String,
    pub app: String,
    pub steps: Vec<Step>,
}

impl Scenario {
    pub fn parse(input: Value) -> Result<Self> {
        fn has_null(v: &Value) -> bool {
            match v {
                Value::Object(o) => o.values().any(has_null),
                Value::Array(a) => a.iter().any(has_null),
                _ => v.is_null(),
            }
        }
        ensure!(!has_null(&input), "invalid_scenario");
        let s: Self = serde_json::from_value(input).context("invalid_scenario")?;
        ensure!(
            s.version == 1
                && !s.app.trim().is_empty()
                && !s.name.trim().is_empty()
                && !s.steps.is_empty(),
            "invalid_scenario"
        );
        for step in &s.steps {
            ensure!(!step.expect.is_empty(), "missing_expect");
            if let Some((sel, action)) = step.action()? {
                sel.validate()?;
                action.validate()?;
                ensure!(
                    step.instruction.is_none() || matches!(action, Action::Tap),
                    "invalid_instruction"
                );
            } else {
                ensure!(
                    step.instruction.is_none() && step.watch.is_none(),
                    "invalid_step"
                );
            }
            ensure!(
                step.instruction
                    .as_ref()
                    .is_none_or(|v| !v.trim().is_empty()),
                "invalid_instruction"
            );
            if let Some(WatchSpec::Target(w)) = &step.watch {
                w.validate()?;
            }
            for sel in step.expect.iter().chain(&step.absent) {
                sel.validate()?;
            }
        }
        Ok(s)
    }
}
fn verify_identity(initial: &Node, current: &Node) -> Result<()> {
    ensure!(
        [
            "identifier",
            "label",
            "kind",
            "selected",
            "focused",
            "editable"
        ]
        .iter()
        .all(|key| initial.get(key) == current.get(key)),
        "stale_target"
    );
    Ok(())
}

fn verify_target(initial: &Node, current: &Node) -> Result<()> {
    ensure!(initial.frame == current.frame, "stale_target");
    verify_identity(initial, current)
}

struct Observation {
    node: Node,
    patch: image::RgbaImage,
    image: std::sync::Arc<image::RgbaImage>,
    nodes: Vec<Node>,
}

pub struct ScenarioRun<'a> {
    pub driver: &'a mut Driver,
    pub app: &'a str,
    pub planner: Planner,
    pub video: bool,
    pub evidence: Option<&'a Path>,
}
impl ScenarioRun<'_> {
    async fn matches(&mut self, spec: &Step) -> Result<bool> {
        let nodes = self.driver.nodes(self.app).await?;
        for s in &spec.expect {
            if s.find(&nodes)?.is_none() {
                return Ok(false);
            }
        }
        for s in &spec.absent {
            if s.find(&nodes)?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }
    async fn expect(&mut self, spec: &Step) -> Result<bool> {
        let mut until = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(c) = self.driver.control() {
                let start = Instant::now();
                c.wait().await?;
                until += start.elapsed();
            }
            let seq = self.driver.live.as_ref().map(|l| l.seq());
            if self.matches(spec).await? {
                return Ok(true);
            }
            if let (Some(live), Some(seq)) = (&self.driver.live, seq) {
                live.wake(seq, Duration::from_millis(150)).await?;
            } else {
                sleep(Duration::from_millis(100)).await;
            }
            if Instant::now() >= until {
                return Ok(false);
            }
        }
    }
    async fn observe(&mut self, sel: &Selector, arm: Option<Rect>) -> Result<Observation> {
        let img = self.driver.image(arm.map(|r| vec![r])).await?;
        let nodes = self.driver.nodes(self.app).await?;
        let node = sel.target(&nodes)?;
        let patch = node.frame.unwrap().crop(&img)?;
        Ok(Observation {
            node,
            patch,
            image: img,
            nodes,
        })
    }
    async fn baseline(&mut self, sel: &Selector, settle: bool) -> Result<Observation> {
        let mut target = sel.target(&self.driver.locate_nodes(self.app).await?)?;
        if !settle {
            let observed = self.observe(sel, target.frame).await?;
            if self.driver.live.is_some() {
                verify_target(&target, &observed.node)?;
            }
            return Ok(observed);
        }

        // 仅在锁定基线前允许同一控件移动。模型审批和派发前复核仍使用原基线。
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut previous = None;
        loop {
            let rect = target.frame.unwrap();
            if let Some(c) = self.driver.control() {
                c.focus(rect);
            }
            let image = self.driver.image(Some(vec![rect])).await?;
            if let Some(live) = &mut self.driver.live {
                // 真机静止时可能停发，连续流则至少等到下一帧。期间闪回也会被记录。
                live.settle_frame().await?;
            }
            let nodes = self.driver.nodes(self.app).await?;
            let node = sel.target(&nodes)?;
            verify_identity(&target, &node)?;
            ensure!(Instant::now() <= deadline, "stale_target");
            if node.frame == target.frame {
                let patch = rect.crop(&image)?;
                let stable = match &self.driver.live {
                    Some(live) => live.unchanged(rect)?,
                    None => previous.as_ref() == Some(&patch),
                };
                if stable {
                    return Ok(Observation {
                        node,
                        patch,
                        image,
                        nodes,
                    });
                }
                previous = Some(patch);
            } else {
                previous = None;
            }
            target = node;
            if self.driver.live.is_none() {
                sleep(Duration::from_millis(50)).await;
            }
            ensure!(Instant::now() < deadline, "stale_target");
        }
    }
    async fn run_step(
        &mut self,
        settle: bool,
        spec: &Step,
        step: &mut Value,
        bases: &mut Baselines,
        publish: &mut impl FnMut(&Value) -> Result<()>,
    ) -> Result<&'static str> {
        if let Some(c) = self.driver.control() {
            c.show("locating", "", None, None);
            c.wait().await?;
        }
        let Some((sel, action)) = spec.action()? else {
            step["action"] = json!("assert");
            return Ok(if self.expect(spec).await? {
                "pass"
            } else {
                "fail"
            });
        };
        step["action"] = json!(action.name());
        ensure!(
            matches!(action, Action::Tap) || matches!(self.planner, Planner::Local),
            "tap_approval_only"
        );
        let tracking = if let Some(WatchSpec::Target(spec)) = &spec.watch {
            Some(Tracked {
                spec,
                app: self.app,
            })
        } else {
            None
        };
        ensure!(
            tracking.is_none() || !self.video,
            "moving_watch_video_unsupported"
        );
        if let Some(c) = self.driver.control() {
            c.show("settling", action.name(), None, None);
        }
        let start = Instant::now();
        let baseline = self.baseline(sel, settle).await?;
        let initial = &baseline.node;
        let before = &baseline.patch;
        step["timing"]["captureMs"] = json!(start.elapsed().as_millis());
        let rect = initial.frame.unwrap();
        step["before"] = json!(hash(before));
        if !matches!(self.planner, Planner::Local) {
            if let Some(c) = self.driver.control() {
                c.show("planning", action.name(), Some(rect), None);
            }
            let proposal = Proposal {
                input: Value::Null,
                instruction: Some(
                    spec.instruction
                        .clone()
                        .unwrap_or(serde_json::to_string(sel)?),
                ),
                image: Some(png(before)?),
                turn: 0,
                session: None,
            };
            let start = self.driver.live.as_ref().map(|l| l.seq());
            let planning = Instant::now();
            let result = decide(
                self.driver,
                &self.planner,
                proposal,
                |bytes| {
                    step["monitored"] = json!(step["monitored"].as_u64().unwrap() + 1);
                    ensure!(rect.crop(&decode(bytes)?)? == *before, "stale_target");
                    Ok(())
                },
                |nodes| verify_target(initial, &sel.target(&nodes)?),
                self.app,
            )
            .await;
            step["timing"]["decisionMs"] = json!(planning.elapsed().as_millis());
            if let (Some(start), Some(live)) = (start, &self.driver.live) {
                step["monitored"] = json!(live.seq().saturating_sub(start));
            }
            let choice = result?;
            ensure!(choice == "tap", "proposal_refused");
        }
        if let Some(c) = self.driver.control() {
            step["gate"] = json!(c.preview(action.name(), initial).await?);
        }
        let watched = spec.watched();
        let record = watched && self.video;
        if record {
            self.driver.call("start", Value::Null).await?;
        }
        let result = async {
            // 本地直连在稳定检查末尾刚读过新树。中间若有模型、人工或录屏等待，则必须再读一次。
            let recheck;
            let snapshot = if self.driver.live.is_some()
                && self.driver.control().is_none()
                && matches!(self.planner, Planner::Local)
                && !record
            {
                &baseline
            } else {
                recheck = self.observe(sel, None).await?;
                verify_target(initial, &recheck.node)?;
                &recheck
            };
            if let Some(live) = &self.driver.live {
                live.gate.check(rect)?;
            } else {
                ensure!(*before == snapshot.patch, "stale_target");
            }
            let mut watch = Watch::new(before, rect, WatchMode::Reversion);
            step["timing"]["dispatchMs"] = json!(start.elapsed().as_millis());
            let sent = Instant::now();
            let mut exec = Execution {
                driver: self.driver,
                current: &snapshot.node,
                action,
                step,
                evidence: self.evidence,
            };
            if let Some(target) = &tracking {
                target
                    .run(
                        &mut exec,
                        bases,
                        &snapshot.image,
                        &snapshot.nodes,
                        None,
                        publish,
                    )
                    .await?;
            } else {
                exec.dispatch(watched.then_some(&mut watch), None, publish)
                    .await?;
            }
            let confirmed = self.expect(spec).await?;
            step["timing"]["responseMs"] = json!(sent.elapsed().as_millis());
            if !confirmed {
                return Ok(false);
            }
            if watched && tracking.is_none() {
                let img = self.driver.image(None).await?;
                if !self.matches(spec).await? {
                    return Ok(false);
                }
                let after = rect.crop(&img)?;
                step["after"] = json!(hash(&after));
                step["process"] = watch.finish(&after)?;
                if let Some(dir) = self.evidence {
                    for (name, img) in [("before", before), ("after", &after)] {
                        std::fs::write(
                            dir.join(format!("{}-{name}.png", step["index"])),
                            png(img)?,
                        )?;
                    }
                }
            }
            Ok::<_, anyhow::Error>(true)
        }
        .await;
        if record {
            let clip = self.driver.call("stop", Value::Null).await?;
            step["video"] = read_clip(clip, rect).await?;
        }
        if !result? || step["process"]["status"] == "fail" || step["video"]["status"] == "fail" {
            step["reason"] = json!(
                step["process"]["reason"]
                    .as_str()
                    .or(step["video"]["reason"].as_str())
                    .unwrap_or("expectation_failed")
            );
            return Ok("fail");
        }
        if step["process"]["status"] == "review"
            || step["video"]["status"] == "review" && step["video"]["reason"] != "sampling_gap"
        {
            return Ok("review");
        }
        Ok("pass")
    }
}

pub(crate) async fn run_case(
    s: &Scenario,
    mut engine: ScenarioRun<'_>,
    report: &mut Value,
) -> Result<()> {
    report["scenario"] = json!(s.name);
    let mut verdict = "pass";
    let mut bases = Baselines::default();
    for (index, spec) in s.steps.iter().enumerate() {
        let mut publish = engine.driver.live_progress(report, spec.watched());
        let step = crate::report::begin_step(report);
        let start = Instant::now();
        let status = engine
            .run_step(index > 0, spec, step, &mut bases, &mut publish)
            .await?;
        step["timing"]["totalMs"] = json!(start.elapsed().as_millis());
        step["status"] = json!(status);
        if status == "fail" || status == "review" && verdict == "pass" {
            report["reason"] = step["reason"]
                .as_str()
                .or(step["process"]["reason"].as_str())
                .map_or_else(|| json!("expectation_failed"), |r| json!(r));
        }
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
