use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use tokio::sync::RwLock;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use agentd_config::Config;
use agentd_mcp::think::{Brain, Llm};
use agentd_mcp::tools::Tools;

use crate::state::{Panel, Shared, camera_from, view_from};
use crate::{audio, chat, frames, openapi, page, settings, voice};

fn router(panel: Panel) -> Router {
    let answers = Router::new()
        .route("/", get(page::page))
        .route("/api/status", get(settings::status))
        .route("/api/state", get(settings::state))
        .route("/api/skills", get(settings::skills))
        .route("/api/sounds", get(settings::sound_buttons))
        .route("/api/openapi.json", get(openapi::spec))
        .route("/api/docs", get(openapi::docs))
        .route("/api/tof", get(settings::tof))
        .route("/api/frame", get(frames::frame))
        .route("/api/view", get(frames::view_frame))
        .route("/api/config", get(settings::read_config).post(settings::write_config))
        .route("/api/test", post(settings::test_model))
        .route("/api/chat/new", post(chat::chat_new))
        .route("/api/speak", post(voice::speak))
        .route("/api/teleop", post(settings::teleop))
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
        .route("/api/tool", post(settings::tool))
        .merge(answers)
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(CatchPanicLayer::new())
        .with_state(panel)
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
    let camera = camera_from(&config.camera);
    let view = view_from(&config.view);
    let built = Llm::from_config(&config, None, None);
    let note = match &built {
        Ok(Some(llm)) => llm.describe(),
        Ok(None) => "no model configured".to_owned(),
        Err(error) => error.clone(),
    };
    let brain = built.ok().flatten().map(|llm| Arc::new(tokio::sync::Mutex::new(Brain::new(llm, Arc::clone(&tools)))));

    tools.set_voice(agentd_mcp::speech::from_config(&config));

    let shared_hosts = config.panel.hosts.clone();
    let shared = Shared { config, path, camera, view, brain, note };

    #[cfg_attr(not(feature = "http"), allow(unused_variables))]
    let panel_tools = Arc::clone(&tools);
    #[cfg_attr(not(feature = "http"), allow(unused_variables))]
    let hosts = shared_hosts.clone();
    let panel = Panel {
        tools,
        shared: Arc::new(RwLock::new(shared)),
        watching: Arc::new(std::sync::Mutex::new(Vec::new())),
        audio: Arc::new(audio::Audio::new()),
    };

    let app = router(panel);

    #[allow(unused_mut)]
    let mut app = app;
    #[cfg(feature = "http")]
    if mount_mcp {
        app = app.merge(agentd_mcp::server::streamable_http_with(Arc::clone(&panel_tools), &hosts, enabled, brief));
    }
    #[cfg(not(feature = "http"))]
    if mount_mcp {
        eprintln!("agentd: this build has no `http` feature; serving the panel only");
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    match bound.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => {
            println!("panel: http://<this machine>:{port}", port = bound.port());
        }
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => {
            println!("panel: http://<this machine>:{port}", port = bound.port());
        }
        _ => println!("panel: http://{bound}"),
    }
    if !bound.ip().is_loopback() {
        println!("note: bound beyond loopback — anyone who can reach {bound} can drive this duck");
    }
    #[cfg(feature = "http")]
    if mount_mcp {
        println!("tools: http://{bound}/mcp");
    }
    axum::serve(listener, app).await
}
