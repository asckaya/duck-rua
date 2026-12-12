//! The route table, and the listener it is served on.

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
    // Answers, not streams. A `step` can hold a request for a while, so the timeout is generous:
    // it exists to stop a wedged handler from holding a socket until the browser gives up, not to
    // rush a duck across a room.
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
        .route(
            "/api/config",
            get(settings::read_config).post(settings::write_config),
        )
        .route("/api/test", post(settings::test_model))
        .route("/api/chat/new", post(chat::chat_new))
        .route("/api/speak", post(voice::speak))
        .route("/api/teleop", post(settings::teleop))
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::GATEWAY_TIMEOUT,
            std::time::Duration::from_secs(60),
        ));

    // Long-lived by design: a picture every eighth of a second, words as they arrive, or sound
    // being played and recorded — the two audio uploads are sessions, not requests, and last as
    // long as the page keeps talking. A timeout here would be a timeout on the conversation, and
    // the `tool` surface is left out of `answers` for the same reason — `wait` is allowed to take
    // as long as the motion does.
    Router::new()
        .route("/api/frame.mjpg", get(frames::frame_stream))
        .route("/api/view.mjpg", get(frames::view_stream))
        // An audio body is a session, not a document: the 4 MB ceiling the rest of the panel lives
        // under would cut a microphone open for more than two minutes.
        .route(
            "/api/play",
            get(audio::play_stream)
                .post(audio::play)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/api/mic",
            get(audio::mic_stream)
                .post(audio::mic)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/api/mic.ws",
            get(audio::mic_ws).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/heard", get(audio::heard_stream).post(audio::heard))
        .route("/api/chat", post(chat::chat))
        .route("/api/voice", post(voice::voice))
        .route("/api/tool", post(settings::tool))
        .merge(answers)
        // A panel that takes a megabyte of JSON is a panel being talked to by something confused.
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .layer(CatchPanicLayer::new())
        .with_state(panel)
}

/// Serve the panel until the process is asked to stop.
///
/// `mount_mcp` puts the same tools on the same port at `/mcp`: one address for a human with
/// a browser and a model with a URL, which is one thing to remember and one thing to firewall.
pub async fn serve(
    tools: Arc<Tools>,
    config: Config,
    path: PathBuf,
    addr: SocketAddr,
    mount_mcp: bool,
) -> std::io::Result<()> {
    let camera = camera_from(&config.camera);
    let view = view_from(&config.view);
    let built = Llm::from_config(&config, None, None);
    let note = match &built {
        Ok(Some(llm)) => llm.describe(),
        Ok(None) => "no model configured".to_owned(),
        Err(error) => error.clone(),
    };
    let brain = built
        .ok()
        .flatten()
        .map(|llm| Arc::new(tokio::sync::Mutex::new(Brain::new(llm, Arc::clone(&tools)))));

    // The ears and mouth the config describes, installed before the first request so the page
    // never sees a robot that has a voice it cannot use.
    tools.set_voice(agentd_mcp::speech::from_config(&config));

    let shared_hosts = config.panel.hosts.clone();
    let shared = Shared {
        config,
        path,
        camera,
        view,
        brain,
        note,
    };

    // Kept for the `/mcp` merge below, which only exists in an `http` build.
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

    // The MCP surface shares the listener, so a client that was told `http://host:8770/mcp`
    // never wonders why the panel and the tools disagree about the address.
    #[allow(unused_mut)]
    let mut app = app;
    #[cfg(feature = "http")]
    if mount_mcp {
        app = app.merge(agentd_mcp::server::streamable_http(
            Arc::clone(&panel_tools),
            &hosts,
        ));
    }
    #[cfg(not(feature = "http"))]
    if mount_mcp {
        eprintln!("agentd: this build has no `http` feature; serving the panel only");
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    // Say the address we actually got, not the one we asked for: :0 is a legitimate request and
    // printing "0.0.0.0:0" to somebody looking for the URL is useless.
    let bound = listener.local_addr()?;
    // A wildcard bind is not an address anybody can open: print the shape of the URL instead of
    // an address the browser will refuse.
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
        // Say it out loud: the default is loopback, so binding wider is somebody's decision and
        // the log is where it gets recorded. There is no request-level gate on purpose — a duck
        // in a house is reachable by the people in the house, and a token scheme nobody
        // configures is a false sense of safety that costs a middleware on every 4 Hz poll.
        println!("note: bound beyond loopback — anyone who can reach {bound} can drive this duck");
    }
    #[cfg(feature = "http")]
    if mount_mcp {
        println!("tools: http://{bound}/mcp");
    }
    axum::serve(listener, app).await
}
