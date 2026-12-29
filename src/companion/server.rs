use super::{Companion, Control, Gate};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use futures_util::stream;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Semaphore, watch};

struct Server {
    control: Control,
    gate: Gate,
    stop: PathBuf,
    interactive: bool,
    host: String,
    auth: String,
    viewers: Arc<Semaphore>,
    active: watch::Receiver<()>,
}
impl Companion {
    pub async fn start(gate: Gate, dir: &Path, interactive: bool) -> anyhow::Result<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let host = listener.local_addr()?.to_string();
        let token = uuid::Uuid::new_v4().simple().to_string();
        let control = Control::default();
        {
            let mut state = control.state.lock().unwrap();
            state.phase = "ready";
            state.paused = true;
        }
        let (lifetime, active) = watch::channel(());
        let service = Arc::new(Server {
            control: control.clone(),
            gate,
            stop: dir.join("stop"),
            interactive,
            host: host.clone(),
            auth: format!("Bearer {token}"),
            viewers: Arc::new(Semaphore::new(4)),
            active,
        });
        let app = Router::new()
            .route("/", get(page))
            .route("/control", post(command))
            .route("/stream", post(frames))
            .layer(DefaultBodyLimit::max(4096))
            .layer(axum::middleware::from_fn_with_state(
                service.clone(),
                authorize,
            ))
            .with_state(service);
        let handle = control.clone();
        let server = tokio::spawn(async move {
            let _lifetime = lifetime;
            if axum::serve(listener, app).await.is_err() {
                handle.state.lock().unwrap().error = Some("companion_disconnected".into());
                handle.wake.notify_one();
            }
        });
        eprintln!("Companion http://{host}/#{token}");
        Ok(Self { control, server })
    }
}
async fn authorize(
    State(s): State<Arc<Server>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let headers = req.headers();
    if s.active.has_changed().is_err()
        || headers.get("host").is_none_or(|v| v != s.host.as_str())
        || headers
            .get("origin")
            .is_some_and(|v| v != format!("http://{}", s.host).as_str())
        || (req.uri().path() != "/"
            && headers
                .get("authorization")
                .is_none_or(|v| v != s.auth.as_str()))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert("cache-control", "no-store".parse().unwrap());
    h.insert("referrer-policy", "no-referrer".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("content-security-policy","default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".parse().unwrap());
    response
}
async fn page() -> Html<String> {
    Html(
        include_str!("index.html")
            .replace(
                "<!--STYLE-->",
                &format!(
                    "{}\n{}",
                    include_str!("../ui/base.css"),
                    include_str!("companion.css")
                ),
            )
            .replace("<!--MARK-->", include_str!("../ui/mark.svg"))
            .replace("<!--SCRIPT-->", include_str!("companion.mjs")),
    )
}
async fn command(State(s): State<Arc<Server>>, body: Bytes) -> Result<Json<Value>, StatusCode> {
    let req: Value = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let action = req["action"].as_str().ok_or(StatusCode::BAD_REQUEST)?;
    let result = if action == "frame" {
        s.control
            .frame(&s.gate, s.interactive, req["seq"].as_u64())
            .await
    } else {
        let res = s
            .control
            .command(action, req["text"].as_str(), s.interactive);
        if res.is_ok() && action == "stop" {
            let written = std::fs::write(&s.stop, "");
            s.control.wake.notify_one();
            written.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        }
        res.map(|_| json!({"ok":true}))
    };
    Ok(Json(result.unwrap_or_else(
        |e| json!({"error":crate::report::reason(&e)}),
    )))
}
async fn frames(State(s): State<Arc<Server>>) -> Result<Response, StatusCode> {
    let permit = s
        .viewers
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    let mut timer = tokio::time::interval(Duration::from_millis(33));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let active = s.active.clone();
    // 拉式响应让慢客户端只读取最新帧，不在内存排队，也不阻塞控制请求。
    let stream = stream::try_unfold(
        (s, permit, timer, active, Value::Null),
        |(s, permit, mut timer, mut active, mut last)| async move {
            loop {
                tokio::select! {_=active.changed()=>return Ok::<_,anyhow::Error>(None),_=timer.tick()=>{}}
                let mut data = s
                    .control
                    .frame(&s.gate, s.interactive, last["seq"].as_u64())
                    .await?;
                let line = data.to_string() + "\n";
                data.as_object_mut()
                    .expect("companion snapshot")
                    .remove("image");
                if data != last {
                    last = data;
                    return Ok(Some((line, (s, permit, timer, active, last))));
                }
            }
        },
    );
    Ok((
        [("content-type", "application/x-ndjson")],
        Body::from_stream(stream),
    )
        .into_response())
}
