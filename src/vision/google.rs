use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::TcpStream,
    time::{Duration, Instant, sleep_until, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};

pub(super) struct Google {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next: Instant,
    frames: u64,
    previews: u64,
}
fn setup() -> Value {
    json!({"setup":{
        "model":format!("models/{}",crate::gemini::MODEL),
        "generationConfig":{"responseModalities":["AUDIO"]},
        "systemInstruction":{"parts":[{"text":format!("{} 无编号视频帧只补充动态上下文，动作和证据只允许使用本轮编号板。每次文本请求只能调用一次 submit_result，直接将对象用作参数。禁止朗读。",super::plan::PROMPT)}]},
        "contextWindowCompression":{"slidingWindow":{}},
        "tools":[{"functionDeclarations":[{"name":"submit_result","behavior":"NON_BLOCKING","description":"Submit one decision for the current frame.",
          "parameters":{"type":"OBJECT","required":["ticket","action"],"properties":{
            "ticket":{"type":"STRING"},"action":{"type":"STRING","enum":["tap","longPress","swipeUp","swipeDown","swipeLeft","swipeRight","scrollUp","scrollDown","done","fail","stop"]},
            "label":{"type":"STRING"},"safe":{"type":"BOOLEAN"},"mark":{"type":"INTEGER"},"proofMark":{"type":"INTEGER"}
          }}}]}]
    }})
}
impl Google {
    pub async fn open() -> Result<Self> {
        timeout(Duration::from_secs(15), Self::connect())
            .await
            .context("gemini_setup_timeout")?
    }
    async fn connect() -> Result<Self> {
        let mut request="wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent".into_client_request()?;
        request.headers_mut().insert(
            "x-goog-api-key",
            std::env::var("GEMINI_API_KEY")?
                .trim()
                .parse()
                .context("invalid_api_key")?,
        );
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .context("gemini_connection_failed")?;
        let mut connection = Self {
            socket,
            next: Instant::now(),
            frames: 0,
            previews: 0,
        };
        connection.send(setup()).await?;
        ensure!(
            connection.read().await?["setupComplete"].is_object(),
            "gemini_protocol_error"
        );
        Ok(connection)
    }
    async fn send(&mut self, data: Value) -> Result<()> {
        self.socket
            .send(Message::Text(data.to_string()))
            .await
            .context("gemini_disconnected")
    }
    async fn read(&mut self) -> Result<Value> {
        loop {
            let msg = self
                .socket
                .next()
                .await
                .context("gemini_disconnected")?
                .context("gemini_disconnected")?;
            if msg.is_ping() || msg.is_pong() {
                continue;
            }
            ensure!(!msg.is_close(), "gemini_disconnected");
            let v: Value =
                serde_json::from_slice(&msg.into_data()).context("gemini_protocol_error")?;
            if let Some(e) = v.get("error") {
                bail!(
                    "{}",
                    match e["code"].as_u64() {
                        Some(429) => "gemini_rate_limited",
                        Some(401 | 403) => "gemini_forbidden",
                        _ => "gemini_service_error",
                    }
                );
            }
            ensure!(v.get("goAway").is_none(), "gemini_session_expired");
            ensure!(
                v.get("toolCallCancellation").is_none()
                    && v["serverContent"]["interrupted"] != true,
                "gemini_interrupted"
            );
            return Ok(v);
        }
    }
    pub fn next_frame(&self) -> Instant {
        self.next
    }
    pub async fn request(
        &mut self,
        text: &str,
        image: &str,
        mut preview: impl AsyncFnMut() -> Result<Option<String>>,
    ) -> Result<String> {
        self.send(json!({"realtimeInput":{"video":{"data":image,"mimeType":"image/png"}}}))
            .await?;
        self.frames += 1;
        self.next = Instant::now() + Duration::from_secs(1);
        self.send(json!({"realtimeInput":{"text":text}})).await?;
        let mut reply = None;
        let mut sample_at = self.next;
        loop {
            // 推理期间只补发最新变化帧。已收到的决策优先，不把过期帧排队重传。
            let message = tokio::select! {
                biased;
                msg=self.read()=>msg?,
                _=sleep_until(sample_at), if reply.is_none()=>{
                    if let Some(data)=preview().await? {
                        self.send(json!({"realtimeInput":{"video":{"data":data,"mimeType":"image/png"}}})).await?;
                        self.frames+=1;
                        self.previews+=1;
                        self.next=Instant::now()+Duration::from_secs(1);
                    }
                    sample_at=Instant::now()+Duration::from_secs(1);
                    continue;
                }
            };
            if let Some(tool) = message.get("toolCall") {
                let calls = tool["functionCalls"]
                    .as_array()
                    .context("gemini_invalid_tool_call")?;
                ensure!(
                    reply.is_none() && calls.len() == 1,
                    "gemini_invalid_tool_call"
                );
                let call = &calls[0];
                ensure!(
                    call["name"] == "submit_result"
                        && call["id"].is_string()
                        && call["args"].is_object(),
                    "gemini_invalid_tool_call"
                );
                reply = Some(call["args"].to_string());
                self.send(json!({"toolResponse":{"functionResponses":[{"id":call["id"],"name":"submit_result","scheduling":"SILENT","response":{"received":true}}]}})).await?;
            }
            if message["serverContent"]["turnComplete"] == true {
                return reply.context("gemini_missing_tool_call");
            }
        }
    }
    pub async fn finish(mut self) -> Result<Value> {
        self.socket
            .close(None)
            .await
            .context("gemini_close_failed")?;
        Ok(json!({"transport":"websocket","videoFrames":self.frames,"previewFrames":self.previews}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, client_async};

    #[tokio::test]
    async fn receives_one_bound_tool_result_and_rejects_interruption() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let (client, _) = listener.accept().await?;
            let mut ws = accept_async(client).await?;
            for key in ["video", "text", "video"] {
                let msg: Value = serde_json::from_slice(&ws.next().await.unwrap()?.into_data())?;
                assert!(msg["realtimeInput"].get(key).is_some());
            }
            let call = json!({"toolCall":{"functionCalls":[{"id":"abc","name":"submit_result","args":{"ticket":"1-1","action":"stop"}}]}});
            ws.send(Message::Text(call.to_string())).await?;
            let ack: Value = serde_json::from_slice(&ws.next().await.unwrap()?.into_data())?;
            assert_eq!(ack["toolResponse"]["functionResponses"][0]["id"], "abc");
            ws.send(Message::Text(
                json!({"serverContent":{"turnComplete":true}}).to_string(),
            ))
            .await?;
            ws.send(Message::Text(
                json!({"serverContent":{"interrupted":true}}).to_string(),
            ))
            .await?;
            Ok::<_, anyhow::Error>(())
        });
        let tcp = MaybeTlsStream::Plain(TcpStream::connect(addr).await?);
        let (socket, _) = client_async(format!("ws://{addr}/"), tcp).await?;
        let mut g = Google {
            socket,
            next: Instant::now(),
            frames: 0,
            previews: 0,
        };
        let reply: Value = serde_json::from_str(
            &g.request("1-1", "AA==", async || Ok(Some("AQ==".into())))
                .await?,
        )?;
        assert_eq!(g.previews, 1);
        assert_eq!(reply["ticket"], "1-1");
        assert_eq!(
            g.read().await.unwrap_err().to_string(),
            "gemini_interrupted"
        );
        server.await??;
        Ok(())
    }
}
