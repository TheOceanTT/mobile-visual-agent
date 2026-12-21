use crate::driver::Node;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selector {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nth: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub within: Option<Box<Selector>>,
}

impl Selector {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.id.is_some() || self.label.is_some() || self.contains.is_some(),
            "missing_selector"
        );
        ensure!(
            self.nth != Some(0)
                && [&self.id, &self.label, &self.kind, &self.contains]
                    .into_iter()
                    .flatten()
                    .all(|s| !s.trim().is_empty()),
            "invalid_selector"
        );
        if let Some(parent) = &self.within {
            parent.validate()?
        }
        Ok(())
    }
    pub fn find<'a>(&self, nodes: &'a [Node]) -> Result<Option<&'a Node>> {
        let scope = if let Some(parent) = &self.within {
            let Some(container) = parent.find(nodes)? else {
                return Ok(None);
            };
            Some((
                container,
                container
                    .frame
                    .filter(|r| r.valid())
                    .context("invalid_bounds")?,
            ))
        } else {
            None
        };
        let mut matches = nodes.iter().filter(|n| {
            self.id.as_ref().is_none_or(|s| n.get("identifier") == s)
                && self.label.as_ref().is_none_or(|s| n.get("label") == s)
                && self
                    .contains
                    .as_ref()
                    .is_none_or(|s| n.label("label").contains(s))
                && self
                    .kind
                    .as_ref()
                    .is_none_or(|s| n.label("kind").eq_ignore_ascii_case(s))
                && self
                    .selected
                    .is_none_or(|s| (n.get("selected") == true) == s)
                && scope.is_none_or(|(parent, r)| {
                    !std::ptr::eq(*n, parent) && n.frame.is_some_and(|f| r.contains(f))
                })
        });
        if let Some(n) = self.nth {
            return Ok(matches.nth(n - 1));
        }
        let first = matches.next();
        ensure!(matches.next().is_none(), "ambiguous_selector");
        Ok(first)
    }
    pub(crate) fn target(&self, nodes: &[Node]) -> Result<Node> {
        let n = self
            .find(nodes)?
            .filter(|n| n.usable() && n.frame.is_some())
            .context("target_unavailable")?;
        ensure!(n.frame.unwrap().valid(), "invalid_bounds");
        Ok(n.clone())
    }
}
