use super::{Driver, Node};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Trees {
    snapshot: Option<Snapshot>,
    reads: u64,
    hits: u64,
    updates: u64,
    reused: usize,
}

struct Snapshot {
    app: String,
    revision: u64,
    nodes: Vec<Node>,
    hint: Option<Hint>,
}

struct Hint {
    frame: u64,
    generation: Option<u64>,
    at: Instant,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    base: u64,
    len: usize,
    changes: Vec<(usize, Node)>,
}

impl Trees {
    pub fn invalidate(&mut self) {
        if let Some(tree) = &mut self.snapshot {
            tree.hint = None;
        }
    }

    fn apply(&mut self, value: Value) -> Result<Vec<Node>> {
        let patch: Patch = serde_json::from_value(value).context("invalid_tree_patch")?;
        let previous = self.snapshot.take().context("missing_tree_base")?;
        ensure!(previous.revision == patch.base, "wrong_tree_base");
        let mut nodes = previous.nodes;
        nodes.truncate(patch.len);
        let reused = patch
            .len
            .checked_sub(patch.changes.len())
            .context("invalid_tree_patch")?;
        let mut last = None;
        for (index, node) in patch.changes {
            ensure!(
                index <= nodes.len() && index < patch.len && last.is_none_or(|p| index > p),
                "invalid_tree_patch"
            );
            last = Some(index);
            if index == nodes.len() {
                nodes.push(node);
            } else {
                nodes[index] = node;
            }
        }
        ensure!(nodes.len() == patch.len, "invalid_tree_patch");
        self.updates += 1;
        self.reused += reused;
        Ok(nodes)
    }
}

impl Driver {
    pub async fn tree_stats(&self) -> Value {
        let Some(wire) = &self.wire else {
            return json!({"reads":0,"cacheHits":0,"patches":0,"reusedNodes":0});
        };
        let wire = wire.lock().await;
        let t = &wire.trees;
        json!({"reads":t.reads,"cacheHits":t.hits,"patches":t.updates,"reusedNodes":t.reused})
    }

    pub async fn nodes(&self, app: &str) -> Result<Vec<Node>> {
        self.read_tree(app, false).await
    }

    // 缓存仅用于预定位，断言、模型输入复核和动作提交前都必须读取新树。
    pub async fn locate_nodes(&self, app: &str) -> Result<Vec<Node>> {
        self.read_tree(app, true).await
    }

    async fn read_tree(&self, app: &str, locating: bool) -> Result<Vec<Node>> {
        let mut wire = self
            .wire
            .as_ref()
            .context("vision_operation_forbidden")?
            .lock()
            .await;
        let visual = self.live.as_ref().map(|live| live.revision()).transpose()?;
        let generation = self.control().map(|c| c.generation());
        let trees = &mut wire.trees;
        if locating
            && let Some(s) = &trees.snapshot
            && s.app == app
            && let Some(hint) = &s.hint
            && Some(hint.frame) == visual
            && hint.generation == generation
            && hint.at.elapsed() < Duration::from_millis(350)
        {
            trees.hits += 1;
            return Ok(s.nodes.clone());
        }
        let incremental = visual.is_some() && !self.library;
        let base = trees
            .snapshot
            .as_ref()
            .filter(|s| s.app == app)
            .map(|s| s.revision);
        let args = if incremental {
            json!({"base":base})
        } else {
            Value::Null
        };
        trees.reads += 1;
        let mut tree = wire.call("tree", args).await?;
        ensure!(tree["app"] == app, "wrong_foreground");
        ensure!(tree["alert"] != true, "alert_present");
        ensure!(tree["truncated"] != true, "truncated_tree");
        let trees = &mut wire.trees;
        let nodes: Vec<Node> = if incremental && tree.get("patch").is_some() {
            ensure!(base.is_some(), "missing_tree_base");
            trees.apply(tree["patch"].take())?
        } else {
            serde_json::from_value(tree["nodes"].take()).context("invalid_tree")?
        };
        if incremental {
            let revision = tree["revision"].as_u64().context("invalid_tree_revision")?;
            let current = self.live.as_ref().context("live_required")?.revision()?;
            let hint = visual.filter(|rev| *rev == current).map(|frame| Hint {
                frame,
                generation,
                at: Instant::now(),
            });
            trees.snapshot = Some(Snapshot {
                app: app.to_owned(),
                revision,
                nodes: nodes.clone(),
                hint,
            });
        }
        Ok(nodes)
    }
}
