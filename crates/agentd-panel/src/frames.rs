use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentd_mcp::vision::{Eyeball, Image};
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::sync::watch;
use tokio_stream::{StreamExt, wrappers::WatchStream};

use crate::state::Panel;

const BOUNDARY: &str = "agentd.frame";
const PICTURE_PATIENCE: Duration = Duration::from_secs(3);
type Frame = Option<Arc<Image>>;

#[derive(Debug)]
pub(crate) struct Feed {
    eyes: Arc<dyn Eyeball>,
    gap: Duration,
    capture: Mutex<Option<Capture>>,
}

#[derive(Debug)]
struct Capture {
    sender: watch::Sender<Frame>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Feed {
    pub(crate) fn head(eyes: Arc<dyn Eyeball>) -> Self {
        Self::new(eyes, Duration::from_millis(110))
    }

    pub(crate) fn sim(eyes: Arc<dyn Eyeball>) -> Self {
        Self::new(eyes, Duration::from_millis(100))
    }

    fn new(eyes: Arc<dyn Eyeball>, gap: Duration) -> Self {
        Self { eyes, gap, capture: Mutex::default() }
    }

    fn subscribe(&self) -> watch::Receiver<Frame> {
        let mut slot = self.capture.lock().unwrap();
        if let Some(capture) = slot.as_ref() {
            // Subscribe first so the producer cannot see zero readers between the check and subscribe.
            let rx = capture.sender.subscribe();
            if capture.sender.receiver_count() > 1 && !capture.task.is_finished() {
                return rx;
            }
        }
        let (tx, rx) = watch::channel(None);
        let sender = tx.clone();
        let eyes = Arc::clone(&self.eyes);
        let gap = self.gap;
        let task = tokio::spawn(async move {
            tokio::select! {
                _ = tx.closed() => (),
                _ = async {
                    loop {
                        if let Ok(image) = eyes.capture_small().await
                            && tx.send(Some(Arc::new(image))).is_err()
                        {
                            break;
                        }
                        tokio::time::sleep(gap).await;
                    }
                } => (),
            }
        });
        *slot = Some(Capture { sender, task });
        rx
    }
}

async fn picture(mut frames: watch::Receiver<Frame>) -> Response {
    match tokio::time::timeout(PICTURE_PATIENCE, frames.wait_for(Option::is_some)).await {
        Ok(Ok(frame)) => {
            let image = frame.as_ref().unwrap();
            ([(header::CONTENT_TYPE, image.mime)], image.bytes.clone()).into_response()
        }
        Ok(Err(_)) => (StatusCode::SERVICE_UNAVAILABLE, "the camera stopped").into_response(),
        Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "the camera did not answer").into_response(),
    }
}

fn stream(frames: watch::Receiver<Frame>) -> Response {
    // Polling the watch receiver from the HTTP body lets slow clients skip obsolete frames.
    let parts = WatchStream::new(frames).filter_map(|frame| {
        let image = frame?;
        let head =
            format!("--{BOUNDARY}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n", image.mime, image.bytes.len());
        let mut part = Vec::with_capacity(head.len() + image.bytes.len() + 2);
        part.extend_from_slice(head.as_bytes());
        part.extend_from_slice(&image.bytes);
        part.extend_from_slice(b"\r\n");
        Some(Ok::<_, Infallible>(Bytes::from(part)))
    });
    ([(header::CONTENT_TYPE, format!("multipart/x-mixed-replace; boundary={BOUNDARY}"))], Body::from_stream(parts))
        .into_response()
}

pub(crate) async fn frame(State(panel): State<Panel>) -> Response {
    let camera = panel.shared.read().await.camera.as_ref().map(Feed::subscribe);
    match camera {
        Some(frames) => picture(frames).await,
        None => (StatusCode::NOT_FOUND, "no camera on this robot").into_response(),
    }
}

pub(crate) async fn frame_stream(State(panel): State<Panel>) -> Response {
    match &panel.shared.read().await.camera {
        Some(camera) => stream(camera.subscribe()),
        None => (StatusCode::NOT_FOUND, "no camera on this robot").into_response(),
    }
}

pub(crate) async fn view_stream(State(panel): State<Panel>) -> Response {
    match &panel.shared.read().await.view {
        Some(view) => stream(view.subscribe()),
        None => (StatusCode::NOT_FOUND, "no simulator view on this robot").into_response(),
    }
}

pub(crate) async fn view_frame(State(panel): State<Panel>) -> Response {
    let view = panel.shared.read().await.view.as_ref().map(Feed::subscribe);
    match view {
        Some(frames) => picture(frames).await,
        None => (StatusCode::NOT_FOUND, "no simulator view on this robot").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentd_core::voice::BoxFuture;

    #[derive(Debug)]
    struct TestCamera;

    impl Eyeball for TestCamera {
        fn capture(&self) -> BoxFuture<'_, Result<Image, String>> {
            Box::pin(async { Ok(Image::jpeg(vec![1, 2], 1, 1)) })
        }
    }

    #[tokio::test]
    async fn readers_share_one_capture_until_the_last_disconnects() {
        let feed = Feed::head(Arc::new(TestCamera));
        let first = feed.subscribe();
        let second = feed.subscribe();
        assert!(first.same_channel(&second));
        let response = picture(first).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");
        let last = feed.capture.lock().unwrap().as_ref().unwrap().sender.clone();
        drop(second);
        tokio::time::timeout(Duration::from_secs(1), last.closed()).await.unwrap();
        let fresh = feed.subscribe();
        assert_eq!(last.receiver_count(), 0);
        assert!(fresh.borrow().is_none());
    }

    #[tokio::test]
    async fn slow_readers_only_receive_the_latest_frame() {
        let (tx, rx) = watch::channel(None);
        let response = stream(rx);
        let mut body = response.into_body().into_data_stream();
        for n in 0..10 {
            tx.send(Some(Arc::new(Image::jpeg(vec![n], 1, 1)))).unwrap();
        }
        drop(tx);
        let data = body.next().await.unwrap().unwrap();
        assert!(data.ends_with(&[9, b'\r', b'\n']));
        assert!(body.next().await.is_none());
    }
}
