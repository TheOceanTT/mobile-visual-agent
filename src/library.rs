use crate::{
    driver::{Driver, text},
    planner::Planner,
    report::{error, reason},
    scenario::{Scenario, ScenarioRun, run_case},
    task,
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::time::timeout;

pub(crate) async fn run() -> Result<u8> {
    let mut d = Driver::library();
    let v = d.receive().await?;
    d.batch = v["batch"] == true;
    d.monitor = v["monitor"] == true;
    let mut report = json!({"status":"running","steps":[]});
    let result = timeout(Duration::from_secs(120), async {
        let planner = if v["callback"] == true {
            Planner::Callback
        } else {
            Planner::Local
        };
        if v["case"] != Value::Null {
            let s = Scenario::parse(v["case"].clone())?;
            run_case(
                &s,
                ScenarioRun {
                    app: &s.app,
                    driver: &mut d,
                    planner,
                    video: v["video"] == true,
                    evidence: v["evidenceDir"].as_str().map(Path::new),
                },
                &mut report,
            )
            .await?;
            Ok(vec![])
        } else {
            let input = &v["input"];
            task::Task {
                checks: None,
                evidence: None,
                app: text(input, "app"),
                task: text(input, "task"),
                expect: input["expect"].as_str(),
                planner,
                screen: v["sendScreen"] == true,
                open: v["open"] == true,
            }
            .run(&mut d, &mut report)
            .await
        }
    })
    .await
    .context("run_timeout")
    .and_then(|r| r);
    if let Err(e) = &result {
        error(&mut report, e)
    }
    d.send(json!({"op":"finish","report":report,"readings":result.as_ref().ok(),"error":result.as_ref().err().map(reason)})).await?;
    Ok(0)
}
