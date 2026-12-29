use super::geometry::{Gesture, Point};
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, Method, Url};
use serde_json::{Value, json};
use std::{env, time::Duration};

pub fn endpoint(key: &str, default: &str) -> Result<String> {
    let url = Url::parse(&env::var(key).unwrap_or_else(|_| default.to_owned()))
        .context("invalid_wda_url")?;
    ensure!(
        url.scheme() == "http"
            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() == "/",
        "invalid_wda_url"
    );
    Ok(url.as_str().trim_end_matches('/').into())
}

pub fn address() -> Result<String> {
    endpoint("MVA_WDA_URL", "http://127.0.0.1:8100")
}

pub struct Wda {
    client: Client,
    base: String,
    stream: String,
    session: Option<String>,
}
impl Wda {
    pub fn new(base: String) -> Result<Self> {
        let stream = endpoint("MVA_WDA_MJPEG_URL", "http://127.0.0.1:9100")?;
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            base,
            stream,
            session: None,
        })
    }
    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let mut req = self
            .client
            .request(method, format!("{}{}", self.base, path))
            .timeout(Duration::from_secs(8));
        if let Some(v) = body {
            req = req.json(&v)
        }
        let res = req.send().await.context("wda_connection_failed")?;
        ensure!(
            res.status().is_success(),
            "wda_http_{}",
            res.status().as_u16()
        );
        let mut v: Value = res.json().await.context("invalid_wda_reply")?;
        ensure!(
            v.get("value").is_some()
                && v["value"]["error"].is_null()
                && v.get("status").is_none_or(|s| s == 0),
            "wda_command_failed"
        );
        Ok(v.take())
    }
    fn route(&self, path: &str) -> Result<String> {
        Ok(format!(
            "/session/{}{path}",
            self.session.as_deref().context("wda_not_started")?
        ))
    }
    async fn get(&self, path: &str) -> Result<Value> {
        Ok(self.request(Method::GET, &self.route(path)?, None).await?["value"].take())
    }
    pub async fn start(&mut self) -> Result<()> {
        let caps = json!({"capabilities":{"alwaysMatch":{}}});
        let v = self.request(Method::POST, "/session", Some(caps)).await?;
        let id = v["sessionId"]
            .as_str()
            .or_else(|| v["value"]["sessionId"].as_str())
            .context("invalid_wda_session")?;
        ensure!(
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid_wda_session"
        );
        self.session = Some(id.into());
        Ok(())
    }
    pub async fn close(&mut self) -> Result<()> {
        if self.session.is_some() {
            self.request(Method::DELETE, &self.route("")?, None).await?;
            self.session = None;
        }
        Ok(())
    }
    pub async fn foreground(&self) -> Result<String> {
        let v = self.get("/wda/activeAppInfo").await?;
        Ok(v["bundleId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("foreground_unknown")?
            .into())
    }
    pub async fn metrics(&self) -> Result<(Point, u8)> {
        // /orientation 只区分横竖屏，/rotation 才能识别宽高不变的 180° 翻转。
        let (angles, size) = tokio::try_join!(self.get("/rotation"), self.get("/window/size"))?;
        ensure!(angles["x"] == 0 && angles["y"] == 0, "unknown_orientation");
        let rotation = match angles["z"].as_u64() {
            Some(0) => 0,
            Some(90) => 1,
            Some(180) => 2,
            Some(270) => 3,
            _ => bail!("unknown_orientation"),
        };
        let axis = |k: &str| -> Result<u32> {
            let n = size[k].as_f64().context("invalid_geometry")?;
            ensure!((2.0..=16384.).contains(&n), "invalid_geometry");
            Ok(n.round() as u32)
        };
        let (w, h) = (axis("width")?, axis("height")?);
        ensure!((w > h) == (rotation % 2 == 1), "geometry_changed");
        Ok(((w, h), rotation))
    }
    pub async fn screen(&self) -> Result<Value> {
        self.get("/screenshot").await
    }
    pub async fn verify_video(&self, pixels: &image::RgbaImage) -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        // 控制端口和 MJPEG 端口独立转发，启动时用 WDA 当前屏幕排除串台。
        let screenshot = self.screen().await?;
        let bytes = STANDARD.decode(screenshot.as_str().context("missing_screenshot")?)?;
        let screen = image::load_from_memory(&bytes)?.into_rgba8();
        super::GeometrySnapshot::new(pixels.dimensions(), screen.dimensions(), 0)?;
        let aligned = crate::visual::normalize(screen, pixels);
        ensure!(
            crate::visual::difference(pixels, &aligned)? < 0.15,
            "wda_video_mismatch"
        );
        Ok(())
    }
    pub async fn video(&self) -> Result<Mjpeg> {
        let response =
            tokio::time::timeout(Duration::from_secs(6), self.client.get(&self.stream).send())
                .await
                .context("wda_video_timeout")??;
        ensure!(response.status().is_success(), "wda_video_unavailable");
        Ok(Mjpeg {
            response,
            bytes: vec![],
        })
    }
    pub async fn perform(&self, gesture: Gesture) -> Result<()> {
        let (start, motion) = match gesture {
            Gesture::Tap(p) => (p, json!({"type":"pause","duration":50})),
            Gesture::Hold(p) => (p, json!({"type":"pause","duration":800})),
            Gesture::Swipe(a, (x, y)) => (
                a,
                json!({"type":"pointerMove","duration":350,"origin":"viewport","x":x,"y":y}),
            ),
        };
        let body = json!({"actions":[{"type":"pointer","id":"mva","parameters":{"pointerType":"touch"},"actions":[
            {"type":"pointerMove","duration":0,"origin":"viewport","x":start.0,"y":start.1},
            {"type":"pointerDown","button":0},motion,{"type":"pointerUp","button":0}]}]});
        self.request(Method::POST, &self.route("/actions")?, Some(body))
            .await?;
        Ok(())
    }
}

pub struct Mjpeg {
    response: reqwest::Response,
    bytes: Vec<u8>,
}
impl Mjpeg {
    pub async fn next(&mut self) -> Result<image::RgbaImage> {
        let mut from = 0;
        loop {
            if let Some(pos) = self.bytes[from..]
                .windows(2)
                .position(|b| b == [0xff, 0xd9])
            {
                let end = from + pos + 2;
                let start = self.bytes[..end]
                    .windows(2)
                    .position(|b| b == [0xff, 0xd8])
                    .context("invalid_jpeg")?;
                let frame = image::load_from_memory_with_format(
                    &self.bytes[start..end],
                    image::ImageFormat::Jpeg,
                )?
                .into_rgba8();
                self.bytes.drain(..end);
                return Ok(frame);
            }
            from = self.bytes.len().saturating_sub(1);
            let chunk = self
                .response
                .chunk()
                .await?
                .context("stream_disconnected")?;
            self.bytes.extend_from_slice(&chunk);
            ensure!(self.bytes.len() <= 16 * 1024 * 1024, "oversize_frame");
        }
    }
}
