use super::{
    history::History,
    inference::Scheduler,
    temporal::{Tracker, Window},
};
use crate::{companion::Control, live::Feed, planner::VisionModel, visual::Rect};
use anyhow::Result;
use serde_json::{Value, json};
use std::time::Instant;

// 操作与观察共用解码器。这里只读帧，不能对设备派发动作或重设动作基线。
pub(crate) async fn monitor<T>(
    feed: Feed,
    control: &Control,
    task: &str,
    gemini: bool,
    report: &mut Value,
    interaction: impl Future<Output = Result<T>>,
) -> Result<(T, bool)> {
    let region = Rect {
        x: 0.,
        y: 0.,
        width: 1.,
        height: 1.,
    };
    let origin = Instant::now();
    let mut tracker = Tracker::new(feed.latest()?, region, origin)?;
    let mut history = History::start(&tracker.last, Some(control), false);
    let mut samples = vec![tracker.last.sample.clone()];
    let model = if gemini {
        VisionModel::gemini()?
    } else {
        VisionModel::configured()?
    };
    let mut scheduler = Scheduler::new(model, task.into(), region, None);
    let mut window = Window::new(tracker.last.clone());
    let mut watching = false;
    let mut query = None;
    tokio::pin!(interaction);
    let result = loop {
        let due = if watching && control.monitoring() && !window.events.is_empty() {
            scheduler.deadline(&window, &tracker.last)
        } else {
            None
        };
        tokio::select! {
            biased;
            outcome = &mut interaction => break outcome?,
            answer = scheduler.receive(&samples,report), if scheduler.busy() => {
                if let Some(answer) = answer? {
                    control.answer(&answer);
                } else {
                    let w = report["windows"].as_array().unwrap().last().unwrap();
                    control.event(json!({"ms":w["endMs"], "finding": w["result"]["finding"]}));
                }
            }
            Some(q) = history.next(&tracker.last,origin), if query.is_none() => query = Some(q),
            _ = Scheduler::due(due) => {
                if control.monitoring() {
                    let batch = std::mem::replace(&mut window, Window::new(tracker.last.clone()));
                    scheduler.submit(batch, &tracker.last, &samples, report);
                }
            },
            next = feed.after(tracker.last.sample.seq) => {
                let prev = tracker.push(next?)?;
                history.record(&prev,&tracker.last);
                samples.push(tracker.last.sample.clone());
                let enabled = control.monitoring();
                if enabled && watching {
                    window.add(prev,&tracker.last);
                } else {
                    window = Window::new(tracker.last.clone());
                }
                watching = enabled;
            }
        }
        if !scheduler.busy()
            && let Some(q) = query.take()
            && let Some(answer) = scheduler.replay(q, &samples, report)
        {
            control.answer(answer);
        }
    };
    // 操作任务结束后仍要收齐已授权的结论，避免把未完成的送检判为通过。
    if scheduler.busy() {
        scheduler.receive(&samples, report).await?;
    }
    if watching && control.monitoring() && !window.events.is_empty() {
        scheduler.submit(window, &tracker.last, &samples, report);
        scheduler.receive(&samples, report).await?;
    }
    let review = !scheduler.failures.is_empty()
        || scheduler.replay_anomaly
        || scheduler.uncovered > 0
        || scheduler.uncertain > 0;
    Ok((result, review))
}
