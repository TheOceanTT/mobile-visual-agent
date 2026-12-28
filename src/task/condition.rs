use super::{Page, RISK, Snapshot, page};
use crate::{driver::Driver, gemini::Session, live::Live, visual::Rect};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::{Duration, Instant};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Condition {
    action: String,
    label: String,
    timeout_ms: u64,
}

impl Condition {
    pub fn parse(raw: Value, task: &str) -> Result<Self> {
        let c: Self = serde_json::from_value(raw).context("invalid_condition")?;
        let verb = match c.action.as_str() {
            "tap" => "点击",
            "longPress" => "长按",
            _ => bail!("invalid_condition"),
        };
        ensure!(
            (100..=5000).contains(&c.timeout_ms)
                && !c.label.trim().is_empty()
                && !c.label.contains(['「', '」'])
                && !RISK.is_match(&c.label),
            "invalid_condition"
        );
        ensure!(
            task.contains(&format!("{verb}「{}」", c.label))
                || task.contains(&format!("等待「{}」出现后{verb}", c.label)),
            "condition_not_authorized"
        );
        Ok(c)
    }

    fn find(&self, p: &Page) -> Result<Option<usize>> {
        let mut matches = p
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item["label"] == self.label);
        let Some((i, item)) = matches.next() else {
            return Ok(None);
        };
        ensure!(matches.next().is_none(), "ambiguous_selector");
        let permission = if self.action == "tap" {
            "tappable"
        } else {
            "gesturable"
        };
        ensure!(
            item[permission] == true && item["editable"] != true,
            "forbidden_target"
        );
        Ok(Some(i))
    }

    pub async fn resolve(
        &self,
        d: &mut Driver,
        app: &str,
        session: Option<&Session>,
        step: &mut Value,
    ) -> Result<(Snapshot, Value, Option<Instant>)> {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(self.timeout_ms);
        let mut preview_at = Instant::now();
        step["conditional"] = json!(true);
        loop {
            d.checkpoint().await?;
            if let Some(c) = d.control() {
                c.wait().await?;
            }
            ensure!(Instant::now() < deadline, "condition_timeout");
            let live = d.live.as_ref().context("live_required")?;
            let seq = live.seq();
            let current = page(d, app).await?;
            if let Some(i) = self.find(&current)? {
                step["timing"]["conditionMs"] = json!(start.elapsed().as_millis());
                let locked = Instant::now();
                let s = Snapshot::bind(d, current, i).await?;
                step["timing"]["settleMs"] = json!(locked.elapsed().as_millis());
                ensure!(Instant::now() < deadline, "condition_timeout");
                return Ok((s, json!({"action":self.action,"ref":i+1}), Some(deadline)));
            }
            let live = d.live.as_ref().unwrap();
            if let Some(session) = session
                && Instant::now() >= preview_at
            {
                let frame = live.subscribe().latest()?;
                session
                    .preview(
                        frame.pixels.clone(),
                        Rect {
                            x: 0.,
                            y: 0.,
                            width: 1.,
                            height: 1.,
                        },
                    )
                    .await?;
                preview_at = Instant::now() + Duration::from_secs(1);
            }
            // 真机静屏可能没有下一帧，保留低频读树以发现仅可访问性状态的变化。
            let limit = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(250));
            wait_event(live, session, step, seq, limit).await?;
        }
    }
}

pub(super) async fn wait_event(
    live: &Live,
    session: Option<&Session>,
    step: &mut Value,
    seq: u64,
    limit: Duration,
) -> Result<()> {
    let notification = async {
        match session {
            Some(s) => s.change().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        result=live.wake(seq,limit)=> result,
        event=notification=> {
            event?;
            step["proactive"]=json!(true);
            Ok(())
        }
        e=live.interruption()=>Err(e),
    }
}
