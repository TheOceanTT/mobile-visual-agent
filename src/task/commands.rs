use super::{Condition, Page, field, key};
use crate::{action::Action, driver::text};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

pub(super) struct Local<'a> {
    argument: Option<&'a str>,
    watch: Option<Value>,
    action: &'static str,
    label: &'a str,
}
impl Local<'_> {
    pub(super) fn matches_action(&self, action: &str, label: &str) -> bool {
        self.watch.is_none()
            && self.label == label
            && (self.action == action
                || self.action == "whenVisible"
                    && matches!(
                        (self.argument, action),
                        (Some("点击"), "tap") | (Some("长按"), "longPress")
                    ))
    }

    pub fn condition(&self, task: &str) -> Result<Option<Condition>> {
        if self.action != "whenVisible" {
            return Ok(None);
        }
        let action = if self.argument == Some("点击") {
            "tap"
        } else {
            "longPress"
        };
        Condition::parse(
            json!({"label":self.label,"action":action,"timeoutMs":5000}),
            task,
        )
        .map(Some)
    }
}

pub fn validate_commands(task: &str) -> Result<()> {
    ensure!(parse(task)?.len() < 16, "step_limit");
    Ok(())
}

pub(super) fn parse(task: &str) -> Result<Vec<Local<'_>>> {
    let mut steps: Vec<Local> = vec![];
    for raw in clauses(task) {
        let mut clause = raw.trim();
        while let Some(t) = ["请", "帮我", "然后", "接着", "再", "最后", "并"]
            .iter()
            .find_map(|p| clause.strip_prefix(p))
        {
            clause = t.trim();
        }
        if matches!(
            clause,
            "返回" | "返回上一级" | "返回上一页" | "返回两次" | "返回2次"
        ) {
            for _ in 0..if clause.ends_with('次') { 2 } else { 1 } {
                steps.push(Local {
                    action: "back",
                    label: "",
                    argument: None,
                    watch: None,
                });
            }
            continue;
        }
        if let Some((label, verb)) = clause
            .strip_prefix("等待「")
            .and_then(|s| s.split_once("」出现后"))
        {
            ensure!(
                matches!(verb, "点击" | "长按") && !label.is_empty(),
                "invalid_condition"
            );
            steps.push(Local {
                action: "whenVisible",
                label,
                argument: Some(verb),
                watch: None,
            });
            continue;
        }
        if let Some(spec) = clause.strip_prefix("观察") {
            let last = steps.last_mut().context("invalid_watch")?;
            ensure!(
                last.watch.is_none()
                    && matches!(
                        last.action,
                        "tap" | "longPress" | "scroll" | "swipe" | "type"
                    ),
                "invalid_watch"
            );
            let (target, mut w) = if let Some(t) = spec.strip_suffix("变化") {
                (t, json!({}))
            } else if let Some(t) = spec.strip_suffix("恢复") {
                (t, json!({"expect":"restored"}))
            } else if let Some((t, v)) = spec.split_once("变为") {
                (t, json!({"text":v.trim_matches(['「','」'])}))
            } else {
                bail!("invalid_watch")
            };
            ensure!(!target.trim().is_empty(), "invalid_watch");
            w["name"] = json!(target.trim());
            last.watch = Some(w);
            continue;
        }
        if let Some((name, content)) = clause
            .strip_prefix('在')
            .and_then(|s| s.split_once("输入「"))
        {
            let content = content.strip_suffix('」').context("invalid_input")?;
            ensure!(!name.trim().is_empty(), "empty_label");
            Action::Type { text: content }.validate()?;
            steps.push(Local {
                action: "type",
                label: name.trim(),
                argument: Some(content),
                watch: None,
            });
            continue;
        }
        if let Some((prefix, dir)) = [
            ("向上", "up"),
            ("向下", "down"),
            ("向左", "left"),
            ("向右", "right"),
        ]
        .into_iter()
        .find(|(p, _)| clause.starts_with(p))
        {
            let rest = &clause[prefix.len()..];
            let (action, name) = if let Some(t) = rest.strip_prefix("滑动") {
                ("swipe", t)
            } else {
                (
                    "scroll",
                    rest.strip_prefix("滚动")
                        .context("unsupported_local_command")?,
                )
            };
            ensure!(!name.trim().is_empty(), "empty_label");
            steps.push(Local {
                action,
                label: name.trim(),
                argument: Some(dir),
                watch: None,
            });
            continue;
        }
        let (verb, name) = [
            "长按",
            "点击",
            "点按",
            "打开",
            "进入",
            "切到",
            "切换到",
            "选择",
            "读取",
            "读出",
            "查看",
            "确认",
            "检查",
            "验证",
        ]
        .into_iter()
        .find_map(|v| clause.strip_prefix(v).map(|s| (v, s)))
        .context("unsupported_local_command")?;
        let label = name.trim().trim_matches(['「', '」', '“', '”', '"']);
        ensure!(!label.is_empty(), "empty_label");
        let action = match verb {
            "确认" | "检查" | "验证" => "assert",
            "读取" | "读出" | "查看" => "read",
            "长按" => "longPress",
            _ => "tap",
        };
        steps.push(Local {
            action,
            label,
            argument: None,
            watch: None,
        });
    }
    Ok(steps)
}
fn ordinal(label: &str) -> Result<(Option<usize>, &str)> {
    Ok(
        if let Some((index, name)) = label
            .strip_prefix('第')
            .and_then(|s| s.split_once(['条', '个', '项']))
        {
            let n = match index {
                "一" => 1,
                "二" => 2,
                "三" => 3,
                _ => index.parse::<usize>().context("invalid_selector")?,
            };
            ensure!(n > 0, "invalid_selector");
            (Some(n), name)
        } else {
            (None, label)
        },
    )
}
pub(super) fn local(cmd: Option<&Local>, page: &Page) -> Result<Value> {
    let items = &page.items;
    let Some(c) = cmd else {
        return Ok(json!({"action":"done","ref":1}));
    };
    let tap = matches!(c.action, "back" | "tap");
    let (scope, label) = if let Some((name, child)) = c.label.split_once("内的") {
        let mut parents = items
            .iter()
            .zip(&page.nodes)
            .filter(|(v, _)| v["label"] == name || v["id"] == name);
        let (container, parent) = parents.next().context("target_not_found")?;
        ensure!(parents.next().is_none(), "ambiguous_selector");
        (parent.frame.map(|r| (r, &container["ref"])), child)
    } else {
        (None, c.label)
    };
    let (nth, label) = ordinal(label)?;
    let contains = label
        .strip_prefix("包含")
        .map(|s| s.trim_matches(['「', '」']));
    ensure!(
        !contains.unwrap_or(label).is_empty() || c.action == "back",
        "empty_label"
    );
    let mut targets: Vec<_> = items
        .iter()
        .filter(|v| {
            if let Some((parent, container)) = scope {
                let i = v["ref"].as_u64().unwrap() as usize - 1;
                if &v["ref"] == container
                    || !page.nodes[i].frame.is_some_and(|r| parent.contains(r))
                {
                    return false;
                }
            }
            if c.action == "back" {
                v["back"] == true
            } else {
                contains.map_or_else(
                    || v["label"] == label || v["id"] == label,
                    |s| text(v, "label").contains(s),
                )
            }
        })
        .collect();
    if c.action == "read" && scope.is_none() && contains.is_none() && nth.is_none() {
        let rows: Vec<_> = items
            .iter()
            .filter(|v| {
                let (k, val) = field(text(v, "label"));
                key(k) == key(c.label) && (!val.is_empty() || v["hasValue"] == true)
            })
            .collect();
        if !rows.is_empty() {
            targets = rows;
        }
    }
    if matches!(c.action, "read" | "assert") && targets.iter().any(|v| v["hasValue"] == true) {
        targets.retain(|v| v["hasValue"] == true);
    }
    if tap
        || matches!(c.action, "read" | "assert")
            && targets.len() > 1
            && targets.iter().any(|v| v["tappable"] == true)
    {
        targets.retain(|v| v["tappable"] == true);
    }
    if let Some(n) = nth {
        targets = targets.into_iter().skip(n - 1).take(1).collect();
    }
    ensure!(!targets.is_empty(), "target_not_found");
    ensure!(targets.len() == 1, "ambiguous_selector");
    let mut decision = json!({"action":if tap{"tap"}else{c.action},"ref":targets[0]["ref"]});
    if let Some(arg) = c.argument {
        decision[if c.action == "type" {
            "text"
        } else {
            "direction"
        }] = json!(arg);
    }
    if let Some(mut w) = c.watch.clone() {
        let (nth, name) = ordinal(text(&w, "name"))?;
        let mut refs = items
            .iter()
            .filter(|v| v["id"] == name || v["label"] == name);
        let target = refs
            .nth(nth.unwrap_or(1) - 1)
            .context("watch_target_missing")?;
        ensure!(nth.is_some() || refs.next().is_none(), "ambiguous_selector");
        if let Some(n) = nth {
            w["nth"] = json!(n);
        }
        w.as_object_mut().unwrap().remove("name");
        w["ref"] = target["ref"].clone();
        decision["watch"] = w;
    }
    Ok(decision)
}

pub(super) fn clauses(task: &str) -> impl Iterator<Item = &str> {
    let mut quoted = false;
    task.trim()
        .trim_end_matches(['。', '！'])
        .split(move |c: char| {
            match c {
                '「' => quoted = true,
                '」' => quoted = false,
                _ => {}
            }
            !quoted && matches!(c, '，' | ',' | '；' | ';' | '。' | '\n')
        })
}
