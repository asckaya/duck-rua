use reqwest::Response;

pub const MAX_BODY: usize = 10 << 20;

pub async fn capped(response: Response, what: &str) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut response = response;
    while let Some(chunk) = response.chunk().await.map_err(|error| format!("reading {what}: {error}"))? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(format!("{what} sent more than {} kB; refusing to hold it", MAX_BODY / 1024));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
