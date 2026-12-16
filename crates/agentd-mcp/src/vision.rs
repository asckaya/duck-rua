use agentd_core::voice::BoxFuture;
use std::fmt;
#[derive(Clone)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}
impl Image {
    pub fn jpeg(bytes: Vec<u8>, width: u32, height: u32) -> Self {
        Self { bytes, mime: "image/jpeg", width, height }
    }
}
impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}x{}, {} kB, {})", self.width, self.height, self.bytes.len() / 1024, self.mime)
    }
}
pub trait Eyeball: fmt::Debug + Send + Sync {
    fn capture(&self) -> BoxFuture<'_, Result<Image, String>>;
    fn capture_small(&self) -> BoxFuture<'_, Result<Image, String>> {
        self.capture()
    }
}
#[cfg(feature = "camera")]
mod http {
    use super::{Eyeball, Image};
    use agentd_core::voice::BoxFuture;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use fast_image_resize::PixelType::U8x4;
    use fast_image_resize::{FilterType, ResizeAlg};
    use std::time::Duration;
    type FirImage = fast_image_resize::images::Image<'static>;
    pub const DEFAULT_URL: &str = "http://127.0.0.1:8080/frame";
    pub const DEFAULT_VIEW: &str = "127.0.0.1:7902";
    const MAX_PIXELS: u64 = 1920 * 1080;
    #[derive(Debug, Clone)]
    pub struct HttpCamera {
        url: String,
        width: u32,
        degrade: bool,
        client: reqwest::Client,
    }
    impl HttpCamera {
        pub fn new(url: impl Into<String>, width: u32) -> Self {
            Self {
                url: url.into(),
                width,
                degrade: false,
                client: reqwest::Client::builder()
                    .timeout(Duration::from_secs(3))
                    .build()
                    .expect("camera HTTP client configuration"),
            }
        }
        pub fn with_degrade(mut self, degrade: bool) -> Self {
            self.degrade = degrade;
            self
        }
        pub async fn fetch(&self, width: u32) -> Result<Image, String> {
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
            let response = self.client.get(&self.url).send().await.map_err(|e| format!("{}: {e}", self.url))?;
            if !response.status().is_success() {
                return Err(format!("{} said {} — camera probably not capturing", self.url, response.status()));
            }
            let png = crate::fetch::capped(response, "the camera").await?;
            let degrade = self.degrade;
            tokio::task::spawn_blocking(move || shrink(&png, width, degrade))
                .await
                .map_err(|e| format!("the resize task died: {e}"))?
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
    /// Camera PNG is RGBA; resample with a convolution filter, then JPEG-encode (grain in degraded mode).
    fn scale_and_encode(source: FirImage, width: u32, degrade: bool) -> Result<Image, String> {
        let (sw, sh) = (source.width(), source.height());
        let width = width.max(64).min(sw.max(1));
        let height = ((sh as f64 * width as f64 / sw.max(1) as f64).round() as u32).max(1);
        let mut scaled = FirImage::new(width, height, U8x4);
        let mut resizer = fast_image_resize::Resizer::new();
        let algorithm = if degrade {
            ResizeAlg::Convolution(FilterType::Gaussian)
        } else {
            ResizeAlg::Convolution(FilterType::Bilinear)
        };
        resizer
            .resize(&source, &mut scaled, &fast_image_resize::ResizeOptions::new().resize_alg(algorithm))
            .map_err(|e| format!("could not scale the frame: {e}"))?;
        let (mut quality, mut out) = (78, Vec::with_capacity((width * height / 2) as usize));
        if degrade {
            grain(scaled.buffer_mut());
            quality = 45;
        }
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(scaled.buffer(), width as u16, height as u16, jpeg_encoder::ColorType::Rgba)
            .map_err(|e| format!("could not encode the frame: {e}"))?;
        Ok(Image::jpeg(out, width, height))
    }
    fn grain(pixels: &mut [u8]) {
        for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut hash = (index as u32).wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
            hash ^= hash >> 15;
            hash = hash.wrapping_mul(0x2545_f491);
            hash ^= hash >> 13;
            for (channel, byte) in pixel[..3].iter_mut().enumerate() {
                *byte = (*byte as i32 + ((hash >> (4 * channel)) & 0x0f) as i32 - 8).clamp(0, 255) as u8;
            }
        }
    }
    #[derive(Debug, Clone)]
    pub struct SimView {
        addr: String,
        width: u32,
    }
    impl SimView {
        pub fn new(addr: impl Into<String>, width: u32) -> Self {
            Self { addr: addr.into(), width }
        }
        pub async fn fetch(&self, width: u32) -> Result<Image, String> {
            use tokio::io::AsyncReadExt;
            let mut stream =
                tokio::net::TcpStream::connect(&self.addr).await.map_err(|e| format!("{}: {e}", self.addr))?;
            let mut header = [0u8; 9];
            stream.read_exact(&mut header).await.map_err(|e| format!("{}: no header: {e}", self.addr))?;
            let length = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
            let (sw, sh, channels) = (
                u16::from_le_bytes(header[4..6].try_into().unwrap()) as u32,
                u16::from_le_bytes(header[6..8].try_into().unwrap()) as u32,
                header[8],
            );
            if sw as u64 * sh as u64 > MAX_PIXELS {
                return Err(format!("{}: refusing a {sw}x{sh} frame", self.addr));
            }
            if channels != 3 || length != (sw * sh * 3) as usize {
                return Err(format!("{}: unexpected frame {sw}x{sh}x{channels} ({length} bytes)", self.addr));
            }
            let mut rgb = vec![0u8; length];
            stream.read_exact(&mut rgb).await.map_err(|e| format!("{}: truncated frame: {e}", self.addr))?;
            tokio::task::spawn_blocking(move || encode_rgb(&rgb, sw, sh, width, false))
                .await
                .map_err(|e| format!("the resize task died: {e}"))?
        }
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
    fn encode_rgb(rgb: &[u8], sw: u32, sh: u32, width: u32, degrade: bool) -> Result<Image, String> {
        let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
        for pixel in rgb.as_chunks::<3>().0 {
            rgba.extend_from_slice(pixel);
            rgba.push(255);
        }
        let source = FirImage::from_vec_u8(sw, sh, rgba, U8x4)
            .map_err(|e| format!("the frame does not match its own dimensions: {e}"))?;
        scale_and_encode(source, width, degrade)
    }
    pub(super) fn shrink(png: &[u8], width: u32, degrade: bool) -> Result<Image, String> {
        let options = zune_core::options::DecoderOptions::new_fast().png_set_add_alpha_channel(true);
        let mut decoder = zune_png::PngDecoder::new_with_options(zune_core::bytestream::ZCursor::new(png), options);
        decoder.decode_headers().map_err(|e| format!("undecodable frame: {e}"))?;
        let (sw, sh) = decoder.dimensions().ok_or_else(|| "the frame does not say how big it is".to_owned())?;
        let pixels = match decoder.decode().map_err(|e| format!("undecodable frame: {e}"))? {
            zune_core::result::DecodingResult::U8(pixels) => pixels,
            _ => return Err("this camera sent a sixteen-bit frame".to_owned()),
        };
        let source = FirImage::from_vec_u8(sw as u32, sh as u32, pixels, U8x4)
            .map_err(|e| format!("the frame does not match its own dimensions: {e}"))?;
        scale_and_encode(source, width, degrade)
    }
    pub fn encode(image: &Image) -> String {
        BASE64.encode(&image.bytes)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn a_degraded_frame_is_smaller_and_still_a_picture() {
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
            let (clean, degraded) = (clean_frame(false), clean_frame(true));
            assert_eq!(clean.mime, "image/jpeg");
            assert!(degraded.bytes.len() < clean.bytes.len(), "{} vs {}", degraded.bytes.len(), clean.bytes.len());
            assert_eq!(&degraded.bytes[..2], &[0xff, 0xd8]);
        }
        #[test]
        fn a_view_address_of_off_is_no_view() {
            assert!(SimView::from_setting("", 480).is_none());
            assert!(SimView::from_setting("  off ", 480).is_none());
            assert!(SimView::from_setting("127.0.0.1:7902", 480).is_some());
        }
        #[tokio::test]
        async fn a_simulated_frame_arrives_and_comes_back_as_jpeg() {
            use tokio::io::AsyncWriteExt;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
            let addr = listener.local_addr().expect("addr").to_string();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept");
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
            let image = SimView::new(addr, 4).capture().await.expect("a frame");
            assert_eq!(image.mime, "image/jpeg");
            assert_eq!((image.width, image.height), (4, 3));
            assert!(image.bytes.starts_with(&[0xff, 0xd8]), "not a JPEG");
        }
        #[tokio::test]
        async fn a_wrongly_sized_frame_is_refused_instead_of_rendered() {
            use tokio::io::AsyncWriteExt;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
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
            let error = SimView::new(addr, 4).capture().await.expect_err("48 bytes promised, 4 sent");
            assert!(error.contains("unexpected frame"), "{error}");
        }
    }
}
#[cfg(feature = "camera")]
pub use http::{DEFAULT_URL, DEFAULT_VIEW, HttpCamera, SimView, encode};
#[cfg(feature = "camera")]
pub fn shrink_png(png: &[u8], width: u32, degrade: bool) -> Result<Image, String> {
    http::shrink(png, width, degrade)
}
#[cfg(feature = "camera")]
pub fn eyes(url: &str, width: u32, degrade: bool) -> Option<std::sync::Arc<dyn Eyeball>> {
    let url = url.trim();
    if url.is_empty() || url.eq_ignore_ascii_case("off") || url.eq_ignore_ascii_case("none") {
        return None;
    }
    Some(std::sync::Arc::new(HttpCamera::new(url.to_owned(), width.clamp(64, 1280)).with_degrade(degrade)))
}
#[cfg(not(feature = "camera"))]
pub fn eyes(_url: &str, _width: u32, _degrade: bool) -> Option<std::sync::Arc<dyn Eyeball>> {
    None
}
