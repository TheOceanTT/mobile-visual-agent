use crate::{
    driver::{Driver, Node, text},
    planner::{Planner, Proposal, decide},
    suite::{Checks, Visual},
    visual::{Watch, decode, hash, png},
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use tokio::time::{Duration, Instant, sleep};

static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)密码|验证码|口令|密钥|助记词|passcode|password|secret|one.time.code").unwrap()
});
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
        let label = n.label("label");
        let id = n.label("identifier");
        let kind = n.label("kind");
        let role = n.label("role");
        let name = format!("{label} {id}");
        if name.trim().is_empty()
            || ["hidden", "covered", "editable", "password"]
                .iter()
                .any(|k| n.get(k) == true)
            || SENSITIVE.is_match(&name)
            || HIDDEN.is_match(kind)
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
        let tappable = (button || back || android_text)
            && n.usable()
            && !n.fields.contains_key("checked")
            && !TOGGLE.is_match(&format!("{kind} {role}"))
            && !RISK.is_match(&name);
        p.items.push(json!({
            "ref": p.items.len() + 1, "label": label, "id": id, "kind": kind,
            "selected": n.get("selected") == true, "hasValue": !value(&n).is_empty(),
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
                .filter(|(_, item)| item["tappable"] == true)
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
    async fn fresh(&self, driver: &mut Driver, app: &str, index: usize) -> Result<Node> {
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
        Ok(new.clone())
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
struct Local<'a> {
    action: &'static str,
    label: &'a str,
}
pub fn validate_commands(task: &str) -> Result<()> {
    ensure!(parse(task)?.len() < 16, "step_limit");
    Ok(())
}

fn parse(task: &str) -> Result<Vec<Local<'_>>> {
    let mut steps = vec![];
    for raw in task
        .trim()
        .trim_end_matches(['。', '！'])
        .split(['，', ',', '；', ';', '。', '\n'])
    {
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
                });
            }
            continue;
        }
        let (verb, name) = [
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
            _ => "tap",
        };
        steps.push(Local { action, label });
    }
    Ok(steps)
}
fn local(cmd: Option<&Local>, items: &[Value]) -> Result<Value> {
    let Some(c) = cmd else {
        return Ok(json!({"action":"done","ref":1}));
    };
    let tap = matches!(c.action, "back" | "tap");
    let mut targets: Vec<_> = items
        .iter()
        .filter(|v| {
            if c.action == "back" {
                v["back"] == true
            } else {
                v["label"] == c.label || v["id"] == c.label
            }
        })
        .collect();
    if c.action == "read" {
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
    if !tap && targets.iter().any(|v| v["hasValue"] == true) {
        targets.retain(|v| v["hasValue"] == true);
    }
    if tap || targets.len() > 1 && targets.iter().any(|v| v["tappable"] == true) {
        targets.retain(|v| v["tappable"] == true);
    }
    ensure!(!targets.is_empty(), "target_not_found");
    ensure!(targets.len() == 1, "ambiguous_selector");
    Ok(json!({"action":if tap{"tap"}else{c.action},"ref":targets[0]["ref"]}))
}
fn validate(v: &Value, items: &[Value]) -> Result<Option<usize>> {
    let n = v.as_object().context("invalid_decision")?.len();
    match v["action"].as_str() {
        Some("stop" | "wait") if n == 1 => Ok(None),
        Some("tap" | "read" | "done" | "assert") if n == 2 => {
            let i = v["ref"]
                .as_u64()
                .filter(|&i| i > 0 && i <= items.len() as u64)
                .context("invalid_decision")? as usize
                - 1;
            ensure!(
                v["action"] != "tap" || items[i]["tappable"] == true,
                "forbidden_target"
            );
            Ok(Some(i))
        }
        _ => bail!("invalid_decision"),
    }
}
pub struct Task<'a> {
    pub app: &'a str,
    pub task: &'a str,
    pub expect: Option<&'a str>,
    pub planner: Planner,
    pub screen: bool,
    pub open: bool,
    pub checks: Option<Checks<'a>>,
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
                    if changed[i] || s.page.items[i]["tappable"] != true {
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
        if v["action"] == "tap"
            && let Some(i) = v["ref"].as_u64().and_then(|r| r.checked_sub(1))
            && changed.get(i as usize) == Some(&true)
        {
            bail!("stale_target")
        }
        Ok(v)
    }
    async fn click(
        &self,
        d: &mut Driver,
        s: &Snapshot,
        node: &Node,
        step: &mut Value,
    ) -> Result<()> {
        if matches!(
            self.checks.and_then(|c| c.visual),
            Some(Visual::Reversion | Visual::White)
        ) {
            let rect = node.frame.context("invalid_bounds")?;
            let before = rect.crop(&s.image)?;
            let mut watch = Watch::new(&before, rect);
            watch.check_white = matches!(self.checks.and_then(|c| c.visual), Some(Visual::White));
            crate::scenario::dispatch(d, node, step, Some(&mut watch), None, &mut |_| Ok(()))
                .await?;
            let after = d.image(None).await?;
            step["process"] = watch.finish(&rect.crop(&after)?)?;
            if let Some(dir) = self.checks.and_then(|c| c.evidence)
                && let Some(i) = step["process"]["firstDifference"].as_u64()
            {
                let name = format!("failure-{}.png", step["index"]);
                std::fs::write(dir.join(&name), watch.failure_crop(i as usize)?)?;
                step["evidence"] = json!(name);
            }
        } else {
            crate::scenario::dispatch(d, node, step, None, None, &mut |_| Ok(())).await?;
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            sleep(Duration::from_millis(200)).await;
            let after = page(d, self.app).await?;
            if !after.items.is_empty() && after.items != s.page.items {
                sleep(Duration::from_millis(300)).await;
                if page(d, self.app).await?.items == after.items {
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
        let mut readings = vec![];
        if self.open {
            d.checkpoint().await?;
            d.call("open", json!(self.app)).await?;
        }
        while history.len() < 16 {
            let step = crate::begin_step(report);
            let s = observe(d, self.app, true).await?;
            let items = &s.page.items;
            let decision = if let Some(cmds) = &cmds {
                local(cmds.get(history.len()), items)?
            } else {
                self.choose(d, &s, &history, step).await?
            };
            let index = validate(&decision, items)?;
            let action = text(&decision, "action");
            step["action"] = json!(action);
            d.checkpoint().await?;
            if action == "stop" {
                bail!("planner_stopped")
            }
            if let Some(i) = index {
                step["ref"] = json!(i + 1);
                if action == "done" {
                    ensure!(
                        history.iter().any(|h| h["action"] != "wait"),
                        "no_task_progress"
                    );
                }
                let node = s.fresh(d, self.app, i).await?;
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
                        if !ok {
                            report["reason"] = json!("expected_result_missing");
                        }
                        return Ok(readings);
                    }
                    "read" => {
                        let (label, val) = field(text(item, "label"));
                        let mut result = value(&node);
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
                    "tap" => {
                        if let Some(live) = &d.live {
                            live.gate.check(node.frame.unwrap())?;
                        }
                        self.click(d, &s, &node, step).await?
                    }
                    _ => {}
                }
                history.push(json!({"action":action,"label":item["label"],"id":item["id"]}));
            } else {
                sleep(Duration::from_millis(400)).await;
                history.push(json!({"action":"wait"}));
            }
            step["status"] = json!("pass");
            if self.checks.is_none() {
                d.progress(report)?;
            }
        }
        bail!("step_limit")
    }
}
