use crate::state::Panel;
use crate::{audio, chat, controls, frames, openapi, page, settings, telemetry, voice};
use agentd_config::Config;
use agentd_mcp::tools::Tools;
use axum::Json;
use axum::Router;
use axum::extract::{ConnectInfo, DefaultBodyLimit};
use axum::routing::{get, post};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultMakeSpan, DefaultOnRequest, DefaultOnResponse, TraceLayer};
fn router(panel: Panel) -> Router {
    let answers = Router::new()
        .route("/", get(page::page))
        .route("/api/status", get(telemetry::status))
        .route("/api/state", get(telemetry::state))
        .route("/api/skills", get(controls::skills))
        .route("/api/sounds", get(controls::sound_buttons))
        .route("/api/openapi.json", get(openapi::spec))
        .route("/api/docs", get(openapi::docs))
        .route("/api/tof", get(telemetry::tof))
        .route("/api/peer", get(peer))
        .route("/api/frame", get(frames::frame))
        .route("/api/view", get(frames::view_frame))
        .route("/api/config", get(settings::read_config).post(settings::write_config))
        .route("/api/test", post(settings::test_model))
        .route("/api/chat/new", post(chat::chat_new))
        .route("/api/speak", post(voice::speak))
        .route("/api/teleop", post(controls::teleop))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::GATEWAY_TIMEOUT,
            std::time::Duration::from_secs(60),
        ));
    Router::new()
        .route("/api/frame.mjpg", get(frames::frame_stream))
        .route("/api/view.mjpg", get(frames::view_stream))
        .route("/api/play", get(audio::play_stream).post(audio::play).layer(DefaultBodyLimit::disable()))
        .route("/api/mic", get(audio::mic_stream).post(audio::mic).layer(DefaultBodyLimit::disable()))
        .route("/api/mic.ws", get(audio::mic_ws).layer(DefaultBodyLimit::disable()))
        .route("/api/heard", get(audio::heard_stream).post(audio::heard))
        .route("/api/chat", post(chat::chat))
        .route("/api/voice", post(voice::voice))
        .route("/api/tool", post(controls::tool))
        .merge(answers)
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(tracing::Level::INFO))
                .on_request(DefaultOnRequest::new().level(tracing::Level::DEBUG))
                .on_response(DefaultOnResponse::new().level(tracing::Level::DEBUG)),
        )
        .layer(CatchPanicLayer::new())
        .with_state(panel)
}
async fn peer(ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Json<serde_json::Value> {
    let ip = match addr.ip() {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        ip => ip,
    };
    Json(serde_json::json!({ "addr": ip.to_string() }))
}
pub async fn serve(
    tools: Arc<Tools>,
    config: Config,
    path: PathBuf,
    addr: SocketAddr,
    mount_mcp: bool,
    #[cfg_attr(not(feature = "http"), allow(unused_variables))] enabled: Vec<&'static str>,
    #[cfg_attr(not(feature = "http"), allow(unused_variables))] brief: bool,
) -> std::io::Result<()> {
    #[cfg(feature = "http")]
    let hosts = config.panel.hosts.clone();
    let app = router(Panel::new(Arc::clone(&tools), config, path));
    #[cfg(feature = "http")]
    let app = if mount_mcp {
        app.merge(agentd_mcp::server::streamable_http_with(tools, &hosts, enabled, brief))
    } else {
        app
    };
    #[cfg(not(feature = "http"))]
    if mount_mcp {
        eprintln!("agentd: this build has no `http` feature; serving the panel only");
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    if bound.ip().is_unspecified() {
        println!("panel: http://<this machine>:{port}", port = bound.port());
        tracing::info!(%bound, mount_mcp, "panel listening");
    } else {
        println!("panel: http://{bound}");
        tracing::info!(%bound, mount_mcp, "panel listening");
    }
    if !bound.ip().is_loopback() {
        println!("note: bound beyond loopback — anyone who can reach {bound} can drive this duck");
        tracing::warn!(%bound, "panel bound beyond loopback");
    }
    #[cfg(feature = "http")]
    if mount_mcp {
        println!("tools: http://{bound}/mcp");
    }
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await
}
