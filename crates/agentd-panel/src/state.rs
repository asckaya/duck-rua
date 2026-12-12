//! What the panel holds while it runs: the settings it was started with, the camera it is
//! watching, and one capture loop per picture source.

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

/// Everything that can change while the panel is running.
///
/// One lock around the whole lot rather than several: the model, the camera and the note about
/// them have to change together, and a page that reads a new model with an old camera would
/// describe a robot that never existed.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) config: Config,
    pub(crate) path: PathBuf,
    pub(crate) camera: Option<Arc<dyn Eyeball>>,
    /// The simulator's third-person picture, when the panel is pointed at one. Absent on a real
    /// duck, which has no outside camera and should not pretend to.
    pub(crate) view: Option<Arc<dyn Eyeball>>,
    /// Behind its own lock so one long turn does not freeze the page: the panel keeps polling
    /// the pose and the picture while a `goto` is walking.
    pub(crate) brain: Option<Arc<tokio::sync::Mutex<Brain>>>,
    pub(crate) note: String,
}

#[derive(Clone)]
pub(crate) struct Panel {
    pub(crate) tools: Arc<Tools>,
    pub(crate) shared: Arc<RwLock<Shared>>,
    /// One capture loop per picture source, however many viewers. Behind a `std` lock because the
    /// critical section is a lookup and an `Arc::ptr_eq` — never an await.
    pub(crate) watching: Arc<std::sync::Mutex<Vec<Watching>>>,
    /// The sound going in and out of the page: what it plays, what it records, what the ears say.
    pub(crate) audio: Arc<Audio>,
}

/// A capture loop, and the newest picture it has taken.
///
/// One loop captures for everybody and hands out the result. Per viewer, a snapshot is a 615 kB
/// PNG fetched from `mediad`, decoded, scaled and re-encoded — 3.9 ms of CPU per frame, most of a
/// core with three tabs open, for three copies of the same picture.
pub(crate) struct Watching {
    /// Which eyes this loop is watching. A config change replaces the camera, and then this Arc
    /// is the only thing left holding the old one — which is how the loop knows to stop.
    eyes: Arc<dyn Eyeball>,
    /// Sending end, so a new viewer joins by subscribing: keeping a `Receiver` here would count
    /// as a viewer for ever, and the loop would capture pictures nobody was looking at.
    latest: watch::Sender<Option<Arc<Image>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Panel {
    /// The newest picture from these eyes, and the loop that keeps it coming.
    ///
    /// Starting a loop is idempotent per eyeball: the first viewer starts it, the next nine
    /// join it.
    pub(crate) fn pictures(
        &self,
        eyes: Arc<dyn Eyeball>,
        gap: Duration,
    ) -> watch::Receiver<Option<Arc<Image>>> {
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
                    // Nobody is watching, so do not buy pictures. The loop stays parked here in
                    // `gap` steps rather than exiting: a viewer that arrives in a moment should
                    // not have to race a restart, and a timer this slow costs nothing.
                    if Arc::strong_count(&watched) <= 1 {
                        // The panel has replaced this camera and nobody is looking at the old
                        // one — this loop is the last thing holding it.
                        break;
                    }
                    tokio::time::sleep(gap).await;
                    continue;
                }
                if let Ok(image) = watched.capture_small().await {
                    // A closed channel is the only way out of a loop with no shutdown signal.
                    if tx.send(Some(Arc::new(image))).is_err() {
                        break;
                    }
                }
                tokio::time::sleep(gap).await;
            }
        });

        watching.push(Watching {
            eyes,
            latest: sender,
            task,
        });
        rx
    }
}

pub fn camera_from(config: &CameraConfig) -> Option<Arc<dyn Eyeball>> {
    agentd_mcp::vision::eyes(&config.url, config.width, config.degrade)
}

/// The simulator's outside view, if the settings name one.
pub fn view_from(config: &agentd_config::ViewConfig) -> Option<Arc<dyn Eyeball>> {
    let host = config.host.trim();
    if host.is_empty() || host.eq_ignore_ascii_case("off") || host.eq_ignore_ascii_case("none") {
        return None;
    }
    let width = config.width.clamp(64, 1280);
    Some(Arc::new(agentd_mcp::vision::SimView::new(
        host.to_owned(),
        width,
    )))
}

/// How often a streaming picture may be replaced. Head camera: `mediad` needs ~90 ms per
/// snapshot, so 110 ms is "as fast as the source allows" without queueing work it cannot do.
/// Simulator view: the body pushes RGB at 10 Hz, so anything below 100 ms is wasted.
pub(crate) const FRAME_GAP: Duration = Duration::from_millis(110);
pub(crate) const VIEW_GAP: Duration = Duration::from_millis(100);
const BOUNDARY: &str = "agentd.frame";

impl Panel {
    /// The newest picture, waiting for one if the loop has not produced any yet.
    pub(crate) async fn picture(
        &self,
        eyes: Arc<dyn Eyeball>,
        gap: Duration,
    ) -> Result<Arc<Image>, String> {
        let mut pictures = self.pictures(eyes, gap);
        if let Some(image) = pictures.borrow().clone() {
            return Ok(image);
        }
        // The loop is already running; this waits for its first frame rather than taking a
        // second snapshot beside it.
        match tokio::time::timeout(gap * 3, pictures.changed()).await {
            Ok(Ok(())) => pictures
                .borrow()
                .clone()
                .ok_or_else(|| "the camera produced no picture".to_owned()),
            Ok(Err(_)) => Err("the camera stopped".to_owned()),
            Err(_) => Err("the camera did not answer".to_owned()),
        }
    }
}

pub(crate) fn stream_of_pictures(
    mut pictures: watch::Receiver<Option<Arc<Image>>>,
    gap: Duration,
) -> Response {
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
            // Wait for the next picture. A timeout is not a failure: the duck may be rebooting,
            // and re-sending the last part keeps the browser's decoder alive rather than
            // closing a stream that will start working again in a moment.
            if tokio::time::timeout(gap * 2, pictures.changed())
                .await
                .is_err()
                && let Some(part) = last.clone()
                && tx.send(Ok(part)).is_err()
            {
                break;
            }
        }
    });

    (
        [(
            axum::http::header::CONTENT_TYPE,
            format!("multipart/x-mixed-replace; boundary={BOUNDARY}"),
        )],
        Body::from_stream(UnboundedReceiverStream::new(rx)),
    )
        .into_response()
}

/// One frame as a `multipart` part: the head says how long the body is, so the browser need not
/// sniff for the next boundary.
fn mjpeg_part(image: &Image) -> Bytes {
    let head = format!(
        "--{BOUNDARY}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\r\n",
        image.mime,
        image.bytes.len()
    );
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
            let config = CameraConfig {
                url: url.to_owned(),
                width: 512,
                degrade: false,
            };
            assert!(camera_from(&config).is_none(), "`{url}` became a camera");
        }
        let config = CameraConfig {
            url: "http://127.0.0.1:8080/frame".into(),
            width: 10,
            degrade: false,
        };
        assert!(
            camera_from(&config).is_some(),
            "a real URL must be a camera"
        );
    }
}
