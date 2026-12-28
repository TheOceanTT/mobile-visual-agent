pub(crate) mod tracking;
use crate::{
    driver::{Driver, Node},
    visual::{Watch, now},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use tokio::time::{Duration, Instant};
use tracking::Tracked;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Serialize, Clone, Copy)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum Action<'a> {
    Tap,
    LongPress,
    Swipe { direction: Direction },
    Scroll { direction: Direction },
    Type { text: &'a str },
}
impl Action<'_> {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Tap => "tap",
            Self::LongPress => "longPress",
            Self::Swipe { .. } => "swipe",
            Self::Scroll { .. } => "scroll",
            Self::Type { .. } => "type",
        }
    }
    pub fn validate(&self) -> Result<()> {
        if let Self::Type { text } = self {
            ensure!(
                !text.is_empty()
                    && !text.chars().any(char::is_control)
                    && !text.contains("{{secret:"),
                "invalid_input"
            );
        }
        Ok(())
    }
    pub fn check_target(&self, node: &Node) -> Result<()> {
        if matches!(self, Self::Type { .. }) {
            ensure!(
                node.input() && node.get("focused") == true,
                "input_not_focused"
            );
        }
        Ok(())
    }
}
pub struct Execution<'a> {
    pub driver: &'a mut Driver,
    pub current: &'a Node,
    pub action: Action<'a>,
    pub step: &'a mut Value,
    pub evidence: Option<&'a Path>,
}
impl Execution<'_> {
    pub async fn dispatch(
        &mut self,
        watch: Option<&mut Watch<'_>>,
        tracking: Option<&Tracked<'_>>,
        publish: &mut impl FnMut(&Value) -> Result<()>,
    ) -> Result<()> {
        let driver = &mut *self.driver;
        let current = self.current;
        let action = self.action;
        let evidence = self.evidence;
        let step = &mut *self.step;
        action.check_target(current)?;
        driver.checkpoint().await?;
        step["receipt"] = json!("unknown");
        let sent = Instant::now();
        let Some(watch) = watch else {
            let stream = driver
                .live
                .as_ref()
                .filter(|live| live.on_change())
                .map(|live| (live, live.seq()));
            driver.perform(current, action).await?;
            if let Some(t) = step.get_mut("timing") {
                t["ackMs"] = json!(sent.elapsed().as_millis());
            }
            step["receipt"] = json!("acknowledged");
            // 真机驱动可能先回执，转场首帧之前读树还拿不到前台应用。小范围变化仍按时检查。
            if let Some((live, seq)) = stream {
                match tokio::time::timeout(Duration::from_millis(150), live.scene_change(seq)).await
                {
                    Ok(frame) => step["responseKeyframe"] = json!(frame?),
                    Err(_) => live.health()?,
                }
            }
            return Ok(());
        };
        step["live"] = json!([]);
        if let Some(live) = &driver.live {
            step["source"] = json!("video-stream");
            let mut cursor = live.seq();
            let driver = &*driver;
            let collect = async {
                let mut start = None;
                let update = || async {
                    if let Some(t) = tracking {
                        t.poll(driver).await
                    } else {
                        std::future::pending().await
                    }
                };
                let mut position = Box::pin(update());
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    let frame = tokio::select! {
                        pos=&mut position=>{
                            let rect = pos?;
                            if let Some(c) = live.control() { c.focus(rect); }
                            watch.relocate(rect);
                            position=Box::pin(update());
                            continue
                        }
                        result = live.after(cursor) => result?,
                        _ = tokio::time::sleep_until(deadline), if live.on_change() => break,
                    };
                    cursor = frame.seq;
                    let elapsed = frame.received - *start.get_or_insert(frame.received);
                    watch.receive_image(&frame.pixels, frame.received, step, evidence)?;
                    let item = step["live"].as_array_mut().unwrap().last_mut().unwrap();
                    item["sourceSeq"] = json!(frame.seq);
                    item["keyframe"] = json!(frame.key);
                    publish(step)?;
                    if elapsed >= 2600 {
                        break;
                    }
                }
                // 不丢弃已发出的控件树请求，否则后面的动作会读到这次响应。
                if tracking.is_some() {
                    position.await?;
                }
                Ok::<_, anyhow::Error>(())
            };
            // 即便设备的点击回执很慢，观察窗口也必须从派发时开始。
            let dispatch = async {
                driver.perform(current, action).await?;
                Ok::<_, anyhow::Error>((live.seq(), sent.elapsed().as_millis()))
            };
            let (action, observations) = tokio::join!(dispatch, collect);
            let (seq, ack) = action?;
            if let Some(t) = step.get_mut("timing") {
                t["ackMs"] = json!(ack);
            }
            step["ackSourceSeq"] = json!(seq);
            step["receipt"] = json!("acknowledged");
            observations?;
        } else if driver.batch && matches!(action, Action::Tap) && tracking.is_none() {
            step["source"] = json!("runner-batch");
            driver
                .stream(Some(current.get("ref")), |bytes, t| {
                    watch.receive(bytes, t, step, evidence)?;
                    publish(step)
                })
                .await?;
        } else {
            driver.perform(current, action).await?;
        }
        step["receipt"] = json!("acknowledged");
        if driver.live.is_none() && step["source"] != "runner-batch" {
            step["source"] = json!("screenshots");
            // 截图和读树共用串行通道。先定位一次，区域明显变化时再按新框裁同一帧。
            if let Some(t) = tracking {
                watch.relocate(t.locate(driver).await?);
            }
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(2600) {
                let next = Instant::now() + Duration::from_millis(30);
                let bytes = driver.capture().await?;
                let written = now();
                if let Some(t) = tracking {
                    let image = crate::visual::decode(&bytes)?;
                    let mut patch = watch.patch(&image)?;
                    if watch.content_changed(&patch)? {
                        watch.relocate(t.locate(driver).await?);
                        patch = watch.patch(&image)?;
                    }
                    watch.receive_patch(&image, patch, written, step, evidence)?;
                } else {
                    watch.receive(&bytes, written, step, evidence)?;
                }
                publish(step)?;
                tokio::time::sleep_until(next).await;
            }
        }
        Ok(())
    }
}
