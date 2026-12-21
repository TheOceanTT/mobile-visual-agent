use crate::{
    driver::{Driver, Node},
    planner::{Planner, Proposal, decide},
    visual::*,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use tokio::time::{Duration, Instant, sleep};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selector {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    tap: Option<Selector>,
    expect: Vec<Selector>,
    instruction: Option<String>,
    pub watch: Option<bool>,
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
            ensure!(
                step.tap.is_some() || step.instruction.is_none() && step.watch.is_none(),
                "invalid_step"
            );
            ensure!(
                step.instruction
                    .as_ref()
                    .is_none_or(|v| !v.trim().is_empty()),
                "invalid_instruction"
            );
            for sel in step.expect.iter().chain(&step.tap) {
                ensure!(sel.id.is_some() || sel.label.is_some(), "missing_selector");
                ensure!(
                    [&sel.id, &sel.label, &sel.kind]
                        .into_iter()
                        .flatten()
                        .all(|s| !s.trim().is_empty()),
                    "invalid_selector"
                );
            }
        }
        Ok(s)
    }
}
fn verify_target(initial: &Node, current: &Node) -> Result<()> {
    ensure!(
        initial.frame == current.frame
            && ["identifier", "label", "kind", "selected"]
                .iter()
                .all(|key| initial.get(key) == current.get(key)),
        "stale_target"
    );
    Ok(())
}

impl Selector {
    fn find<'a>(&self, nodes: &'a [Node]) -> Result<Option<&'a Node>> {
        let mut matches = nodes.iter().filter(|n| {
            self.id.as_ref().is_none_or(|s| n.get("identifier") == s)
                && self.label.as_ref().is_none_or(|s| n.get("label") == s)
                && self
                    .kind
                    .as_ref()
                    .is_none_or(|s| n.label("kind").eq_ignore_ascii_case(s))
                && self
                    .selected
                    .is_none_or(|s| (n.get("selected") == true) == s)
        });
        let first = matches.next();
        ensure!(matches.next().is_none(), "ambiguous_selector");
        Ok(first)
    }
    fn target(&self, nodes: &[Node]) -> Result<Node> {
        let n = self
            .find(nodes)?
            .filter(|n| n.usable() && n.frame.is_some())
            .context("target_unavailable")?;
        ensure!(n.frame.unwrap().valid(), "invalid_bounds");
        Ok(n.clone())
    }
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
        Ok(true)
    }
    async fn expect(&mut self, spec: &Step) -> Result<bool> {
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            if self.matches(spec).await? {
                return Ok(true);
            }
            sleep(Duration::from_millis(100)).await;
            if Instant::now() >= until {
                return Ok(false);
            }
        }
    }
    async fn observe(
        &mut self,
        sel: &Selector,
        arm: Option<Rect>,
    ) -> Result<(Node, image::RgbaImage)> {
        let img = self.driver.image(arm.map(|r| vec![r])).await?;
        let node = sel.target(&self.driver.nodes(self.app).await?)?;
        let patch = node.frame.unwrap().crop(&img)?;
        Ok((node, patch))
    }
    pub async fn run_step(
        &mut self,
        spec: &Step,
        step: &mut Value,
        publish: &mut impl FnMut(&Value) -> Result<()>,
    ) -> Result<&'static str> {
        let Some(sel) = &spec.tap else {
            step["action"] = json!("assert");
            return Ok(if self.expect(spec).await? {
                "pass"
            } else {
                "fail"
            });
        };
        step["action"] = json!("tap");
        let first = sel.target(&self.driver.nodes(self.app).await?)?;
        let (initial, before) = self.observe(sel, first.frame).await?;
        if self.driver.live.is_some() {
            verify_target(&first, &initial)?;
        }
        let rect = initial.frame.unwrap();
        step["before"] = json!(hash(&before));
        if !matches!(self.planner, Planner::Local) {
            let proposal = Proposal {
                input: Value::Null,
                instruction: Some(
                    spec.instruction
                        .clone()
                        .unwrap_or(serde_json::to_string(sel)?),
                ),
                image: Some(png(&before)?),
                turn: 0,
            };
            let start = self.driver.live.as_ref().map(|l| l.seq());
            let result = decide(
                self.driver,
                &self.planner,
                proposal,
                |bytes| {
                    step["monitored"] = json!(step["monitored"].as_u64().unwrap() + 1);
                    ensure!(rect.crop(&decode(bytes)?)? == before, "stale_target");
                    Ok(())
                },
                |nodes| verify_target(&initial, &sel.target(nodes)?),
                self.app,
            )
            .await;
            if let (Some(start), Some(live)) = (start, &self.driver.live) {
                step["monitored"] = json!(live.seq().saturating_sub(start));
            }
            let choice = result?;
            ensure!(choice == "tap", "proposal_refused");
        }
        let watched = spec.watch == Some(true);
        let record = watched && self.video;
        if record {
            self.driver.call("start", Value::Null).await?;
        }
        let result = async {
            let (current, patch) = self.observe(sel, None).await?;
            if let Some(live) = &self.driver.live {
                live.gate.check(rect)?;
            } else {
                ensure!(before == patch, "stale_target");
            }
            verify_target(&initial, &current)?;
            let mut watch = Watch::new(&before, rect);
            dispatch(
                self.driver,
                &current,
                step,
                watched.then_some(&mut watch),
                self.evidence,
                publish,
            )
            .await?;
            if !self.expect(spec).await? {
                return Ok(false);
            }
            if watched {
                let img = self.driver.image(None).await?;
                if !self.matches(spec).await? {
                    return Ok(false);
                }
                let after = rect.crop(&img)?;
                step["after"] = json!(hash(&after));
                step["process"] = watch.finish(&after)?;
                if let Some(dir) = self.evidence {
                    for (name, img) in [("before", &before), ("after", &after)] {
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

pub async fn dispatch(
    driver: &mut Driver,
    current: &Node,
    step: &mut Value,
    watch: Option<&mut Watch<'_>>,
    evidence: Option<&Path>,
    publish: &mut impl FnMut(&Value) -> Result<()>,
) -> Result<()> {
    driver.checkpoint().await?;
    step["receipt"] = json!("unknown");
    let Some(watch) = watch else {
        driver.tap(current).await?;
        step["receipt"] = json!("acknowledged");
        return Ok(());
    };
    step["live"] = json!([]);
    if let Some(live) = &driver.live {
        step["source"] = json!("video-stream");
        let mut cursor = live.seq();
        let collect = async {
            let mut start = None;
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let frame = tokio::select! {
                    result = live.after(cursor) => result?,
                    _ = tokio::time::sleep_until(deadline), if live.on_change() => break,
                };
                cursor = frame.seq;
                let elapsed = frame.received - *start.get_or_insert(frame.received);
                watch.receive_image(&frame.pixels, frame.received, step, evidence)?;
                let item = step["live"].as_array_mut().unwrap().last_mut().unwrap();
                item["sourceSeq"] = json!(frame.seq);
                item["keyframe"] = json!(frame.key);
                publish(step)?;
                if elapsed >= 2600 {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        // 即便设备的点击回执很慢，观察窗口也必须从派发时开始。
        let dispatch = async {
            driver.tap(current).await?;
            Ok::<_, anyhow::Error>(live.seq())
        };
        let (action, observations) = tokio::join!(dispatch, collect);
        step["ackSourceSeq"] = json!(action?);
        step["receipt"] = json!("acknowledged");
        observations?;
    } else if driver.batch {
        step["source"] = json!("runner-batch");
        driver
            .stream(Some(current.get("ref")), |bytes, t| {
                watch.receive(bytes, t, step, evidence)?;
                publish(step)
            })
            .await?;
    } else {
        driver.tap(current).await?;
    }
    step["receipt"] = json!("acknowledged");
    if driver.live.is_none() && !driver.batch {
        step["source"] = json!("screenshots");
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(2600) {
            let bytes = driver.capture().await?;
            watch.receive(&bytes, now(), step, evidence)?;
            publish(step)?;
            sleep(Duration::from_millis(30)).await;
        }
    }
    Ok(())
}
