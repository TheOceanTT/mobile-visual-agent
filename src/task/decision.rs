use crate::{
    action::{
        Action,
        tracking::{Change, Tracking},
    },
    driver::{SENSITIVE, text},
    selector::Selector,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchRef {
    #[serde(rename = "ref")]
    reference: usize,
    nth: Option<usize>,
    #[serde(default)]
    expect: Change,
    text: Option<String>,
}
pub(super) struct Decision<'a> {
    pub index: Option<usize>,
    pub operation: Option<Action<'a>>,
    pub watch: Option<Tracking>,
}
pub(super) fn validate<'a>(v: &'a Value, items: &[Value], task: &str) -> Result<Decision<'a>> {
    let n = v.as_object().context("invalid_decision")?.len();
    let action = v["action"].as_str().context("invalid_decision")?;
    if matches!(action, "stop" | "wait") && n == 1 {
        return Ok(Decision {
            index: None,
            operation: None,
            watch: None,
        });
    }
    let i = v["ref"]
        .as_u64()
        .filter(|&i| i > 0 && i <= items.len() as u64)
        .context("invalid_decision")? as usize
        - 1;
    let node = &items[i];
    let op = match action {
        "tap" => {
            ensure!(node["tappable"] == true, "forbidden_target");
            Some(Action::Tap)
        }
        "longPress" | "swipe" | "scroll" => {
            ensure!(node["gesturable"] == true, "forbidden_target");
            Some(if action == "longPress" {
                Action::LongPress
            } else {
                let direction =
                    serde_json::from_value(v["direction"].clone()).context("invalid_decision")?;
                if action == "scroll" {
                    Action::Scroll { direction }
                } else {
                    Action::Swipe { direction }
                }
            })
        }
        "type" => {
            let content = v["text"].as_str().context("invalid_decision")?;
            ensure!(
                node["editable"] == true && node["tappable"] == true && node["focused"] == true,
                "input_not_focused"
            );
            ensure!(
                !SENSITIVE.is_match(task)
                    && !content.contains(['「', '」'])
                    && task.contains(&format!("输入「{content}」")),
                "input_not_authorized"
            );
            let op = Action::Type { text: content };
            op.validate()?;
            Some(op)
        }
        "read" | "done" | "assert" => {
            ensure!(
                action != "read" || node["editable"] != true,
                "forbidden_target"
            );
            None
        }
        _ => bail!("invalid_decision"),
    };
    let watch = if let Some(value) = v.get("watch") {
        ensure!(op.is_some(), "invalid_decision");
        let w: WatchRef = serde_json::from_value(value.clone()).context("invalid_watch")?;
        let item = items
            .get(w.reference.checked_sub(1).context("invalid_watch")?)
            .context("invalid_watch")?;
        ensure!(item["editable"] != true, "forbidden_target");
        let mut target = Selector::default();
        if text(item, "id").is_empty() {
            target.label = Some(text(item, "label").into())
        } else {
            target.id = Some(text(item, "id").into())
        }
        if let Some(n) = w.nth {
            let key = if target.id.is_some() { "id" } else { "label" };
            let position = items[..w.reference]
                .iter()
                .filter(|other| other[key] == item[key])
                .count();
            ensure!(n == position, "invalid_watch");
            target.nth = Some(n);
        }
        Some(Tracking {
            target,
            expect: w.expect,
            text: w.text,
        })
    } else {
        None
    };
    ensure!(
        n == 2
            + usize::from(watch.is_some())
            + usize::from(matches!(action, "type" | "swipe" | "scroll")),
        "invalid_decision"
    );
    Ok(Decision {
        index: Some(i),
        operation: op,
        watch,
    })
}
