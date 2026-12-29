use super::plan::PROMPT;
use crate::{
    gemini::{self, Prompt, Session},
    planner::VisionModel,
};
use anyhow::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Clone, Copy, Default, clap::ValueEnum, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Gemini,
    Compatible,
}

impl Provider {
    pub fn validate(self) -> Result<()> {
        match self {
            Self::Gemini => gemini::check_key(),
            Self::Compatible => VisionModel::configured().map(|_| ()),
        }
    }
}

pub(super) enum Engine {
    ArgentGemini(Arc<Session>),
    Live(Box<super::google::Google>),
    Http(VisionModel),
}

impl Engine {
    pub async fn open(provider: Provider, native: bool) -> Result<Self> {
        Ok(match provider {
            Provider::Gemini if !native => Self::ArgentGemini(Session::open(Prompt::Vision).await?),
            Provider::Gemini => Self::Live(Box::new(super::google::Google::open().await?)),
            Provider::Compatible => Self::Http(VisionModel::configured()?),
        })
    }
    pub async fn ready(&self) {
        if let Self::Live(s) = self {
            tokio::time::sleep_until(s.next_frame()).await;
        }
    }
    pub async fn request(
        &mut self,
        text: &str,
        png: &[u8],
        preview: impl AsyncFnMut() -> Result<Option<String>>,
    ) -> Result<String> {
        let content = || json!([{"type":"text","text":text},crate::planner::image_part(png)]);
        match self {
            Self::ArgentGemini(s) => s.request(&content()).await,
            Self::Http(model) => model
                .chat(vec![
                    json!({"role":"system","content":format!("{PROMPT} 只返回一个 JSON 对象。")}),
                    json!({"role":"user","content":content()}),
                ])
                .await,
            Self::Live(s) => s.request(text, &STANDARD.encode(png), preview).await,
        }
    }
    pub async fn finish(self) -> Result<Value> {
        match self {
            Self::ArgentGemini(s) => s.finish().await,
            Self::Http(_) => Ok(json!({"transport":"http"})),
            Self::Live(s) => s.finish().await,
        }
    }
}
