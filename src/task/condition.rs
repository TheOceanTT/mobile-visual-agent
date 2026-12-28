use super::{Page, RISK, Snapshot, commands, page};
use crate::{driver::Driver, gemini::Session, live::Live};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use tokio::time::{Duration, Instant};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Condition {
    action: String,
    label: String,
    timeout_ms: u64,
}

pub(super) struct Ready {
    page: Page,
    index: usize,
    revision: u64,
}

impl Condition {
    pub fn plan(
        raw: Value,
        task: &str,
        offset: usize,
        action: &str,
        label: &str,
    ) -> Result<VecDeque<Self>> {
        let steps = match raw {
            Value::Array(items) => items,
            single => vec![single],
        };
        ensure!(
            (1..=4).contains(&steps.len()) && offset + 1 + steps.len() < 16,
            "invalid_condition"
        );
        let mut queue = VecDeque::new();
        // 整批授权先于首个动作。只允许用户逐项写出的连续指令，不能跳过中间断言或复用同一句。
        let mut clauses = commands::clauses(task).skip(offset);
        let matches = |clause: &str, verb: &str, target: &str| -> Result<()> {
            let cmds = commands::parse(clause).context("condition_not_authorized")?;
            ensure!(
                cmds.len() == 1 && cmds[0].matches_action(verb, target),
                "condition_not_authorized"
            );
            Ok(())
        };
        matches(
            clauses.next().context("condition_not_authorized")?,
            action,
            label,
        )?;
        for step in steps {
            let clause = clauses.next().context("condition_not_authorized")?;
            let c = Self::parse(step, clause)?;
            matches(clause, &c.action, &c.label)?;
            queue.push_back(c);
        }
        Ok(queue)
    }

    pub fn prepare(&self, page: Page, revision: u64) -> Result<Option<Ready>> {
        Ok(self.find(&page)?.map(|index| Ready {
            page,
            index,
            revision,
        }))
    }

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
        mut ready: Option<Ready>,
    ) -> Result<(Snapshot, Value, Option<Instant>)> {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(self.timeout_ms);
        step["conditional"] = json!(true);
        loop {
            d.checkpoint().await?;
            if let Some(c) = d.control() {
                c.wait().await?;
            }
            ensure!(Instant::now() < deadline, "condition_timeout");
            let live = d.live.as_ref().context("live_required")?;
            let seq = live.seq();
            let (current, found) = match ready.take() {
                Some(plan) if live.revision()? == plan.revision => {
                    step["prefetched"] = json!(true);
                    (plan.page, Some(plan.index))
                }
                _ => {
                    let current = page(d, app).await?;
                    let found = self.find(&current)?;
                    (current, found)
                }
            };
            if let Some(i) = found {
                step["timing"]["conditionMs"] = json!(start.elapsed().as_millis());
                let locked = Instant::now();
                let s = Snapshot::bind(d, current, i).await?;
                step["timing"]["settleMs"] = json!(locked.elapsed().as_millis());
                ensure!(Instant::now() < deadline, "condition_timeout");
                return Ok((s, json!({"action":self.action,"ref":i+1}), Some(deadline)));
            }
            let live = d.live.as_ref().unwrap();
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
