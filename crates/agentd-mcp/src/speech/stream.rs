use agentd_core::voice::{BoxFuture, VoiceError};
use tokio::sync::mpsc;

use super::{Backend, HttpTts};

/// How many clauses may be waiting on the speech server at once.
pub(super) const LOOKAHEAD: usize = 2;

/// One clause, being fetched into its own channel so the consumer can keep the order.
///
/// `opened` is for the first clause, whose request is made before the response body starts so a
/// missing server is an error the caller can still report rather than a stream that never speaks.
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

/// One answer from the speech server.
pub(super) enum Open {
    /// `text/event-stream`, audio in `audio.data` events.
    Events(reqwest::Response),
    /// Bare `s16le`, delivered whole.
    Bytes(Vec<u8>),
}

impl HttpTts {
    /// One request whose answer is either an event stream or bare samples.
    pub(super) fn open<'a>(&'a self, text: &'a str) -> BoxFuture<'a, Result<Open, VoiceError>> {
        Box::pin(async move {
            let body = serde_json::json!({
                "model": self.backend.model,
                "input": text,
                "voice": self.voice,
                // The streaming dialect is bare samples by definition: a container that arrives
                // in pieces has no length in its header and no reader that will take it. The
                // configured format is what the buffered path asks for.
                "response_format": "pcm",
                "stream": true,
            });
            // No whole-request timeout: a long sentence is a long download, and cutting it at
            // thirty seconds would truncate the answer rather than fail it.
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
            // A server that answered the pcm request with bare samples and no events — fine.
            // One that answered with a container cannot be spliced into a stream of samples.
            let raw = content_type.starts_with("audio/pcm")
                || content_type.starts_with("audio/l16")
                || content_type.starts_with("application/octet-stream")
                || content_type.is_empty();
            let bytes = crate::fetch::capped(response, "the speech server")
                .await
                .map_err(VoiceError::Backend)?;
            if !raw {
                return Err(VoiceError::Backend(format!(
                    "the speech server answered `{content_type}` for a pcm stream; \
                     it cannot be played as it arrives"
                )));
            }
            Ok(Open::Bytes(bytes))
        })
    }

    /// Hand one answer to the listener. `false` means it stopped listening.
    pub(super) async fn forward(
        &self,
        open: Open,
        tx: &mpsc::Sender<Result<Vec<u8>, VoiceError>>,
    ) -> bool {
        match open {
            Open::Events(response) => pump_events(response, tx.clone()).await,
            Open::Bytes(bytes) if bytes.is_empty() => true,
            Open::Bytes(bytes) => tx.send(Ok(bytes)).await.is_ok(),
        }
    }
}

/// How long a clause may get before a comma is as good a break as a full stop.
///
/// Eight characters is about two seconds of speech, which this engine synthesises in two and a
/// half — just inside the playback of the clause before it. Larger and the first audible syllable
/// waits on a sentence nobody is saying yet; smaller and the server spends more time starting
/// requests than making sound.
const CLAUSE_CHARS: usize = 8;

/// A reply, cut where a speaker would pause.
///
/// Splitting is what makes a non-streaming server tolerable: the engine's 1.34 real-time factor
/// is paid per clause, and the first clause is short. A two-character fragment is not worth a
/// request, so it stays attached to its neighbour.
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
        // `.` is a full stop in English and a decimal point in `x=+0.004` and `v0.24.2`. Both turn
        // up in the same answer, so the dot between two digits is the one that is not a break.
        let decimal = character == '.'
            && index > 0
            && all[index - 1].is_ascii_digit()
            && all.get(index + 1).is_some_and(char::is_ascii_digit);
        let full_stop = !decimal
            && matches!(
                character,
                '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';' | '\n'
            );
        let long_pause =
            matches!(character, '，' | '、' | '：' | ',' | ':' | '—') && chars >= CLAUSE_CHARS;
        if full_stop || long_pause {
            push_clause(&mut pieces, std::mem::take(&mut current));
            chars = 0;
        }
    }
    push_clause(&mut pieces, current);
    pieces
}

/// The clauses worth saying out loud.
///
/// A model that ends its answer with the telemetry it just read — `pose x=… (odom, origin =
/// power-on)` — is answering the question and then pasting a log. Speaking that is nineteen
/// seconds of "x equals plus zero point zero zero four". So when the answer is in Chinese, the
/// pieces with no Chinese in them are the ones that are not speech.
pub(super) fn speakable(text: &str) -> Vec<String> {
    let mut pieces = clauses(text);
    if pieces.iter().any(|piece| has_han(piece)) {
        pieces.retain(|piece| has_han(piece));
    }
    pieces
}

/// Whether a piece contains a Chinese character — the test for "this is prose, not a log line".
fn has_han(text: &str) -> bool {
    text.chars()
        .any(|character| ('\u{4e00}'..='\u{9fff}').contains(&character))
}

/// Add a clause, folded into the previous one when it is too short to be worth a request.
fn push_clause(pieces: &mut Vec<String>, clause: String) {
    let spoken = clause.chars().any(|character| character.is_alphanumeric());
    if !spoken {
        // Punctuation on its own — a stray `。` after a split — is not a syllable.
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
    // Chinese clauses carry no spaces, English ones start with one after a full stop. The engine
    // does not care, but a log full of `" I moved…"` reads like a bug.
    pieces.push(clause.trim_start().to_owned());
}

/// Read the speech server's event stream and hand its audio on as it lands.
///
/// Line-buffered by hand rather than with an SSE client crate: the payload here is one field of
/// one event, and a dependency that also parses retries, ids and comments would be a second
/// protocol to keep honest.
async fn pump_events(
    response: reqwest::Response,
    tx: mpsc::Sender<Result<Vec<u8>, VoiceError>>,
) -> bool {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;

    let mut response = response;
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return true,
            Err(error) => {
                let _ = tx
                    .send(Err(VoiceError::Backend(format!("reading tts: {error}"))))
                    .await;
                return false;
            }
        };
        pending.extend_from_slice(&chunk);
        // Whole lines only: a JSON event cut in half is a parse error, not a short sentence.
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
            let audio = event
                .get("audio")
                .and_then(|audio| audio.get("data"))
                .and_then(|data| data.as_str());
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
                            .send(Err(VoiceError::Backend(format!(
                                "tts sent audio that is not base64: {error}"
                            ))))
                            .await;
                        return false;
                    }
                },
                // `audio: null` with a finish reason is how the server says the sentence ended.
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
        assert_eq!(
            clauses("好的，我这就过去。大概需要三秒钟。"),
            vec!["好的，我这就过去。", "大概需要三秒钟。"]
        );
        assert_eq!(clauses("你好"), vec!["你好"]);
        // No punctuation at all is still one clause: there is nowhere to break without
        // inventing a boundary the speaker did not make.
        assert_eq!(clauses("往前走一米"), vec!["往前走一米"]);
    }

    /// The same rules for an English answer. `CLAUSE_CHARS` counts characters, not words, so an
    /// English clause of the same length is a shorter sentence — which is the right direction for
    /// speech: English packs more words into the same characters.
    #[test]
    fn an_english_reply_is_cut_at_the_same_marks() {
        assert_eq!(
            clauses("Right away. It takes about three seconds."),
            vec!["Right away.", "It takes about three seconds."]
        );
        assert_eq!(clauses("Hello"), vec!["Hello"]);
        assert_eq!(
            clauses("Go forward one metre"),
            vec!["Go forward one metre"]
        );
        // A decimal point is not a full stop, and neither is a version number.
        assert_eq!(
            clauses("It moved 0.5 m"),
            vec!["It moved 0.5 m"],
            "a digit after the dot is not a sentence break"
        );
    }

    #[test]
    fn a_long_clause_breaks_at_a_comma_and_a_fragment_does_not_get_its_own_request() {
        let long = "我现在沿着右边那条走廊过去，绕开桌子以后再往前一段距离就到门口了";
        let cut = clauses(long);
        assert!(cut.len() > 1, "{cut:?}");
        assert!(cut[0].ends_with('，'), "{cut:?}");
        // `。` alone after a break is not worth a synthesis request.
        let pieces = clauses("过去。！？");
        assert_eq!(pieces.len(), 1, "{pieces:?}");
        assert!(pieces[0].starts_with("过去"));
    }

    #[test]
    fn a_telemetry_tail_is_not_read_aloud() {
        let reply = "做完了。pose   x=+0.004 y=+0.002 yaw=+0.60 rad  (odom, origin = power-on)";
        assert_eq!(speakable(reply), vec!["做完了。"]);
        // An answer that is English throughout is still an answer: the rule is about the log
        // lines a Chinese reply grows, not about refusing to speak English. A `.` between digits
        // is not a clause break — it is the decimal point in `x=+0.004`.
        let english = "Done. I moved half a metre forward.";
        assert_eq!(
            speakable(english),
            vec!["Done.", "I moved half a metre forward."]
        );
    }
}
