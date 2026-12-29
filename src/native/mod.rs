#[cfg(feature = "realtime")]
mod android;
mod geometry;
mod wda;
mod xctest;

use crate::{action::Action, live::Live, visual::Rect};
use anyhow::{Context, Result, ensure};
pub use geometry::GeometrySnapshot;
use geometry::{Gesture, Point};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone, Copy, Default, Debug, clap::ValueEnum, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DriverKind {
    #[default]
    Argent,
    Wda,
    #[value(name = "xctest")]
    XCTest,
    #[cfg(feature = "realtime")]
    Scrcpy,
}
impl DriverKind {
    pub async fn resolve(self, device: Option<&str>) -> Result<String> {
        match self {
            Self::XCTest => {
                ensure!(device.is_none(), "xctest_use_endpoint");
                xctest::address()
            }
            Self::Wda => {
                ensure!(device.is_none(), "wda_use_endpoint");
                wda::address()
            }
            #[cfg(feature = "realtime")]
            Self::Scrcpy => android::serial(device).await,
            Self::Argent => unreachable!(),
        }
    }
}

enum Backend {
    Wda(wda::Wda),
    XCTest(Box<xctest::Runner>),
    #[cfg(feature = "realtime")]
    Scrcpy(Box<android::Android>),
}
pub enum Video {
    Mjpeg(wda::Mjpeg),
    XCTest(xctest::Video),
    #[cfg(feature = "realtime")]
    H264(android::Video),
}
impl Video {
    pub async fn next(&mut self) -> Result<image::RgbaImage> {
        match self {
            Self::XCTest(v) => v.next().await,
            Self::Mjpeg(v) => v.next().await,
            #[cfg(feature = "realtime")]
            Self::H264(v) => v.next().await,
        }
    }
}
pub struct Device {
    backend: Backend,
    app: String,
    geometry: Option<GeometrySnapshot>,
}

impl Device {
    pub async fn new(driver: DriverKind, id: String, app: String) -> Result<Self> {
        let backend = match driver {
            DriverKind::Argent => unreachable!(),
            DriverKind::XCTest => {
                Backend::XCTest(Box::new(xctest::Runner::connect(&id, &app).await?))
            }
            DriverKind::Wda => Backend::Wda(wda::Wda::new(id)?),
            #[cfg(feature = "realtime")]
            DriverKind::Scrcpy => Backend::Scrcpy(Box::new(android::Android::new(id)?)),
        };
        Ok(Self {
            backend,
            app,
            geometry: None,
        })
    }
    pub async fn probe(&mut self) -> Result<Value> {
        let platform = match &mut self.backend {
            Backend::XCTest(_) => "ios",
            Backend::Wda(w) => {
                w.start().await?;
                "ios"
            }
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(_) => "android",
        };
        Ok(json!({"platform":platform,"kind":"device","live":true,"automation":true}))
    }
    pub async fn foreground(&self) -> Result<()> {
        let app = match &self.backend {
            Backend::XCTest(r) => return r.command(json!({"operation":"status"})).await,
            Backend::Wda(w) => w.foreground().await?,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => a.foreground().await?,
        };
        ensure!(app == self.app, "wrong_foreground");
        Ok(())
    }
    async fn metrics(&self, video: Point) -> Result<GeometrySnapshot> {
        let (input, rotation) = match &self.backend {
            Backend::XCTest(r) => r.metrics,
            Backend::Wda(w) => w.metrics().await?,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => a.metrics().await?,
        };
        GeometrySnapshot::new(video, input, rotation)
    }
    pub async fn screen(&self) -> Result<Value> {
        match &self.backend {
            Backend::XCTest(_) => anyhow::bail!("vision_operation_forbidden"),
            Backend::Wda(w) => w.screen().await,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => Ok(json!(a.screen().await?)),
        }
    }
    pub async fn stream(&mut self) -> Result<Live> {
        self.foreground().await?;
        let video = match &mut self.backend {
            Backend::XCTest(r) => Video::XCTest(r.video()?),
            Backend::Wda(w) => Video::Mjpeg(w.video().await?),
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => Video::H264(a.video().await?),
        };
        let live = Live::native(video).await?;
        let frame = live.subscribe().latest()?;
        self.geometry = Some(self.metrics(frame.pixels.dimensions()).await?);
        match &self.backend {
            Backend::XCTest(_) => {}
            Backend::Wda(w) => w.verify_video(&frame.pixels).await?,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(_) => {}
        }
        self.foreground().await?;
        Ok(live)
    }
    pub fn geometry(&self) -> Option<GeometrySnapshot> {
        self.geometry
    }
    pub async fn validate_geometry(&self, live: &Live) -> Result<()> {
        let geo = self.geometry.context("invalid_geometry")?;
        let dimensions = live.subscribe().latest()?.pixels.dimensions();
        let (current, ()) = tokio::try_join!(self.metrics(dimensions), self.foreground())?;
        ensure!(geo == current, "geometry_changed");
        let frame = live.subscribe().latest()?;
        ensure!(
            live.on_change() || frame.instant.elapsed() < Duration::from_millis(250),
            "visual_expired"
        );
        Ok(())
    }
    pub fn gesture(&self, rect: Rect, action: Action<'_>) -> Result<Gesture> {
        self.geometry
            .context("invalid_geometry")?
            .gesture(rect, action)
    }
    pub async fn dispatch(&self, gesture: Gesture) -> Result<()> {
        match &self.backend {
            Backend::XCTest(r) => r.perform(gesture).await,
            Backend::Wda(w) => w.perform(gesture).await,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => a.perform(gesture).await,
        }
    }
    pub async fn close(&mut self) -> Result<()> {
        match &mut self.backend {
            Backend::XCTest(r) => r.command(json!({"operation":"close"})).await,
            Backend::Wda(w) => w.close().await,
            #[cfg(feature = "realtime")]
            Backend::Scrcpy(a) => {
                a.close().await;
                Ok(())
            }
        }
    }
}
