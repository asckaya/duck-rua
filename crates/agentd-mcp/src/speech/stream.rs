use agentd_core::voice::{BoxFuture, VoiceError};
use tokio::sync::mpsc;

use super::{Backend, HttpTts};

pub(super) const LOOKAHEAD: usize = 2;

pub(super) fn siphon(
    mouth: HttpTts,
    opened: Option<Open>,
    piece: String,
) -> mpsc::Receiver<Result<Vec<u8>, VoiceError>> {
    let (out, input) = mpsc::channel(4);
    tokio::spawn(async move {
        let open = match opened {
            Some(open) => open,
            None => match mouth.open(&piece).await {
                Ok(open) => open,
                Err(error) => {
                    let _ = out.send(Err(error)).await;
                    return;
                }
            },
        };
        let _ = mouth.forward(open, &out).await;
    });
    input
}

pub(super) enum Open {
    Events(reqwest::Response),
    Bytes(Vec<u8>),
}

impl HttpTts {
    pub(super) fn open<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Open, VoiceError>> {
        Box::pin(async move {
            let body = serde_json::json!({
                "model": self.backend.model,
                "input": text,
                "voice": self.voice,
                "response_format": "pcm",
                "stream": true,
            });
            let response = self
                .backend
                .streaming_request(&self.backend.url("audio/speech"))
                .json(&body)
                .send()
                .await
                .map_err(|error| VoiceError::Backend(format!("could not reach tts: {error}")))?;
            let status = response.status();
            if !status.is_success() {
                let body = crate::fetch::capped(response, "the speech server")
                    .await
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .unwrap_or_default();
                return Err(Backend::failure(status, body));
            }
            let content_type = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if content_type.starts_with("text/event-stream") {
                return Ok(Open::Events(response));
            }
            let raw = content_type.starts_with("audio/pcm")
                || content_type.starts_with("audio/l16")
                || content_type.starts_with("application/octet-stream")
                || content_type.is_empty();
            let bytes = crate::fetch::capped(response, "the speech server").await.map_err(VoiceError::Backend)?;
            if !raw {
                return Err(VoiceError::Backend(format!(
                    "the speech server answered `{content_type}` for a pcm stream; \
                     it cannot be played as it arrives"
                )));
            }
            Ok(Open::Bytes(bytes))
        })
    }

    pub(super) async fn forward(&self, open: Open, tx: &mpsc::Sender<Result<Vec<u8>, VoiceError>>) -> bool {
        match open {
            Open::Events(response) => pump_events(response, tx.clone()).await,
            Open::Bytes(bytes) if bytes.is_empty() => true,
            Open::Bytes(bytes) => tx.send(Ok(bytes)).await.is_ok(),
        }
    }
}

const CLAUSE_CHARS: usize = 8;

fn clauses(text: &str) -> Vec<String> {
    let all: Vec<char> = text.trim().chars().collect();
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut chars = 0_usize;
    for (index, &character) in all.iter().enumerate() {
        current.push(character);
        if !character.is_whitespace() {
            chars += 1;
        }
        let decimal = character == '.'
            && index > 0
            && all[index - 1].is_ascii_digit()
            && all.get(index + 1).is_some_and(char::is_ascii_digit);
        let full_stop = !decimal && matches!(character, '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';' | '\n');
        let long_pause = matches!(character, '，' | '、' | '：' | ',' | ':' | '—') && chars >= CLAUSE_CHARS;
        if full_stop || long_pause {
            push_clause(&mut pieces, std::mem::take(&mut current));
            chars = 0;
        }
    }
    push_clause(&mut pieces, current);
    pieces
}

pub(super) fn speakable(text: &str) -> Vec<String> {
    let mut pieces = clauses(text);
    if pieces.iter().any(|piece| has_han(piece)) {
        pieces.retain(|piece| has_han(piece));
    }
    pieces
}

fn has_han(text: &str) -> bool {
    text.chars().any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character))
}

fn push_clause(pieces: &mut Vec<String>, clause: String) {
    let spoken = clause.chars().any(|character| character.is_alphanumeric());
    if !spoken {
        if let Some(last) = pieces.last_mut() {
            last.push_str(&clause);
        }
        return;
    }
    const TOO_SHORT: usize = 4;
    if clause.trim().chars().count() < TOO_SHORT
        && let Some(last) = pieces.last_mut()
    {
        last.push_str(&clause);
        return;
    }
    pieces.push(clause.trim_start().to_owned());
}

async fn pump_events(response: reqwest::Response, tx: mpsc::Sender<Result<Vec<u8>, VoiceError>>) -> bool {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;

    let mut response = response;
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return true,
            Err(error) => {
                let _ = tx.send(Err(VoiceError::Backend(format!("reading tts: {error}")))).await;
                return false;
            }
        };
        pending.extend_from_slice(&chunk);
        while let Some(newline) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=newline).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(payload) = line.trim_end().strip_prefix("data:") else {
                continue;
            };
            let payload = payload.trim();
            if payload.is_empty() {
                continue;
            }
            if payload == "[DONE]" {
                return true;
            }
            let Ok(event) = serde_json::from_str::<serde_json::Value>(payload) else {
                continue;
            };
            let audio = event.get("audio").and_then(|audio| audio.get("data")).and_then(|data| data.as_str());
            match audio {
                Some(data) => match BASE64.decode(data) {
                    Ok(bytes) if !bytes.is_empty() => {
                        if tx.send(Ok(bytes)).await.is_err() {
                            return false;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let _ = tx
                            .send(Err(VoiceError::Backend(format!("tts sent audio that is not base64: {error}"))))
                            .await;
                        return false;
                    }
                },
                None => {
                    if event.get("finish_reason").is_some_and(|r| !r.is_null()) {
                        return true;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_cut_where_a_speaker_would_pause() {
        assert_eq!(clauses("好的，我这就过去。大概需要三秒钟。"), vec!["好的，我这就过去。", "大概需要三秒钟。"]);
        assert_eq!(clauses("你好"), vec!["你好"]);
        assert_eq!(clauses("往前走一米"), vec!["往前走一米"]);
    }

    #[test]
    fn an_english_reply_is_cut_at_the_same_marks() {
        assert_eq!(
            clauses("Right away. It takes about three seconds."),
            vec!["Right away.", "It takes about three seconds."]
        );
        assert_eq!(clauses("Hello"), vec!["Hello"]);
        assert_eq!(clauses("Go forward one metre"), vec!["Go forward one metre"]);
        assert_eq!(clauses("It moved 0.5 m"), vec!["It moved 0.5 m"], "a digit after the dot is not a sentence break");
    }

    #[test]
    fn a_long_clause_breaks_at_a_comma_and_a_fragment_does_not_get_its_own_request() {
        let long = "我现在沿着右边那条走廊过去，绕开桌子以后再往前一段距离就到门口了";
        let cut = clauses(long);
        assert!(cut.len() > 1, "{cut:?}");
        assert!(cut[0].ends_with('，'), "{cut:?}");
        let pieces = clauses("过去。！？");
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert!(pieces[0].starts_with("过去"));
    }

    #[test]
    fn a_telemetry_tail_is_not_read_aloud() {
        let reply = "做完了。pose   x=+0.004 y=+0.002 yaw=+0.60 rad  (odom, origin = power-on)";
        assert_eq!(speakable(reply), vec!["做完了。"]);
        let english = "Done. I moved half a metre forward.";
        assert_eq!(speakable(english), vec!["Done.", "I moved half a metre forward."]);
    }
}
