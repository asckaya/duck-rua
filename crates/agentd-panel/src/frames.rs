//! The picture routes: a still, a stream, and the simulator's own view.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::state::{FRAME_GAP, Panel, VIEW_GAP, stream_of_pictures};

/// The camera, one frame at a time. The page refreshes it on a timer, which keeps every frame
/// on the same code path as a single `see` and avoids a streaming protocol nobody needs here.
pub(crate) async fn frame(State(panel): State<Panel>) -> Response {
    let camera = panel.shared.read().await.camera.clone();
    let Some(camera) = camera else {
        return (StatusCode::NOT_FOUND, "no camera on this robot").into_response();
    };
    match panel.picture(camera, FRAME_GAP).await {
        Ok(image) => (
            [(axum::http::header::CONTENT_TYPE, image.mime.to_owned())],
            image.bytes.clone(),
        )
            .into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}

/// The same picture, as one long response instead of one request per frame.
///
/// Each still costs a snapshot of `mediad` — a 615 kB PNG that has to be decoded, scaled and
/// re-encoded, 3.9 ms of CPU — so polling can never be faster than that, and asks the browser to
/// swap an image and decode it every time. A `multipart/x-mixed-replace` body is decoded by the
/// browser in place: the picture stays on screen and updates as parts arrive, which is the
/// difference between a camera and a slideshow.
///
/// The parts come from [`Panel::pictures`], so ten viewers cost one capture, not ten.
pub(crate) async fn frame_stream(State(panel): State<Panel>) -> Response {
    let camera = panel.shared.read().await.camera.clone();
    let Some(camera) = camera else {
        return (StatusCode::NOT_FOUND, "no camera on this robot").into_response();
    };
    stream_of_pictures(panel.pictures(camera, FRAME_GAP), FRAME_GAP)
}

pub(crate) async fn view_stream(State(panel): State<Panel>) -> Response {
    let view = panel.shared.read().await.view.clone();
    let Some(view) = view else {
        return (StatusCode::NOT_FOUND, "no simulator view on this robot").into_response();
    };
    stream_of_pictures(panel.pictures(view, VIEW_GAP), VIEW_GAP)
}

/// The simulator's own eyes, on its own route: two pictures, two answers, and a page that can
/// label each one. Folding them into one route would make the panel lie about which is which.
pub(crate) async fn view_frame(State(panel): State<Panel>) -> Response {
    let view = panel.shared.read().await.view.clone();
    let Some(view) = view else {
        return (StatusCode::NOT_FOUND, "no simulator view on this robot").into_response();
    };
    match view.capture_small().await {
        Ok(image) => (
            [(axum::http::header::CONTENT_TYPE, image.mime.to_owned())],
            image.bytes,
        )
            .into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}
