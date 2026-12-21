use crate::{
    action::Execution,
    driver::{Driver, Node},
    selector::Selector,
    visual::{Additional, Rect, Watch, WatchMode, difference, hash, normalize, png},
};
use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Deserialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    #[default]
    Changed,
    Restored,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tracking {
    pub target: Selector,
    #[serde(default)]
    pub expect: Change,
    pub text: Option<String>,
}
#[derive(Default)]
pub struct Baselines(Vec<(Selector, RgbaImage)>);

pub struct Tracked<'a> {
    pub spec: &'a Tracking,
    pub app: &'a str,
}
impl Tracking {
    pub fn validate(&self) -> Result<()> {
        self.target.validate()?;
        ensure!(
            self.text.as_ref().is_none_or(|s| !s.trim().is_empty()),
            "invalid_watch"
        );
        Ok(())
    }
    fn locate<'a>(&self, nodes: &'a [Node]) -> Result<(&'a Node, Rect)> {
        let node = self.target.find(nodes)?.context("watch_target_missing")?;
        ensure!(
            node.get("editable") != true && node.get("password") != true && !node.sensitive(),
            "forbidden_target"
        );
        Ok((
            node,
            node.frame.filter(|r| r.valid()).context("invalid_bounds")?,
        ))
    }
}
impl Tracked<'_> {
    pub async fn locate(&self, driver: &Driver) -> Result<Rect> {
        Ok(self.spec.locate(&driver.nodes(self.app).await?)?.1)
    }
    pub async fn poll(&self, driver: &Driver) -> Result<Rect> {
        tokio::time::sleep(Duration::from_millis(120)).await;
        self.locate(driver).await
    }
    pub async fn run(
        &self,
        exec: &mut Execution<'_>,
        bases: &mut Baselines,
        before: &RgbaImage,
        nodes: &[Node],
        additional: Option<Additional>,
        publish: &mut impl FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        self.spec.validate()?;
        let (_, rect) = self.spec.locate(nodes)?;
        let before = rect.crop(before)?;
        let target = &self.spec.target;
        let original = bases
            .0
            .iter()
            .find(|(s, _)| s == target)
            .map(|(_, img)| img);
        if self.spec.expect == Change::Restored {
            ensure!(original.is_some(), "missing_watch_baseline");
        }
        if let Some(c) = exec.driver.control() {
            c.focus(rect);
        }
        exec.step["watchBefore"] = json!(rect);
        exec.step["before"] = json!(hash(&before));
        let mut watch = Watch::new(&before, rect, WatchMode::Content(additional));
        exec.dispatch(Some(&mut watch), Some(self), publish).await?;
        let nodes = exec.driver.nodes(self.app).await?;
        let (node, end) = self.spec.locate(&nodes)?;
        let image = exec.driver.image(None).await?;
        let current = exec.driver.nodes(self.app).await?;
        let (last, confirmed) = self.spec.locate(&current)?;
        ensure!(
            end == confirmed
                && node.get("label") == last.get("label")
                && node.get("value") == last.get("value"),
            "unstable_watch_target"
        );
        let raw = end.crop(&image)?;
        let after = normalize(raw.clone(), &before);
        exec.step["watchAfter"] = json!(end);
        exec.step["after"] = json!(hash(&raw));
        let mut result = watch.finish(&after)?;
        let failure = if self
            .spec
            .text
            .as_ref()
            .is_some_and(|s| last.label("label") != s && last.label("value") != s)
        {
            Some("watch_text_mismatch")
        } else if difference(&before, &after)? == 0.0 {
            Some("content_unchanged")
        } else if self.spec.expect == Change::Restored {
            let base = original.context("missing_watch_baseline")?;
            (difference(base, &normalize(raw.clone(), base))? > 0.01)
                .then_some("content_not_restored")
        } else {
            None
        };
        if let Some(reason) = failure {
            result["status"] = json!("fail");
            result["reason"] = json!(reason);
        }
        exec.step["process"] = watch.combine(result, &image)?;
        if let Some(dir) = exec.evidence {
            if exec.step["process"]["firstDifference"].is_u64() {
                let name = format!("failure-{}.png", exec.step["index"]);
                std::fs::write(dir.join(&name), watch.failure_crop(&exec.step["process"])?)?;
                exec.step["evidence"] = json!(name);
            }
            for (name, img) in [("before", &before), ("after", &raw)] {
                std::fs::write(
                    dir.join(format!("{}-{name}.png", exec.step["index"])),
                    png(img)?,
                )?;
            }
        }
        if original.is_none() {
            bases.0.push((target.clone(), before));
        }
        Ok(())
    }
}
