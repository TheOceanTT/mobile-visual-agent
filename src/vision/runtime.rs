use super::{
    Gesture, Patch, Rect, Step, Template, foreground,
    plan::{self, Decision},
};
use crate::{
    driver::Driver,
    live::{Frame, Live},
    report,
    vision::inference::Engine,
    visual::{decode, difference, normalize},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{sync::Arc, time::Instant};
use tokio::time::{Duration, timeout};

pub(super) struct Runtime<'a> {
    pub d: &'a Driver,
    pub live: &'a Live,
    pub app: &'a str,
    pub generation: u64,
}

impl Runtime<'_> {
    fn current(&self) -> Result<Arc<Frame>> {
        if let Some(c) = self.d.control() {
            ensure!(c.generation() == self.generation, "visual_interrupted");
        }
        self.live.subscribe().latest()
    }

    async fn confirm(&self, rect: Rect) -> Result<()> {
        let frame = self.current()?;
        if frame.instant.elapsed() <= Duration::from_millis(150) {
            return Ok(());
        }
        ensure!(self.live.on_change(), "visual_expired");
        // 静屏可能不会再推帧。只在过期时取一次独立截图，不能把重复旧帧当新证据。
        let bytes = match &self.d.native {
            Some(n) => n.screen().await?,
            None => self.d.call("capture", Value::Null).await?,
        };
        let png = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            bytes.as_str().context("missing_screenshot")?,
        )?;
        let img = decode(&png)?;
        let base = &frame.pixels;
        ensure!(
            (img.width() as f64 / img.height() as f64 - base.width() as f64 / base.height() as f64)
                .abs()
                < 0.01,
            "geometry_changed"
        );
        let same = difference(&rect.crop(base)?, &rect.crop(&normalize(img, base))?)?;
        ensure!(same < 0.04, "stale_target");
        Ok(())
    }

    async fn stable(&self, rect: Rect, source: &Frame, next: Option<Rect>) -> Result<Arc<Frame>> {
        let base = self
            .live
            .gate
            .arm(std::iter::once(rect).chain(next).collect())?;
        if let Some(r) = next {
            ensure!(!r.changed(&source.pixels, &base.pixels)?, "stale_target");
        }
        ensure!(!rect.changed(&source.pixels, &base.pixels)?, "stale_target");
        let check = async { foreground(self.d, self.app).await };
        let settle = async {
            if self.live.on_change() {
                self.live.wake(base.seq, Duration::from_millis(90)).await
            } else {
                self.live.after(base.seq).await.map(|_| ())
            }
        };
        let ((), ()) = tokio::try_join!(settle, check)?;
        self.live.gate.check(rect)?;
        if let Some(r) = next {
            self.live.gate.check(r)?;
        }
        self.current()
    }

    async fn prepare(
        &self,
        g: Gesture,
        rect: Rect,
        source: &Frame,
        step: &mut Value,
        known: bool,
    ) -> Result<Arc<Frame>> {
        let op = g.operation();
        step["action"] = json!(op.name());
        step["target"] = json!(rect);
        let start = Instant::now();
        let prefetched = step["prefetched"] == true;
        if let Some(c) = self.d.control() {
            if !prefetched {
                self.live.gate.arm(vec![rect])?;
            }
            step["gate"] = json!(c.guard_action(op.name(), Some(rect), !known, known).await?);
            self.live.gate.check(rect)?;
        }
        if prefetched {
            self.live.gate.check(rect)?;
        } else {
            self.stable(rect, source, None).await?;
        }
        if let Some(n) = &self.d.native {
            tokio::try_join!(n.validate_geometry(self.live), self.confirm(rect))?;
        } else {
            self.confirm(rect).await?;
        }
        self.d.checkpoint().await?;
        // 设备检查期间采集仍在推进，验收只能从本次派发边界之后的帧开始。
        let before = self.current()?;
        step["beforeSeq"] = json!(before.seq);
        step["timing"]["gateMs"] = json!(start.elapsed().as_millis());
        step["timing"]["frameAgeMs"] = json!(before.instant.elapsed().as_millis());
        step["timing"]["dispatchMs"] = json!(source.instant.elapsed().as_millis());
        Ok(before)
    }

    async fn dispatch(&self, g: Gesture, rect: Rect, step: &mut Value) -> Result<()> {
        let sent = Instant::now();
        step["receipt"] = json!("unknown");
        self.d
            .visual_action(rect, g.operation(), self.generation)
            .await?;
        step["receipt"] = json!("acknowledged");
        step["timing"]["ackMs"] = json!(sent.elapsed().as_millis());
        Ok(())
    }

    async fn locate(&self, target: Arc<Template>, frame: &Frame) -> Result<Option<Rect>> {
        let pixels = frame.pixels.clone();
        tokio::task::spawn_blocking(move || target.locate(&pixels)).await?
    }

    pub async fn replay(
        &self,
        steps: Vec<(Gesture, Arc<Template>, Template)>,
        report: &mut Value,
    ) -> Result<()> {
        let mut ready = None;
        for (index, (gesture, target, proof)) in steps.iter().enumerate() {
            let step = report::begin_step(report);
            let start = Instant::now();
            let (frame, rect) = if let Some(pair) = ready.take() {
                step["prefetched"] = json!(true);
                pair
            } else {
                let frame = self.current()?;
                let rect = self
                    .locate(target.clone(), &frame)
                    .await?
                    .context("visual_missing")?;
                (frame, rect)
            };
            step["timing"]["locateMs"] = json!(start.elapsed().as_millis());
            ensure!(!proof.matches(&frame.pixels)?, "visual_uncertain");
            let before = self.prepare(*gesture, rect, &frame, step, true).await?;
            ensure!(!proof.matches(&before.pixels)?, "visual_uncertain");
            let verify = async {
                let feed = self.live.subscribe();
                let mut seq = before.seq;
                loop {
                    let after = feed.after(seq).await?;
                    seq = after.seq;
                    if proof.matches(&after.pixels)? {
                        return Ok::<_, anyhow::Error>(after);
                    }
                }
            };
            let (sent, observed) = tokio::join!(
                self.dispatch(*gesture, rect, step),
                timeout(Duration::from_secs(4), verify)
            );
            sent?;
            let after = observed.context("visual_mismatch")??;
            // 一次稳定检查同时覆盖本步结果和下一步目标。任一处变化，旧坐标都不能派发。
            let next = match steps.get(index + 1) {
                None => None,
                Some((_, target, _)) => self.locate(target.clone(), &after).await?,
            };
            let verified = self.stable(proof.rect(), &after, next).await?;
            ensure!(proof.matches(&verified.pixels)?, "stale_proof");
            ready = next.map(|rect| (after, rect));
            step["proofSeq"] = json!(verified.seq);
            step["proofRegion"] = json!(proof.rect());
            step["timing"]["totalMs"] = json!(start.elapsed().as_millis());
            step["status"] = json!("pass");
            self.d.progress(report)?;
        }
        Ok(())
    }

    pub async fn explore(
        &self,
        session: &mut Engine,
        task: &str,
        report: &mut Value,
        save: bool,
    ) -> Result<Vec<Step>> {
        let offset = report["steps"].as_array().unwrap().len();
        let mut recorded = vec![];
        let mut previous: Option<(Gesture, Rect, Arc<Frame>, Instant)> = None;
        for i in 0..=16 {
            self.current()?;
            if let Some(c) = self.d.control() {
                c.show("planning", "", None, None);
            }
            report["vision"]["modelTurns"] =
                json!(report["vision"]["modelTurns"].as_u64().unwrap() + 1);
            let turn = plan::decide(
                self.d,
                session,
                self.app,
                task,
                i,
                previous.as_ref().map(|p| p.2.as_ref()),
            )
            .await?;
            self.current()?;
            if matches!(turn.decision, Decision::Failed) {
                bail!("visual_assertion_failed")
            }
            if let Some((gesture, rect, before, start)) = previous.take() {
                let proof = turn.proof.context("missing_visual_proof")?;
                ensure!(
                    turn.frame.seq > before.seq
                        && super::target::changed(
                            &proof.crop(&before.pixels)?,
                            &proof.crop(&turn.frame.pixels)?
                        )?,
                    "visual_no_change"
                );
                ensure!(
                    !rect.contains(proof) || !matches!(gesture, Gesture::Tap | Gesture::LongPress),
                    "visual_uncertain"
                );
                let latest = self.current()?;
                ensure!(
                    !proof.changed(&turn.frame.pixels, &latest.pixels)?,
                    "stale_proof"
                );
                if save {
                    let patch = Patch::capture(proof, &turn.frame.pixels)?;
                    patch.load(&turn.frame.pixels)?;
                    recorded.push(Step {
                        gesture,
                        target: Patch::capture(rect, &before.pixels)?,
                        proof: patch,
                    });
                }
                let step = &mut report["steps"][offset + i - 1];
                step["status"] = json!("pass");
                step["proofSeq"] = json!(turn.frame.seq);
                step["proofRegion"] = json!(proof);
                step["timing"]["totalMs"] = json!(start.elapsed().as_millis());
                self.d.progress(report)?;
            }
            let Decision::Move(g, rect) = turn.decision else {
                foreground(self.d, self.app).await?;
                return Ok(recorded);
            };
            ensure!(i < 16, "visual_step_limit");
            let step = report::begin_step(report);
            step["timing"] = turn.timing;
            let target = Template::at(rect, &turn.frame.pixels)?;
            let img = turn.frame.pixels.clone();
            let found = tokio::task::spawn_blocking(move || target.locate(&img))
                .await??
                .context("visual_missing")?;
            ensure!(!self.live.gate.region_changed(found)?, "stale_target");
            let start = turn.frame.instant;
            let before = self.prepare(g, found, &turn.frame, step, false).await?;
            self.dispatch(g, found, step).await?;

            let changed = async {
                let mut cursor = before.seq;
                let feed = self.live.subscribe();
                loop {
                    let frame = feed.latest()?;
                    if frame.seq > cursor && difference(&before.pixels, &frame.pixels)? > 0.005 {
                        return Ok::<_, anyhow::Error>(());
                    }
                    cursor = frame.seq;
                    feed.after(cursor).await?;
                }
            };
            timeout(Duration::from_secs(4), changed)
                .await
                .context("visual_no_change")??;
            previous = Some((g, found, before, start));
        }
        bail!("visual_step_limit")
    }
}
