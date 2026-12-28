mod commands;
mod condition;
mod decision;
mod session;
use crate::{
    action::{
        Action, Execution,
        tracking::{Baselines, Tracked, Tracking},
    },
    driver::{Driver, Node, text},
    gemini::{Prompt, Session},
    planner::{Planner, Proposal, decide},
    suite::{Checks, Visual},
    visual::{Additional, Watch, WatchMode, decode, hash, png},
};
use anyhow::{Context, Result, bail, ensure};
pub use commands::validate_commands;
use commands::{local, parse};
use condition::Condition;
use decision::validate;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::LazyLock;
use tokio::time::{Duration, Instant, sleep};

pub(crate) static RISK: LazyLock<Regex> = LazyLock::new(|| {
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
async fn page(driver: &Driver, app: &str) -> Result<Page> {
    Ok(visible(driver.nodes(app).await?))
}
fn visible(nodes: Vec<Node>) -> Page {
    let mut p = Page::default();
    for n in nodes {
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
    p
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
    let before = visible(driver.locate_nodes(app).await?);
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
    // 已知目标等到连续两帧稳定再锁定。静屏设备允许短暂无新帧，模型提案仍使用原图。
    async fn bind(d: &mut Driver, page: Page, i: usize) -> Result<Self> {
        let rect = page.nodes[i].frame.context("invalid_bounds")?;
        let until = Instant::now() + Duration::from_secs(1);
        let live = d.live.as_mut().context("live_required")?;
        loop {
            let frame = live.next(Some(vec![rect])).await?;
            live.settle_frame().await?;
            if let Some(c) = live.control() {
                c.wait().await?;
            }
            ensure!(Instant::now() < until, "stale_target");
            if live.unchanged(rect)? {
                return Ok(Self {
                    page,
                    image: frame.pixels.clone(),
                    bytes: None,
                });
            }
        }
    }
    async fn fresh(&self, driver: &mut Driver, app: &str, index: usize) -> Result<Self> {
        let now = if driver.live.is_some() {
            let page = page(driver, app).await?;
            let image = driver.image(None).await?;
            Self {
                page,
                image,
                bytes: None,
            }
        } else {
            observe(driver, app, false).await?
        };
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
#[derive(Default)]
struct Progress {
    history: Vec<Value>,
    bases: Baselines,
    review: Option<Value>,
    readings: Vec<Value>,
    opened: bool,
    parent: Option<Value>,
}

impl Task<'_> {
    async fn choose(
        &self,
        d: &mut Driver,
        s: &Snapshot,
        history: &[Value],
        parent: Option<&Value>,
        step: &mut Value,
        session: Option<Arc<Session>>,
    ) -> Result<Value> {
        let mut input = json!({"task":self.task,"history":history,"nodes":s.page.items});
        if d.live.is_some() {
            input["live"] = json!(true);
        }
        if let Some(parent) = parent {
            input["suspendedTask"] = parent.clone();
        }
        let proposal = Proposal {
            input,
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
            session,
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
            |nodes| {
                ensure!(s.page.same_layout(&visible(nodes)), "stale_target");
                Ok(())
            },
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
        next: Option<&Condition>,
    ) -> Result<Option<condition::Ready>> {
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
            return Ok(None);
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
            return Ok(None);
        }
        let d = exec.driver;
        let start = Instant::now();
        let mut previous = None::<Page>;
        while start.elapsed() < Duration::from_secs(5) {
            if d.live.is_none() {
                sleep(Duration::from_millis(200)).await;
            }
            let seq = d.live.as_ref().map(|l| l.seq());

            let revision = d.live.as_ref().map(|live| live.revision()).transpose()?;
            let after = page(d, self.app).await?;
            let changed = if matches!(exec.action, Action::Swipe { .. } | Action::Scroll { .. }) {
                !after.same_layout(&s.page)
            } else {
                after.items != s.page.items
            };
            if let (Some(live), Some(seq)) = (&d.live, seq) {
                if changed && !after.items.is_empty() {
                    if previous.as_ref().is_some_and(|p| p.same_layout(&after)) {
                        // 在确认上一动作的同一份稳定页面中定位下一步，派发前仍重新检查目标。
                        if let Some(next) = next
                            && let Some(rev) = revision
                            && live.revision()? == rev
                        {
                            return next.prepare(after, rev);
                        }
                        return Ok(None);
                    }
                    previous = Some(after);
                } else {
                    previous = None;
                }
                live.wake(seq, Duration::from_millis(150)).await?;
            } else if !after.items.is_empty() && changed {
                sleep(Duration::from_millis(300)).await;
                if page(d, self.app).await?.same_layout(&after) {
                    return Ok(None);
                }
            }
        }
        bail!("change_unconfirmed")
    }
    pub async fn run(&self, d: &mut Driver, report: &mut Value) -> Result<Vec<Value>> {
        let mut progress = Progress::default();
        self.advance(d, report, &mut progress).await?;
        Ok(progress.readings)
    }

    async fn advance(
        &self,
        d: &mut Driver,
        report: &mut Value,
        progress: &mut Progress,
    ) -> Result<()> {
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
        if self.open && !progress.opened {
            d.checkpoint().await?;
            d.call("open", json!(self.app)).await?;
            progress.opened = true;
        }
        // 一次目标独占一个规划连接。插话或接管退出 advance 时同时丢弃排队动作和未读回复。
        let session = if matches!(self.planner, Planner::Gemini) {
            let live = d.live.as_ref().context("live_required")?;
            let start = Instant::now();
            let connection = tokio::select! {
                r=Session::open(Prompt::Planning{screen:self.screen})=>r?,
                e=live.failure()=>return Err(e),
                e=live.interruption()=>return Err(e),
            };
            report["plannerSetupMs"] = json!(start.elapsed().as_millis());
            Some(connection)
        } else {
            None
        };
        let feed = d
            .live
            .as_ref()
            .filter(|_| self.screen && session.is_some())
            .map(|live| live.subscribe());
        let control = d.control().cloned();
        let work = self.execute(d, report, progress, cmds, session.clone());
        if let (Some(session), Some(feed)) = (&session, feed) {
            session.follow(feed, control, work).await?;
        } else {
            work.await?;
        }
        if let Some(session) = session {
            let receipt = session.finish().await?;
            let last = report["steps"]
                .as_array_mut()
                .and_then(|steps| steps.last_mut())
                .context("missing_step")?;
            last["plannerSession"] = receipt;
        }
        Ok(())
    }

    async fn execute(
        &self,
        d: &mut Driver,
        report: &mut Value,
        progress: &mut Progress,
        cmds: Option<Vec<commands::Local<'_>>>,
        session: Option<Arc<Session>>,
    ) -> Result<()> {
        let Progress {
            history,
            bases,
            review,
            readings,
            opened: _,
            parent,
        } = progress;
        let mut queued = std::collections::VecDeque::new();
        let mut ready = None;
        let mut generation = None;
        while history.len() < 16 {
            if let Some(c) = d.control() {
                c.wait().await?;
                let current = c.generation();
                if generation
                    .replace(current)
                    .is_some_and(|old| old != current)
                {
                    queued.clear();
                    ready = None;
                }
                c.show("locating", "", None, None);
            }
            let step = crate::report::begin_step(report);
            if parent.is_some() {
                step["temporary"] = json!(true);
            }
            let start = Instant::now();
            let command = cmds
                .as_ref()
                .and_then(|commands| commands.get(history.len()));
            let pending = match command {
                Some(cmd) => cmd.condition(self.task)?,
                None => queued.pop_front(),
            };
            let (s, decision, deadline) = if let Some(condition) = pending {
                condition
                    .resolve(d, self.app, session.as_deref(), step, ready.take())
                    .await?
            } else if cmds.is_some() && d.live.is_some() {
                let current = visible(d.locate_nodes(self.app).await?);
                step["timing"]["captureMs"] = json!(start.elapsed().as_millis());
                ensure!(!current.items.is_empty(), "no_visible_nodes");
                let choice = local(command, &current)?;
                let index = choice["ref"].as_u64().context("invalid_decision")? as usize - 1;
                let locked = Instant::now();
                let s = Snapshot::bind(d, current, index).await?;
                step["timing"]["settleMs"] = json!(locked.elapsed().as_millis());
                (s, choice, None)
            } else {
                let s = observe(d, self.app, true).await?;
                step["timing"]["captureMs"] = json!(start.elapsed().as_millis());
                if let Some(c) = d.control() {
                    c.wait().await?;
                }
                let choose_at = Instant::now();
                let result = if cmds.is_some() {
                    local(command, &s.page)
                } else {
                    if let Some(c) = d.control() {
                        c.phase("planning");
                    }
                    self.choose(d, &s, history, parent.as_ref(), step, session.clone())
                        .await
                };
                step["timing"]["decisionMs"] = json!(choose_at.elapsed().as_millis());
                let mut decision = result?;
                if decision["action"] == "whenVisible" {
                    ensure!(
                        decision.as_object().unwrap().len() == 2,
                        "invalid_condition"
                    );
                    let condition = Condition::parse(decision["condition"].take(), self.task)?;
                    condition
                        .resolve(d, self.app, session.as_deref(), step, ready.take())
                        .await?
                } else {
                    if let Some(raw) = decision.as_object_mut().and_then(|v| v.remove("then")) {
                        ensure!(
                            matches!(text(&decision, "action"), "tap" | "longPress")
                                && decision.get("watch").is_none()
                                && d.live.is_some()
                                && history.len() < 14,
                            "invalid_condition"
                        );
                        let index = decision["ref"]
                            .as_u64()
                            .and_then(|i| i.checked_sub(1))
                            .context("invalid_decision")?
                            as usize;
                        let item = s.page.items.get(index).context("invalid_decision")?;
                        queued = Condition::plan(
                            raw,
                            self.task,
                            history.iter().filter(|h| h["action"] != "wait").count(),
                            text(&decision, "action"),
                            text(item, "label"),
                        )?;
                        ensure!(history.len() + 1 + queued.len() < 16, "invalid_condition");
                        step["planned"] = json!(queued.len());
                    }
                    (s, decision, None)
                }
            };
            let items = &s.page.items;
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
                        step["gate"] = json!(c.preview(action, &s.page.nodes[i]).await?);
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
                        step["timing"]["totalMs"] = json!(start.elapsed().as_millis());
                        step["status"] = json!(if ok { "pass" } else { "fail" });
                        report["status"] = step["status"].clone();
                        if ok && let Some(reason) = review.as_ref() {
                            report["status"] = json!("review");
                            report["reason"] = reason.clone();
                        }
                        if !ok {
                            report["reason"] = json!("expected_result_missing");
                        }
                        return Ok(());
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
                        ensure!(
                            deadline.is_none_or(|end| Instant::now() < end),
                            "condition_timeout"
                        );
                        step["timing"]["dispatchMs"] = json!(start.elapsed().as_millis());
                        let sent = Instant::now();
                        let exec = Execution {
                            driver: d,
                            current: node,
                            action: validated.operation.unwrap(),
                            step,
                            evidence: self.checks.and_then(|c| c.evidence).or(self.evidence),
                        };
                        let outcome = self
                            .perform(
                                exec,
                                &fresh,
                                validated.watch.as_ref(),
                                bases,
                                queued.front(),
                            )
                            .await;
                        step["timing"]["responseMs"] = json!(sent.elapsed().as_millis());
                        ready = outcome?;
                        if validated.watch.is_some() {
                            let status = step["process"]["status"].clone();
                            let reason = step["process"]["reason"].clone();
                            if status == "fail" {
                                step["status"] = status.clone();
                                report["status"] = status;
                                report["reason"] = reason;
                                return Ok(());
                            }
                            if status == "review" {
                                step["status"] = status;
                                *review = Some(reason)
                            }
                        }
                    }
                    _ => {}
                }
                history.push(json!({"action":action,"label":item["label"],"id":item["id"]}));
            } else {
                if let Some(live) = &d.live {
                    condition::wait_event(
                        live,
                        session.as_deref(),
                        step,
                        live.seq(),
                        Duration::from_millis(400),
                    )
                    .await?;
                } else {
                    sleep(Duration::from_millis(400)).await;
                }
                history.push(json!({"action":"wait"}));
            }
            step["timing"]["totalMs"] = json!(start.elapsed().as_millis());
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
