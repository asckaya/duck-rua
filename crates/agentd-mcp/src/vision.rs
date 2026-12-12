//! Eyes: one picture, small enough to put in a context window.
//!
//! The camera is reached over `mediad`'s snapshot endpoint, which speaks HTTP on loopback and
//! returns a PNG. A PNG of one frame is about a megabyte and a third; base64 makes it bigger
//! still, and a model handed one of those per turn spends its context on pixels. So everything
//! that comes through here is decoded, scaled down and re-encoded before it leaves.
//!
//! The trait exists so `agentd` can run with no camera at all — a laptop, a duck with `mediad`
//! stopped, the voice-only build — and say so, rather than pretending the picture is black.

use std::fmt;

use agentd_core::voice::BoxFuture;

/// A JPEG, small.
#[derive(Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}

impl Image {
    pub fn jpeg(bytes: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            bytes,
            mime: "image/jpeg",
            width,
            height,
        }
    }
}

impl fmt::Debug for Image {
    /// Never the bytes: a debug print of one picture is a megabyte of numbers in a log line.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Image({}x{}, {} kB, {})",
            self.width,
            self.height,
            self.bytes.len() / 1024,
            self.mime
        )
    }
}

/// Something that can produce a picture on demand.
pub trait Eyeball: fmt::Debug + Send + Sync {
    /// Full size, for a deliberate look.
    fn capture(&self) -> BoxFuture<'_, Result<Image, String>>;

    /// Smaller, for a scan that takes several: a panorama of four full-size frames costs more
    /// context than the decision it enables.
    fn capture_small(&self) -> BoxFuture<'_, Result<Image, String>> {
        self.capture()
    }
}

#[cfg(feature = "camera")]
mod http {
    use std::time::Duration;

    use agentd_core::voice::BoxFuture;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;

    use super::{Eyeball, Image};

    /// `mediad`'s snapshot route, on loopback. `--sim-camera` serves the same route from the
    /// simulator, so the same code path sees a simulated duck's camera.
    pub const DEFAULT_URL: &str = "http://127.0.0.1:8080/frame";

    #[derive(Debug, Clone)]
    pub struct HttpCamera {
        url: String,
        width: u32,
        /// Make the picture look like it came from a cheap sensor rather than a renderer.
        ///
        /// A simulated camera has no motion blur, no sensor noise and no rolling shutter, so a
        /// model tuned against it learns to trust detail the real one never gives it. Turning
        /// this on in the simulator is how the two modes stay comparable.
        degrade: bool,
        client: reqwest::Client,
    }

    impl HttpCamera {
        pub fn new(url: impl Into<String>, width: u32) -> Self {
            Self {
                url: url.into(),
                width,
                degrade: false,
                // A camera on the same board answers in milliseconds; anything slower is a
                // camera that is not running, and waiting longer only delays the answer.
                client: reqwest::Client::builder()
                    .timeout(Duration::from_secs(3))
                    .build()
                    .unwrap_or_default(),
            }
        }

        pub fn with_degrade(mut self, degrade: bool) -> Self {
            self.degrade = degrade;
            self
        }

        pub async fn fetch(&self, width: u32) -> Result<Image, String> {
            // A `503` from `mediad` is a daemon between frames: it just started, or the pipeline
            // is warming after a body restart. One retry a beat later is the difference between
            // "the camera is broken" and a picture; a camera that is really down still answers
            // with the same sentence, 400 ms later.
            let mut last = String::new();
            for attempt in 0..2 {
                match self.fetch_once(width).await {
                    Ok(image) => return Ok(image),
                    Err(error) => last = error,
                }
                if attempt == 0 {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
            }
            Err(last)
        }

        async fn fetch_once(&self, width: u32) -> Result<Image, String> {
            let response = self
                .client
                .get(&self.url)
                .send()
                .await
                .map_err(|error| format!("{}: {error}", self.url))?;
            if !response.status().is_success() {
                return Err(format!(
                    "{} said {} — the camera is probably not capturing",
                    self.url,
                    response.status()
                ));
            }
            let png = crate::fetch::capped(response, "the camera").await?;
            // Decoding and resizing a megabyte of PNG is milliseconds of work, but it *is*
            // work: on the runtime's thread it would stall the state pump behind it.
            let degrade = self.degrade;
            tokio::task::spawn_blocking(move || shrink(&png, width, degrade))
                .await
                .map_err(|error| format!("the resize task died: {error}"))?
        }
    }

    impl Eyeball for HttpCamera {
        fn capture(&self) -> BoxFuture<'_, Result<Image, String>> {
            let width = self.width;
            Box::pin(async move { self.fetch(width).await })
        }

        fn capture_small(&self) -> BoxFuture<'_, Result<Image, String>> {
            Box::pin(async move { self.fetch(self.width.min(320)).await })
        }
    }

    /// Four bytes to a pixel, everywhere in this file.
    const RGBA: usize = 4;

    /// Scale to `width` (never up) and encode JPEG.
    fn scale_and_encode(source: FirImage, width: u32, degrade: bool) -> Result<Image, String> {
        let (source_width, source_height) = (source.width(), source.height());
        // Never scale up: a bigger picture of the same thing is a bigger lie about detail. The
        // floor is only there so a nonsense setting (`width = 8`) still yields a usable picture;
        // the ceiling is the source itself, whatever it is.
        let width = width.max(64).min(source_width.max(1));
        let height = ((source_height as f64 * width as f64 / source_width.max(1) as f64).round()
            as u32)
            .max(1);
        let mut scaled = FirImage::new(width, height, U8x4);
        let mut resizer = fast_image_resize::Resizer::new();
        let scale = |alg| ResizeAlg::Convolution(alg);
        if degrade {
            // Soft by construction: the Gaussian kernel is the widest fast_image_resize has, and
            // at a downscale it is a blur — which is what the path is pretending to be.
            resizer
                .resize(
                    &source,
                    &mut scaled,
                    &fast_image_resize::ResizeOptions::new()
                        .resize_alg(scale(FilterType::Gaussian)),
                )
                .map_err(|error| format!("could not soften the frame: {error}"))?;
        } else {
            resizer
                .resize(
                    &source,
                    &mut scaled,
                    &fast_image_resize::ResizeOptions::new()
                        .resize_alg(scale(FilterType::Bilinear)),
                )
                .map_err(|error| format!("could not scale the frame: {error}"))?;
        }

        let mut quality = 78;
        if degrade {
            // A camera bolted to a walking robot: grainy from a small sensor, and saved by an
            // encoder that had one frame's worth of time.
            grain(scaled.buffer_mut());
            quality = 45;
        }

        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(
                scaled.buffer(),
                width as u16,
                height as u16,
                jpeg_encoder::ColorType::Rgba,
            )
            .map_err(|error| format!("could not encode the frame: {error}"))?;
        Ok(Image::jpeg(out, width, height))
    }

    /// Sensor noise: eight levels either way, deterministic, so a test that looks at a picture
    /// sees the same picture twice.
    ///
    /// Counter-based rather than a running LCG: hashing the pixel index means the three channels
    /// of one pixel, and four pixels at a time, do not queue behind each other. The LCG this
    /// replaces was a serial dependency chain and cost 0.85 ms on a 480x270 frame — more than the
    /// resize and the encode it is meant to be the cheap part of.
    fn grain(pixels: &mut [u8]) {
        for (index, pixel) in pixels.as_chunks_mut::<RGBA>().0.iter_mut().enumerate() {
            let mut hash = (index as u32).wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
            hash ^= hash >> 15;
            hash = hash.wrapping_mul(0x2545_f491);
            hash ^= hash >> 13;
            // Alpha is not a photograph: shifting it would only make a see-through duck.
            for (channel, byte) in pixel[..RGBA - 1].iter_mut().enumerate() {
                let noise = ((hash >> (4 * channel)) & 0x0f) as i32 - 8;
                *byte = (*byte as i32 + noise).clamp(0, 255) as u8;
            }
        }
    }

    /// Aliases that keep the shape of the calls above readable.
    type FirImage = fast_image_resize::images::Image<'static>;
    use fast_image_resize::PixelType::U8x4;
    use fast_image_resize::{FilterType, ResizeAlg};

    /// The simulator's outside view: a raw RGB frame over its own TCP port.
    ///
    /// This is not the duck's camera. It is a third-person render from MuJoCo, which is what a
    /// person wants when they ask "did it actually walk", and what the head camera cannot show.
    /// The wire format is a nine-byte header — length, width, height, channels — followed by
    /// `width * height * 3` bytes, because a viewer cannot guess the size the way `mediad` can.
    #[derive(Debug, Clone)]
    pub struct SimView {
        addr: String,
        width: u32,
    }

    /// The body server's default view port (`cargo xtask sim` passes `--view-port 7902`).
    pub const DEFAULT_VIEW: &str = "127.0.0.1:7902";

    /// The largest view frame worth believing, in pixels. The simulator sends 480×270; this is
    /// here so that a hostile 9-byte header is a refusal rather than a 4 GiB allocation.
    const MAX_PIXELS: u64 = 1920 * 1080;

    impl SimView {
        pub fn new(addr: impl Into<String>, width: u32) -> Self {
            Self {
                addr: addr.into(),
                width,
            }
        }

        pub async fn fetch(&self, width: u32) -> Result<Image, String> {
            use tokio::io::AsyncReadExt;

            let mut stream = tokio::net::TcpStream::connect(&self.addr)
                .await
                .map_err(|error| format!("{}: {error}", self.addr))?;
            let mut header = [0u8; 9];
            stream
                .read_exact(&mut header)
                .await
                .map_err(|error| format!("{}: no header: {error}", self.addr))?;
            let length = u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
            let source_width = u16::from_le_bytes([header[4], header[5]]) as u32;
            let source_height = u16::from_le_bytes([header[6], header[7]]) as u32;
            let channels = header[8];
            // Bound the size before believing it. A 9-byte header naming 65535×65535 is a
            // 4 GiB allocation, and the multiplication that checks it would itself overflow in
            // a debug build — the two failures would look like a crash of the panel.
            if source_width as u64 * source_height as u64 > MAX_PIXELS {
                return Err(format!(
                    "{}: refusing a {}x{} frame",
                    self.addr, source_width, source_height
                ));
            }
            if channels != 3 || length != (source_width * source_height * 3) as usize {
                return Err(format!(
                    "{}: unexpected frame {source_width}x{source_height}x{channels} ({length} bytes)",
                    self.addr
                ));
            }
            let mut rgb = vec![0u8; length];
            stream
                .read_exact(&mut rgb)
                .await
                .map_err(|error| format!("{}: truncated frame: {error}", self.addr))?;

            tokio::task::spawn_blocking(move || {
                encode_rgb(&rgb, source_width, source_height, width, false)
            })
            .await
            .map_err(|error| format!("the resize task died: {error}"))?
        }

        /// Whatever the config says the view is, or none.
        pub fn from_setting(addr: &str, width: u32) -> Option<Self> {
            let addr = addr.trim();
            if matches!(addr, "" | "off" | "none") {
                return None;
            }
            Some(Self::new(addr, width))
        }
    }

    impl Eyeball for SimView {
        fn capture(&self) -> BoxFuture<'_, Result<Image, String>> {
            let width = self.width;
            Box::pin(async move { self.fetch(width).await })
        }

        fn capture_small(&self) -> BoxFuture<'_, Result<Image, String>> {
            Box::pin(async move { self.fetch(self.width.min(320)).await })
        }
    }

    /// Encode a raw RGB frame as a scaled JPEG.
    fn encode_rgb(
        rgb: &[u8],
        source_width: u32,
        source_height: u32,
        width: u32,
        degrade: bool,
    ) -> Result<Image, String> {
        // RGBA, like a decode produces: one pixel type in the build, not two.
        let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
        for pixel in rgb.as_chunks::<3>().0 {
            rgba.extend_from_slice(pixel);
            rgba.push(255);
        }
        let source = FirImage::from_vec_u8(source_width, source_height, rgba, U8x4)
            .map_err(|error| format!("the frame does not match its own dimensions: {error}"))?;
        scale_and_encode(source, width, degrade)
    }

    /// Decode a PNG, scale it to `width`, encode JPEG.
    ///
    /// Decoding with `zune-png` rather than `image` is not a preference: `image` brings a colour
    /// management stack (eight megabytes of `moxcms`) to scale a picture that has no colour
    /// management data in it, and its resize is scalar. On the same 360×640 frame this path is
    /// 2.6 ms against 4.1 ms — and the picture is the hot loop of every open panel.
    pub(super) fn shrink(png: &[u8], width: u32, degrade: bool) -> Result<Image, String> {
        let options =
            zune_core::options::DecoderOptions::new_fast().png_set_add_alpha_channel(true);
        let mut decoder = zune_png::PngDecoder::new_with_options(
            zune_core::bytestream::ZCursor::new(png),
            options,
        );
        decoder
            .decode_headers()
            .map_err(|error| format!("undecodable frame: {error}"))?;
        let (source_width, source_height) = decoder
            .dimensions()
            .ok_or_else(|| "the frame does not say how big it is".to_owned())?;
        let pixels = match decoder
            .decode()
            .map_err(|error| format!("undecodable frame: {error}"))?
        {
            zune_core::result::DecodingResult::U8(pixels) => pixels,
            _ => return Err("this camera sent a sixteen-bit frame".to_owned()),
        };
        // `png_set_add_alpha_channel` above is what makes this the only shape a frame arrives
        // in: one branch, not two, on the hot path.
        let source = FirImage::from_vec_u8(source_width as u32, source_height as u32, pixels, U8x4)
            .map_err(|error| format!("the frame does not match its own dimensions: {error}"))?;
        scale_and_encode(source, width, degrade)
    }

    /// Base64, which is what an MCP image block actually carries.
    pub fn encode(image: &Image) -> String {
        BASE64.encode(&image.bytes)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_degraded_frame_is_smaller_and_still_a_picture() {
            // The same synthetic scene through both paths: the fake-sensor one has to cost the
            // model less, or there was no point turning it on.
            let clean_frame = |degrade| {
                let mut rgb = vec![0u8; 640 * 360 * 3];
                for y in 0..360 {
                    for x in 0..640 {
                        let i = (y * 640 + x) * 3;
                        let value = if (x / 32 + y / 32) % 2 == 0 { 200 } else { 60 };
                        rgb[i] = value;
                        rgb[i + 1] = value;
                        rgb[i + 2] = value;
                    }
                }
                encode_rgb(&rgb, 640, 360, 320, degrade).expect("a picture")
            };

            let clean = clean_frame(false);
            let degraded = clean_frame(true);

            assert_eq!(clean.mime, "image/jpeg");
            assert!(
                degraded.bytes.len() < clean.bytes.len(),
                "{} vs {}",
                degraded.bytes.len(),
                clean.bytes.len()
            );
            assert_eq!(&degraded.bytes[..2], &[0xff, 0xd8]);
        }

        #[test]
        fn a_view_address_of_off_is_no_view() {
            assert!(SimView::from_setting("", 480).is_none());
            assert!(SimView::from_setting("  off ", 480).is_none());
            assert!(SimView::from_setting("127.0.0.1:7902", 480).is_some());
        }

        /// The body server's frame is a nine-byte header and raw RGB. If either end drifts, the
        /// picture becomes noise that still decodes, which is the worst kind of wrong.
        #[tokio::test]
        async fn a_simulated_frame_arrives_and_comes_back_as_jpeg() {
            use tokio::io::AsyncWriteExt;

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("addr").to_string();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept");
                // 4x3 pixels, so the length field cannot be guessed from a square.
                let (width, height) = (4u16, 3u16);
                let mut frame = Vec::new();
                frame.extend_from_slice(&((width as u32 * height as u32 * 3).to_le_bytes()));
                frame.extend_from_slice(&width.to_le_bytes());
                frame.extend_from_slice(&height.to_le_bytes());
                frame.push(3);
                for i in 0..(width as usize * height as usize) {
                    frame.extend_from_slice(&[(i * 3) as u8, 0x80, 0x20]);
                }
                stream.write_all(&frame).await.expect("write");
            });

            let view = SimView::new(addr, 4);
            let image = view.capture().await.expect("a frame");
            assert_eq!(image.mime, "image/jpeg");
            assert_eq!((image.width, image.height), (4, 3));
            assert!(image.bytes.starts_with(&[0xff, 0xd8]), "not a JPEG");
        }

        #[tokio::test]
        async fn a_wrongly_sized_frame_is_refused_instead_of_rendered() {
            use tokio::io::AsyncWriteExt;

            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let addr = listener.local_addr().expect("addr").to_string();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut frame = Vec::new();
                frame.extend_from_slice(&(4u32).to_le_bytes());
                frame.extend_from_slice(&(4u16).to_le_bytes());
                frame.extend_from_slice(&(3u16).to_le_bytes());
                frame.push(3);
                frame.extend_from_slice(&[0u8; 4]);
                stream.write_all(&frame).await.expect("write");
            });

            let view = SimView::new(addr, 4);
            let error = view
                .capture()
                .await
                .expect_err("48 bytes were promised, 4 sent");
            assert!(error.contains("unexpected frame"), "{error}");
        }
    }
}

#[cfg(feature = "camera")]
pub use http::{DEFAULT_URL, DEFAULT_VIEW, HttpCamera, SimView, encode};

/// Decode a camera PNG, scale it to `width`, encode a JPEG.
///
/// Public because it is the panel's hot loop and `benches/pictures.rs` keeps its cost honest: a
/// frame is decoded, scaled and re-encoded for every viewer, and the two numbers that matter are
/// milliseconds per frame and bytes out.
#[cfg(feature = "camera")]
pub fn shrink_png(png: &[u8], width: u32, degrade: bool) -> Result<Image, String> {
    http::shrink(png, width, degrade)
}

/// The camera these settings describe, or `None` when they say there is none.
///
/// `off`, `none` and an empty string all mean the same thing: this robot has no head camera,
/// and asking for a picture is a question with an honest "no" for an answer.
#[cfg(feature = "camera")]
pub fn eyes(url: &str, width: u32, degrade: bool) -> Option<std::sync::Arc<dyn Eyeball>> {
    let url = url.trim();
    if url.is_empty() || url.eq_ignore_ascii_case("off") || url.eq_ignore_ascii_case("none") {
        return None;
    }
    // Enormous widths are a way to make the robot do work per frame for no reason; the clamp is
    // the difference between a picture and a smoke test.
    let width = width.clamp(64, 1280);
    Some(std::sync::Arc::new(
        HttpCamera::new(url.to_owned(), width).with_degrade(degrade),
    ))
}

/// The build without a camera: still asks the question, still answers honestly.
#[cfg(not(feature = "camera"))]
pub fn eyes(_url: &str, _width: u32, _degrade: bool) -> Option<std::sync::Arc<dyn Eyeball>> {
    None
}
