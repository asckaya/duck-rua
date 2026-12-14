use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::response::{IntoResponse, Response};
use tokio::sync::{RwLock, mpsc, watch};
use tokio_stream::wrappers::UnboundedReceiverStream;

use agentd_config::{CameraConfig, Config};
use agentd_mcp::think::Brain;
use agentd_mcp::tools::Tools;
use agentd_mcp::vision::{Eyeball, Image};

use crate::audio::Audio;

#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) config: Config,
    pub(crate) path: PathBuf,
    pub(crate) camera: Option<Arc<dyn Eyeball>>,
    pub(crate) view: Option<Arc<dyn Eyeball>>,
    pub(crate) brain: Option<Arc<tokio::sync::Mutex<Brain>>>,
    pub(crate) note: String,
}

#[derive(Clone)]
pub(crate) struct Panel {
    pub(crate) tools: Arc<Tools>,
    pub(crate) shared: Arc<RwLock<Shared>>,
    pub(crate) watching: Arc<std::sync::Mutex<Vec<Watching>>>,
    pub(crate) audio: Arc<Audio>,
}

pub(crate) struct Watching {
    eyes: Arc<dyn Eyeball>,
    latest: watch::Sender<Option<Arc<Image>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Panel {
    pub(crate) fn pictures(&self, eyes: Arc<dyn Eyeball>, gap: Duration) -> watch::Receiver<Option<Arc<Image>>> {
        let mut watching = self.watching.lock().unwrap();
        watching.retain(|w| !w.task.is_finished());
        if let Some(found) = watching.iter().find(|w| Arc::ptr_eq(&w.eyes, &eyes)) {
            return found.latest.subscribe();
        }

        let (tx, rx) = watch::channel(None);
        let sender = tx.clone();
        let watched = Arc::clone(&eyes);
        let task = tokio::spawn(async move {
            loop {
                if tx.receiver_count() == 0 {
                    if Arc::strong_count(&watched) <= 1 {
                        break;
                    }
                    tokio::time::sleep(gap).await;
                    continue;
                }
                if let Ok(image) = watched.capture_small().await
                    && tx.send(Some(Arc::new(image))).is_err()
                {
                    break;
                }
                tokio::time::sleep(gap).await;
            }
        });

        watching.push(Watching { eyes, latest: sender, task });
        rx
    }
}

pub fn camera_from(config: &CameraConfig) -> Option<Arc<dyn Eyeball>> {
    agentd_mcp::vision::eyes(&config.url, config.width, config.degrade)
}

pub fn view_from(config: &agentd_config::ViewConfig) -> Option<Arc<dyn Eyeball>> {
    let host = config.host.trim();
    if host.is_empty() || host.eq_ignore_ascii_case("off") || host.eq_ignore_ascii_case("none") {
        return None;
    }
    let width = config.width.clamp(64, 1280);
    Some(Arc::new(agentd_mcp::vision::SimView::new(host.to_owned(), width)))
}

pub(crate) const FRAME_GAP: Duration = Duration::from_millis(110);
pub(crate) const VIEW_GAP: Duration = Duration::from_millis(100);
/// Longer than `gap * 3`: a 720p PNG takes ~0.43 s off the robot's `mediad`, and 330 ms of
/// patience answered 503 on every still frame.
const PICTURE_PATIENCE: Duration = Duration::from_secs(3);
const BOUNDARY: &str = "agentd.frame";

impl Panel {
    pub(crate) async fn picture(&self, eyes: Arc<dyn Eyeball>, gap: Duration) -> Result<Arc<Image>, String> {
        let mut pictures = self.pictures(eyes, gap);
        if let Some(image) = pictures.borrow().clone() {
            return Ok(image);
        }
        match tokio::time::timeout(PICTURE_PATIENCE.max(gap * 3), pictures.changed()).await {
            Ok(Ok(())) => pictures.borrow().clone().ok_or_else(|| "the camera produced no picture".to_owned()),
            Ok(Err(_)) => Err("the camera stopped".to_owned()),
            Err(_) => Err("the camera did not answer".to_owned()),
        }
    }
}

pub(crate) fn stream_of_pictures(mut pictures: watch::Receiver<Option<Arc<Image>>>, gap: Duration) -> Response {
    let (tx, rx) = mpsc::unbounded_channel::<Result<Bytes, std::io::Error>>();
    tokio::spawn(async move {
        let mut last: Option<Bytes> = None;
        loop {
            if let Some(image) = pictures.borrow_and_update().clone() {
                let part = mjpeg_part(&image);
                if tx.send(Ok(part.clone())).is_err() {
                    break;
                }
                last = Some(part);
            } else if let Some(part) = last.clone()
                && tx.send(Ok(part)).is_err()
            {
                break;
            }
            if tokio::time::timeout(gap * 2, pictures.changed()).await.is_err()
                && let Some(part) = last.clone()
                && tx.send(Ok(part)).is_err()
            {
                break;
            }
        }
    });

    (
        [(axum::http::header::CONTENT_TYPE, format!("multipart/x-mixed-replace; boundary={BOUNDARY}"))],
        Body::from_stream(UnboundedReceiverStream::new(rx)),
    )
        .into_response()
}

fn mjpeg_part(image: &Image) -> Bytes {
    let head = format!("--{BOUNDARY}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n", image.mime, image.bytes.len());
    let mut frame = Vec::with_capacity(head.len() + image.bytes.len() + 2);
    frame.extend_from_slice(head.as_bytes());
    frame.extend_from_slice(&image.bytes);
    frame.extend_from_slice(b"\r\n");
    Bytes::from(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_off_camera_is_no_camera() {
        for url in ["", "off", "NONE", "  "] {
            let config = CameraConfig { url: url.to_owned(), width: 512, degrade: false };
            assert!(camera_from(&config).is_none(), "`{url}` became a camera");
        }
        let config = CameraConfig { url: "http://127.0.0.1:8080/frame".into(), width: 10, degrade: false };
        assert!(camera_from(&config).is_some(), "a real URL must be a camera");
    }
}
