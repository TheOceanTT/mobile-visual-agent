mod google;
mod inference;
mod intent;
mod marks;
pub(crate) mod plan;
mod runtime;
use inference::Engine;
pub use inference::Provider;
mod target;

use crate::{
    Options,
    action::{Action, Direction},
    companion::Companion,
    driver::Driver,
    live::Live,
    report,
    visual::Rect,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};
use target::{Patch, Template, validate_rect};
use tokio::time::Instant;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Gesture {
    Tap,
    LongPress,
    SwipeUp,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    ScrollUp,
    ScrollDown,
}

impl Gesture {
    fn operation(self) -> Action<'static> {
        match self {
            Self::Tap => Action::Tap,
            Self::LongPress => Action::LongPress,
            Self::SwipeUp => Action::Swipe {
                direction: Direction::Up,
            },
            Self::SwipeDown => Action::Swipe {
                direction: Direction::Down,
            },
            Self::SwipeLeft => Action::Swipe {
                direction: Direction::Left,
            },
            Self::SwipeRight => Action::Swipe {
                direction: Direction::Right,
            },
            Self::ScrollUp => Action::Scroll {
                direction: Direction::Up,
            },
            Self::ScrollDown => Action::Scroll {
                direction: Direction::Down,
            },
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    version: u8,
    app: String,
    platform: String,
    viewport: (u32, u32),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    geometry: Option<crate::native::GeometrySnapshot>,
    steps: Vec<Step>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Step {
    gesture: Gesture,
    target: Patch,
    proof: Patch,
}

pub fn validate(o: &Options, background: bool) -> Result<()> {
    ensure!(o.allow_actions, "action_permission_required");
    ensure!(
        !background
            && o.live
            && o.mode == "hybrid"
            && o.case.is_none()
            && o.panel.is_none()
            && o.stream_url.is_none()
            && !o.open
            && !o.video
            && !o.allow_ui
            && !o.allow_crops
            && !o.labels
            && o.file.is_none()
            && o.planner.is_none()
            && o.expect.is_none()
            && !o.evidence
            && (o.natural && o.allow_screen && o.task.is_some() && o.visual_case.is_none()
                || !o.natural && !o.allow_screen && o.task.is_none() && o.visual_case.is_some()),
        "invalid_vision_options"
    );
    let app = o.app.as_deref().context("visual_app_required")?;
    ensure!(
        regex::Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.-]+$")?.is_match(app),
        "invalid_app"
    );
    if let Some(task) = &o.task {
        validate_goal(task)?;
    }
    Ok(())
}

pub(crate) fn validate_goal(task: &str) -> Result<()> {
    ensure!(
        !task.trim().is_empty() && task.len() <= 2048,
        "invalid_task"
    );
    ensure!(!intent::forbidden(task), "forbidden_target");
    intent::actions(task)?;
    Ok(())
}

pub async fn foreground(d: &Driver, app: &str) -> Result<()> {
    if let Some(n) = &d.native {
        return n.foreground().await;
    }
    let value = d.call("visualForeground", Value::Null).await?;
    ensure!(value["alertVisible"] != true, "unexpected_alert");
    ensure!(value["bundleId"] == app, "wrong_foreground");
    Ok(())
}

pub async fn run(o: &Options, d: &mut Driver, dir: &Path, report: &mut Value) -> Result<()> {
    let platform = report["capabilities"]["platform"]
        .as_str()
        .context("unsupported_device")?
        .to_owned();
    ensure!(
        matches!(platform.as_str(), "ios" | "android"),
        "unsupported_device"
    );
    let app = o.app.as_deref().context("visual_app_required")?;
    let local = if let Some(path) = &o.visual_case {
        let case: Case = serde_json::from_slice(&fs::read(path).context("file_read_failed")?)
            .context("invalid_visual_case")?;
        ensure!(
            case.version == if d.native.is_some() { 2 } else { 1 }
                && case.geometry.is_some() == d.native.is_some()
                && case.app == app
                && case.platform == platform
                && (1..=16).contains(&case.steps.len()),
            "visual_case_mismatch"
        );
        Some(case)
    } else {
        None
    };
    report["vision"] = json!({"local":local.is_some(),"modelTurns":0});
    let start = Instant::now();
    let native = d.native.is_some();
    report["vision"]["provider"] = if local.is_some() {
        json!("offline")
    } else {
        json!(o.provider)
    };
    let open = async {
        if local.is_some() {
            return Ok(None);
        }
        Ok::<_, anyhow::Error>(Some(Engine::open(o.provider, native).await?))
    };
    let stream = async {
        if let Some(n) = &mut d.native {
            return n.stream().await;
        }
        foreground(d, app).await?;
        let url = d.call("streamUrl", Value::Null).await?;
        Live::start(
            url.as_str().context("invalid_stream_url")?,
            false,
            platform == "android",
        )
        .await
    };
    let (mut stream, mut session) = tokio::try_join!(stream, open)?;
    if let Some(n) = &d.native {
        report["vision"]["geometry"] = json!(n.geometry());
    }
    report["vision"]["setupMs"] = json!(start.elapsed().as_millis());
    if o.companion {
        let companion = Companion::start(stream.gate.clone(), dir, true).await?;
        companion.control.vision(native && local.is_none());
        stream.companion = Some(companion);
    }
    d.live = Some(stream);
    if let Some(c) = d.control() {
        c.wait().await?;
    }
    let live = d.live.as_ref().unwrap();
    let image = live.subscribe().latest()?;
    let viewport = image.pixels.dimensions();
    let mut rt = runtime::Runtime {
        d,
        live,
        app,
        generation: d.control().map_or(0, |c| c.generation()),
    };
    let result = if let Some(case) = local {
        ensure!(
            case.viewport == viewport
                && case
                    .geometry
                    .is_none_or(|g| d.native.as_ref().and_then(|n| n.geometry()) == Some(g)),
            "visual_case_mismatch"
        );
        let steps = case
            .steps
            .iter()
            .map(|s| {
                validate_rect(s.target.rect, &image.pixels)?;
                validate_rect(s.proof.rect, &image.pixels)?;
                Ok((
                    s.gesture,
                    std::sync::Arc::new(s.target.load(&image.pixels)?),
                    s.proof.load(&image.pixels)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        rt.replay(steps, report).await.map(|()| vec![])
    } else {
        let mut goal = o.task.clone().unwrap();
        loop {
            let outcome = rt
                .explore(
                    session.as_mut().unwrap(),
                    &goal,
                    report,
                    (o.save_visual_case || o.companion) && report["vision"]["redirects"].is_null(),
                )
                .await;
            let Some(new) = outcome
                .as_ref()
                .err()
                .and_then(|e| e.downcast_ref::<crate::companion::Redirect>())
            else {
                break outcome;
            };
            goal = new.0.clone();
            if let Some(step) = report["steps"]
                .as_array_mut()
                .and_then(|steps| steps.last_mut())
                && step["status"] == "running"
            {
                step["status"] = json!("stopped");
                step["reason"] = json!("operator_redirect");
            }
            report["vision"]["redirects"] =
                json!(report["vision"]["redirects"].as_u64().unwrap_or(0) + 1);
            let control = d.control().context("companion_disconnected")?;
            control.show("checking", "", None, None);
            rt.generation = control.generation();
            // 被取消的推理可能仍有回复在途。新任务从当前屏幕和独立会话开始。
            drop(session.take());
            session = Some(Engine::open(o.provider, native).await?);
        }
    };
    let steps = match result {
        Ok(s) => s,
        Err(e) => {
            let reason = report::reason(&e);
            let status = match reason.as_str() {
                "visual_mismatch" | "visual_assertion_failed" => "fail",
                "visual_incomplete"
                | "visual_label_mismatch"
                | "invalid_mark"
                | "stale_target"
                | "stale_proof"
                | "visual_ambiguous"
                | "visual_low_contrast"
                | "visual_uncertain"
                | "visual_interrupted"
                | "visual_missing"
                | "visual_no_change"
                | "visual_expired"
                | "visual_step_limit" => "review",
                _ => return Err(e),
            };
            report["status"] = json!(status);
            report["reason"] = json!(reason);
            if let Some(step) = report["steps"].as_array_mut().and_then(|a| a.last_mut())
                && step["status"] == "running"
            {
                step["status"] = json!(status);
                step["reason"] = json!(reason);
            }
            return Ok(());
        }
    };
    if let Some(session) = session {
        report["vision"]["session"] = session.finish().await?;
    }
    if !report["vision"]["redirects"].is_null() {
        report["status"] = json!("review");
        report["reason"] = json!("operator_redirect");
        return Ok(());
    }
    let mut save = o.save_visual_case;
    if let Some(c) = d.control() {
        if !steps.is_empty() && !save {
            save = c.confirm_save().await?;
        }
        c.finish().await?;
    }
    if save {
        let case = Case {
            version: if native { 2 } else { 1 },
            app: app.to_owned(),
            platform,
            viewport,
            geometry: d.native.as_ref().and_then(|n| n.geometry()),
            steps,
        };
        let mut file = fs::File::create_new(dir.join("visual-case.json"))?;
        serde_json::to_writer(&mut file, &case)?;
        report["visualCaseSaved"] = json!(true);
    }
    report["status"] = json!("pass");
    Ok(())
}
