//! Reading a body from somebody else's server, with a ceiling.
//!
//! Every place this crate reads an HTTP body is reading from a machine we do not control: an
//! ASR server, a model gateway, a camera. `response.bytes()` reads until the peer stops, and an
//! out-of-memory abort is not a recoverable error — it takes the whole process, including the
//! control loop sharing it. So: a limit, and a sentence naming which server was too chatty.

use reqwest::Response;

/// The most any single response may be. Ten megabytes is a 30-second WAV at 24 kHz and far more
/// than any JSON answer this crate asks for; anything larger is a misconfigured endpoint or a
/// wrong one.
pub const MAX_BODY: usize = 10 << 20;

/// Read a whole body, refusing anything longer than [`MAX_BODY`].
pub async fn capped(response: Response, what: &str) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut response = response;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("reading {what}: {error}"))?
    {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(format!(
                "{what} sent more than {} kB; refusing to hold it",
                MAX_BODY / 1024
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
