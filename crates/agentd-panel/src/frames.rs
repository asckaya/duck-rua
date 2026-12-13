use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use crate::state::{FRAME_GAP, Panel, VIEW_GAP, stream_of_pictures};

pub(crate) async fn frame(State(panel): State<Panel>) -> Response {
    let camera = panel.shared.read().await.camera.clone();
    let Some(camera) = camera else {
        return (StatusCode::NOT_FOUND, "no camera on this robot").into_response();
    };
    match panel.picture(camera, FRAME_GAP).await {
        Ok(image) => ([(axum::http::header::CONTENT_TYPE, image.mime.to_owned())], image.bytes.clone()).into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}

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

pub(crate) async fn view_frame(State(panel): State<Panel>) -> Response {
    let view = panel.shared.read().await.view.clone();
    let Some(view) = view else {
        return (StatusCode::NOT_FOUND, "no simulator view on this robot").into_response();
    };
    match view.capture_small().await {
        Ok(image) => ([(axum::http::header::CONTENT_TYPE, image.mime.to_owned())], image.bytes).into_response(),
        Err(error) => (StatusCode::SERVICE_UNAVAILABLE, error).into_response(),
    }
}
