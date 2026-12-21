mod commands;
mod decision;
use crate::{
    action::{
        Action, Execution,
        tracking::{Baselines, Tracked, Tracking},
    },
    driver::{Driver, Node, text},
    planner::{Planner, Proposal, decide},
    suite::{Checks, Visual},
    visual::{Additional, Watch, WatchMode, decode, hash, png},
};
use anyhow::{Context, Result, bail, ensure};
pub use commands::validate_commands;
use commands::{local, parse};
use decision::validate;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio::time::{Duration, Instant, sleep};

static RISK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)删除|抹掉|重置|移除|付款|购买|支付|订阅|发送|发布|提交|安装|授予|允许|退出登录|注销|确认订单|呼叫|转账|共享|分享|delete|erase|reset|remove|purchase|pay|subscribe|send|post|submit|install|allow|sign.?out|transfer|share|call").unwrap()
});
static HIDDEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i)keyboard|text.?field|secure|application").unwrap());
static TOGGLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i)switch|toggle|checkbox").unwrap());

#[derive(Default)]
struct Page {
    nodes: Vec<Node>,
    items: Vec<Value>,
}
impl Page {
    fn same_layout(&self, other: &Self) -> bool {
        self.items == other.items
            && self
                .nodes
                .iter()
                .zip(&other.nodes)
                .all(|(left, right)| left.frame == right.frame)
    }
}
fn value(n: &Node) -> String {
    match n.get("value") {
        Value::Null => String::new(),
        Value::String(s) => s.trim().to_owned(),
        v => v.to_string(),
    }
}
async fn page(driver: &mut Driver, app: &str) -> Result<Page> {
    let mut p = Page::default();
    for n in driver.nodes(app).await? {
        let input = n.input();
        let label = if input { "" } else { n.label("label") };
        let id = n.label("identifier");
        let kind = n.label("kind");
        let role = n.label("role");
        let name = format!("{label} {id}");
        if name.trim().is_empty()
            || ["hidden", "covered", "password"]
                .iter()
                .any(|k| n.get(k) == true)
            || n.sensitive()
            || n.get("editable") == true && !input
            || !input && HIDDEN.is_match(kind)
            || !n.frame.is_some_and(|r| r.valid())
        {
            continue;
        }
        let back = matches!(
            id.to_ascii_lowercase().as_str(),
            "backbutton" | "back" | "返回" | "上一级"
        ) || matches!(
            label.to_ascii_lowercase().as_str(),
            "back" | "返回" | "上一级"
        );
        let button = kind.to_ascii_lowercase().contains("button")
            || [kind, role].iter().any(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "button" | "tab" | "menuitem"
                )
            });
        // Argent 不透传 Android 的 clickable，列表行可能由文字所在的父容器响应点击。
        let android_text = kind == "android.widget.TextView"
            && role == "StaticText"
            && !label.is_empty()
            && n.get("heading") != true;
        let safe = n.usable()
            && !n.fields.contains_key("checked")
            && !TOGGLE.is_match(&format!("{kind} {role}"))
            && !RISK.is_match(&name);
        let tappable = safe && (button || back || android_text || input);
        p.items.push(json!({
            "ref": p.items.len() + 1, "label": label, "id": id, "kind": kind,
            "selected": n.get("selected") == true, "hasValue": !input && !value(&n).is_empty(),
            "gesturable":safe && !input, "editable":input, "focused":input && n.get("focused")==true,
            "back": back, "tappable": tappable
        }));
        p.nodes.push(n);
    }
    Ok(p)
}
pub async fn baseline(d: &mut Driver, app: &str) -> Result<Vec<Value>> {
    let items = page(d, app).await?.items;
    ensure!(!items.is_empty(), "no_visible_nodes");
    Ok(items)
}

struct Snapshot {
    page: Page,
    bytes: Option<Vec<u8>>,
    image: std::sync::Arc<image::RgbaImage>,
}
async fn observe(driver: &mut Driver, app: &str, arm: bool) -> Result<Snapshot> {
    let before = page(driver, app).await?;
    let (bytes, image) = if driver.live.is_some() {
        let regions = arm.then(|| {
            before
                .nodes
                .iter()
                .zip(&before.items)
                .filter(|(_, item)| item["tappable"] == true || item["gesturable"] == true)
                .filter_map(|(n, _)| n.frame)
                .collect()
        });
        (None, driver.image(regions).await?)
    } else {
        let bytes = driver.capture().await?;
        let img = std::sync::Arc::new(decode(&bytes)?);
        (Some(bytes), img)
    };
    let page = page(driver, app).await?;
    ensure!(before.items == page.items, "unstable_page");
    ensure!(!page.items.is_empty(), "no_visible_nodes");
    Ok(Snapshot { page, image, bytes })
}
impl Snapshot {
    async fn fresh(&self, driver: &mut Driver, app: &str, index: usize) -> Result<Self> {
        let now = observe(driver, app, false).await?;
        ensure!(self.page.items == now.page.items, "stale_target");
        let old = &self.page.nodes[index];
        let new = &now.page.nodes[index];
        let rect = old.frame.unwrap();
        ensure!(
            old.frame == new.frame
                && value(old) == value(new)
                && if driver.live.is_some() {
                    !rect.changed(&self.image, &now.image)?
                } else {
                    rect.crop(&self.image)? == rect.crop(&now.image)?
                },
            "stale_target"
        );
        Ok(now)
    }
}

fn field(s: &str) -> (&str, &str) {
    if let Some((k, v)) = s.split_once(['、', '：', ':'])
        && !v.trim().is_empty()
        && !k.is_empty()
    {
        (k.trim(), v.trim())
    } else {
        (s, "")
    }
}
fn key(s: &str) -> String {
    s.split_whitespace().collect::<String>().to_lowercase()
}

pub struct Task<'a> {
    pub app: &'a str,
    pub task: &'a str,
    pub expect: Option<&'a str>,
    pub planner: Planner,
    pub screen: bool,
    pub open: bool,
    pub checks: Option<Checks<'a>>,
    pub evidence: Option<&'a std::path::Path>,
}
impl Task<'_> {
    async fn choose(
        &self,
        d: &mut Driver,
        s: &Snapshot,
        history: &[Value],
        step: &mut Value,
    ) -> Result<Value> {
        let proposal = Proposal {
            input: json!({"task":self.task,"history":history,"nodes":s.page.items}),
            image: if self.screen {
                Some(match &s.bytes {
                    Some(bytes) => bytes.clone(),
                    None => png(&s.image)?,
                })
            } else {
                None
            },
            instruction: None,
            turn: history.len() + 1,
        };
        let mut changed = vec![false; s.page.items.len()];
        let mut hashes = vec![None; changed.len()];
        let start = d.live.as_ref().map(|l| l.seq());
        let result = decide(
            d,
            &self.planner,
            proposal,
            |bytes| {
                let img = decode(bytes)?;
                step["monitored"] = json!(step["monitored"].as_u64().unwrap() + 1);
                for (i, node) in s.page.nodes.iter().enumerate() {
                    if changed[i]
                        || s.page.items[i]["tappable"] != true
                            && s.page.items[i]["gesturable"] != true
                    {
                        continue;
                    }
                    let r = node.frame.unwrap();
                    if hashes[i].is_none() {
                        hashes[i] = Some(hash(&r.crop(&s.image)?));
                    }
                    // 只要出现过不同画面，目标复原也不能继续派发旧动作。
                    changed[i] = hashes[i].as_ref().unwrap() != &hash(&r.crop(&img)?);
                }
                Ok(())
            },
            |_| Ok(()),
            self.app,
        )
        .await;
        if let (Some(start), Some(live)) = (start, &d.live) {
            step["monitored"] = json!(live.seq().saturating_sub(start));
        }
        let v = result?;
        if matches!(
            text(&v, "action"),
            "tap" | "longPress" | "swipe" | "scroll" | "type"
        ) && let Some(i) = v["ref"].as_u64().and_then(|r| r.checked_sub(1))
            && changed.get(i as usize) == Some(&true)
        {
            bail!("stale_target")
        }
        Ok(v)
    }
    async fn perform(
        &self,
        mut exec: Execution<'_>,
        s: &Snapshot,
        tracking: Option<&Tracking>,
        bases: &mut Baselines,
    ) -> Result<()> {
        let visual = self.checks.and_then(|c| c.visual);
        if let Some(spec) = tracking {
            let rect = exec.current.frame.context("invalid_bounds")?;
            let additional = match visual {
                Some(Visual::White) => Some(Additional::White(rect)),
                Some(Visual::Reversion) => Some(Additional::Reversion(rect, rect.crop(&s.image)?)),
                _ => None,
            };
            Tracked {
                spec,
                app: self.app,
            }
            .run(
                &mut exec,
                bases,
                &s.image,
                &s.page.nodes,
                additional,
                &mut |_| Ok(()),
            )
            .await?;
            return Ok(());
        }
        let node = exec.current;
        if matches!(visual, Some(Visual::Reversion | Visual::White)) {
            let rect = node.frame.context("invalid_bounds")?;
            let before = rect.crop(&s.image)?;
            let mode = if matches!(visual, Some(Visual::White)) {
                WatchMode::White
            } else {
                WatchMode::Reversion
            };
            let mut watch = Watch::new(&before, rect, mode);
            exec.dispatch(Some(&mut watch), None, &mut |_| Ok(()))
                .await?;
            let after = exec.driver.image(None).await?;
            let step = &mut exec.step;
            step["process"] = watch.finish(&rect.crop(&after)?)?;
            step["process"]["source"] = json!(visual);
            if let Some(dir) = self.checks.and_then(|c| c.evidence)
                && step["process"]["firstDifference"].is_u64()
            {
                let name = format!("failure-{}.png", step["index"]);
                std::fs::write(dir.join(&name), watch.failure_crop(&step["process"])?)?;
                step["evidence"] = json!(name);
            }
        } else {
            exec.dispatch(None, None, &mut |_| Ok(())).await?;
        }
        if matches!(exec.action, Action::Type { .. }) {
            exec.driver.nodes(self.app).await?;
            return Ok(());
        }
        let d = exec.driver;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            sleep(Duration::from_millis(200)).await;
            let after = page(d, self.app).await?;
            let changed = if matches!(exec.action, Action::Swipe { .. } | Action::Scroll { .. }) {
                !after.same_layout(&s.page)
            } else {
                after.items != s.page.items
            };
            if !after.items.is_empty() && changed {
                sleep(Duration::from_millis(300)).await;
                if page(d, self.app).await?.same_layout(&after) {
                    return Ok(());
                }
            }
        }
        bail!("change_unconfirmed")
    }
    pub async fn run(&self, d: &mut Driver, report: &mut Value) -> Result<Vec<Value>> {
        ensure!(
            Regex::new(r"^[a-zA-Z0-9_][a-zA-Z0-9._-]+$")?.is_match(self.app)
                && !self.task.trim().is_empty()
                && self.expect.is_none_or(|e| !e.trim().is_empty()),
            "invalid_task"
        );
        let cmds = if matches!(self.planner, Planner::Local) {
            Some(parse(self.task)?)
        } else {
            None
        };
        let mut history: Vec<Value> = vec![];
        let mut bases = Baselines::default();
        let mut review = None;
        let mut readings = vec![];
        if self.open {
            d.checkpoint().await?;
            d.call("open", json!(self.app)).await?;
        }
        while history.len() < 16 {
            if let Some(c) = d.control() {
                c.show("locating", "", None, None);
                c.wait().await?;
            }
            let step = crate::report::begin_step(report);
            let s = observe(d, self.app, true).await?;
            let items = &s.page.items;
            let decision = if let Some(cmds) = &cmds {
                local(cmds.get(history.len()), &s.page)?
            } else {
                if let Some(c) = d.control() {
                    c.phase("planning");
                }
                self.choose(d, &s, &history, step).await?
            };
            let validated = validate(&decision, items, self.task)?;
            let action = text(&decision, "action");
            step["action"] = json!(action);
            d.checkpoint().await?;
            if action == "stop" {
                bail!("planner_stopped")
            }
            if let Some(i) = validated.index {
                step["ref"] = json!(i + 1);
                if action == "done" {
                    ensure!(
                        history.iter().any(|h| h["action"] != "wait"),
                        "no_task_progress"
                    );
                }
                if let Some(c) = d.control() {
                    if validated.operation.is_some() {
                        c.preview(action, s.page.nodes[i].frame).await?;
                    } else {
                        c.show("checking", action, s.page.nodes[i].frame, None);
                        c.wait().await?;
                    }
                }
                let fresh = s.fresh(d, self.app, i).await?;
                let node = &fresh.page.nodes[i];
                let item = &items[i];
                match action {
                    "done" => {
                        let ok = self.expect.is_none_or(|e| {
                            items.iter().any(|v| {
                                let matches = v["label"] == e
                                    || v["id"] == e
                                    || self.checks.is_some() && field(text(v, "label")).0 == e;
                                matches
                                    && (!self.checks.is_some_and(|c| c.selected)
                                        || v["selected"] == true)
                            })
                        });
                        step["status"] = json!(if ok { "pass" } else { "fail" });
                        report["status"] = step["status"].clone();
                        if ok && let Some(reason) = review {
                            report["status"] = json!("review");
                            report["reason"] = reason;
                        }
                        if !ok {
                            report["reason"] = json!("expected_result_missing");
                        }
                        return Ok(readings);
                    }
                    "read" => {
                        let (label, val) = field(text(item, "label"));
                        let mut result = value(node);
                        if result.is_empty() {
                            result = if val.is_empty() {
                                text(item, "label")
                            } else {
                                val
                            }
                            .to_string();
                        }
                        ensure!(!result.is_empty(), "no_readable_value");
                        readings.push(json!({"label":if label.is_empty(){text(item,"id")}else{label},"value":result}));
                    }
                    _ if validated.operation.is_some() => {
                        if let Some(live) = &d.live {
                            live.gate.check(node.frame.unwrap())?;
                        }
                        let exec = Execution {
                            driver: d,
                            current: node,
                            action: validated.operation.unwrap(),
                            step,
                            evidence: self.checks.and_then(|c| c.evidence).or(self.evidence),
                        };
                        self.perform(exec, &fresh, validated.watch.as_ref(), &mut bases)
                            .await?;
                        if validated.watch.is_some() {
                            let status = step["process"]["status"].clone();
                            let reason = step["process"]["reason"].clone();
                            if status == "fail" {
                                step["status"] = status.clone();
                                report["status"] = status;
                                report["reason"] = reason;
                                return Ok(readings);
                            }
                            if status == "review" {
                                step["status"] = status;
                                review = Some(reason)
                            }
                        }
                    }
                    _ => {}
                }
                history.push(json!({"action":action,"label":item["label"],"id":item["id"]}));
            } else {
                sleep(Duration::from_millis(400)).await;
                history.push(json!({"action":"wait"}));
            }
            if step["status"] != "review" {
                step["status"] = json!("pass");
            }
            if self.checks.is_none() {
                d.progress(report)?;
            }
        }
        bail!("step_limit")
    }
}
