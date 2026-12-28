use super::{Progress, Task};
use crate::{
    companion::{Control, Interrupt},
    driver::Driver,
    planner::Planner,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};

impl Task<'_> {
    pub async fn session(&self, driver: &mut Driver, report: &mut Value) -> Result<Vec<Value>> {
        let control = driver.control().context("companion_required")?.clone();
        control.start_session(matches!(self.planner, Planner::Model | Planner::Gemini));
        let Some(live) = driver.live.as_ref().filter(|_| self.screen) else {
            return self.interact(driver, report, &control).await;
        };
        let feed = live.subscribe();
        let mut observations = json!({"windows":[],"replays":[]});
        let result = crate::observe::monitor(
            feed,
            &control,
            self.task,
            matches!(self.planner, Planner::Gemini),
            &mut observations,
            self.interact(driver, report, &control),
        )
        .await;
        report["replays"] = observations["replays"].take();
        report["sessionWindows"] = observations["windows"].take();
        let (readings, needs_review) = result?;
        if needs_review && report["status"] == "pass" {
            report["status"] = json!("review");
            report["reason"] = json!("session_visual_review");
        }
        Ok(readings)
    }

    async fn interact(
        &self,
        driver: &mut Driver,
        report: &mut Value,
        control: &Control,
    ) -> Result<Vec<Value>> {
        let mut main = Progress::default();
        let mut temporary: Option<(String, Progress)> = None;
        loop {
            let result = if let Some((goal, progress)) = temporary.as_mut() {
                let task = Task {
                    app: self.app,
                    task: goal,
                    planner: self.planner,
                    expect: None,
                    screen: self.screen,
                    open: false,
                    checks: None,
                    evidence: self.evidence,
                };
                task.advance(driver, report, progress).await
            } else {
                self.advance(driver, report, &mut main).await
            };
            let result = match result {
                Ok(()) if report["status"] != "pass" => return Ok(main.readings),
                Ok(()) if temporary.is_some() => {
                    // 临时操作的读取值和决策历史不计入主任务，继续前必须重新取树。
                    let (_, completed) = temporary.take().unwrap();
                    control.complete_temporary(&completed.readings);
                    report["status"] = json!("running");
                    report["completedTemporary"] =
                        json!(report["completedTemporary"].as_u64().unwrap_or(0) + 1);
                    driver.progress(report)?;
                    continue;
                }
                Ok(()) => control.finish().await,
                Err(e) => Err(e),
            };
            let Err(e) = result else {
                return Ok(main.readings);
            };
            let cause = e.downcast::<Interrupt>()?;
            if let Some(step) = report["steps"].as_array_mut().and_then(|v| v.last_mut())
                && step["status"] == "running"
            {
                // 已完成派发的动作先等回执和检查结束，再在下一步响应插话。
                step["status"] = json!("stopped");
                step["reason"] = json!("session_interrupted");
            }
            if let Interrupt::Temporary(goal) = cause {
                report["interventions"] = json!(report["interventions"].as_u64().unwrap_or(0) + 1);
                let context = json!({"goal":self.task,"completed":main.history});
                temporary = Some((
                    goal,
                    Progress {
                        parent: Some(context),
                        ..Default::default()
                    },
                ));
            }
            report["status"] = json!("running");
            driver.progress(report)?;
        }
    }
}
