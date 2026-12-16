use std::sync::Arc;

use serde_json::{Value, json};

use crate::catalog;
use crate::tools::Tools;

mod history;
mod llm;
mod render;

pub use llm::{Call, Llm, Message, Reasoning};
pub use render::{Picture, pictures, render};

const MAX_STEPS: usize = 8;

#[derive(Debug, Clone)]
pub enum Event {
    Tool { name: String, args: Value },
    Result { name: String, text: String, failed: bool, pictures: Vec<Picture> },
    Reply(String),
    Failure(String),
    Notice(String),
}

pub struct Brain {
    llm: Llm,
    tools: Arc<Tools>,
    history: Vec<Value>,
    /// `Some(false)` once this session has been told the model cannot see. `None` is untried.
    vision: Option<bool>,
    /// The tools as this daemon can actually take them: a member it refuses is absent here.
    schema: Value,
}

impl std::fmt::Debug for Brain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Brain").field("model", &self.llm.model).field("history", &self.history.len()).finish()
    }
}

impl Brain {
    pub fn new(llm: Llm, tools: Arc<Tools>) -> Self {
        let mut history = vec![json!({ "role": "system", "content": preamble() })];
        history.shrink_to_fit();
        let vision = llm.vision();
        let schema = catalog::openai_tools(tools.speaks());
        Self { llm, tools, history, vision, schema }
    }

    /// One round trip, with the retry a text-only model costs: the pictures leave the history, the
    /// model is remembered as blind for the session, and the person is told why.
    async fn chat<F: FnMut(Event)>(&mut self, emit: &mut F) -> Result<Message, String> {
        let error = match self.llm.chat(&self.history, &self.schema).await {
            Ok(message) => return Ok(message),
            Err(error) => error,
        };
        if !error.about_images || self.vision == Some(false) {
            return Err(error.said);
        }
        self.vision = Some(false);
        self.history.retain(|message| !carries_pictures(message));
        emit(Event::Notice(format!(
            "{} cannot see pictures, so the frames stay on the page. `[llm] vision = \"off\"` skips the \
             failed attempt next time.",
            self.llm.model
        )));
        self.llm.chat(&self.history, &self.schema).await.map_err(|error| error.said)
    }

    pub fn describe(&self) -> String {
        self.llm.describe()
    }

    pub fn reset(&mut self) {
        self.history.truncate(1);
    }

    pub async fn ask(&mut self, utterance: &str) {
        self.ask_with(utterance, |_| {}).await
    }

    pub async fn ask_with<F: FnMut(Event)>(&mut self, utterance: &str, mut emit: F) {
        self.history.push(user_message(utterance));
        let mut nudged = false;

        for _ in 0..MAX_STEPS {
            let message = match self.chat(&mut emit).await {
                Ok(message) => message,
                Err(said) => {
                    self.history.truncate(self.history.len() - 1);
                    emit(Event::Failure(said));
                    return;
                }
            };

            if message.calls.is_empty() {
                let said = message.said.unwrap_or_default();
                if !nudged && self.tools.jobs().busy().await {
                    nudged = true;
                    self.history.push(json!({ "role": "assistant", "content": said }));
                    self.history.push(json!({
                        "role": "user",
                        "content": "A motion you started is still running. Call `wait` for its \
                                    result, or `cancel` it, before answering with words.",
                    }));
                    continue;
                }
                self.history.push(json!({ "role": "assistant", "content": said }));
                emit(Event::Reply(said));
                self.trim();
                return;
            }

            self.history.push(json!({
                "role": "assistant",
                "content": message.said,
                "tool_calls": message.calls.iter().map(|call| json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": call.args.to_string(),
                    },
                })).collect::<Vec<_>>(),
            }));

            let mut shots = Vec::new();
            for call in message.calls {
                emit(Event::Tool { name: call.name.clone(), args: call.args.clone() });
                let output = self.tools.call(&call.name, call.args).await;
                let images = output.images.len();
                let pictures = pictures(&output);
                emit(Event::Result {
                    name: call.name.clone(),
                    text: output.text.clone(),
                    failed: output.failed,
                    pictures: pictures.clone(),
                });
                let mut content = output.text;
                if images > 0 {
                    let note = if self.vision == Some(false) {
                        "not shown to you; the person sees them on the page"
                    } else {
                        "attached to this result"
                    };
                    content.push_str(&format!("\n[{images} image(s), {note}]"));
                }
                self.history.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": content,
                }));
                shots.extend(pictures);
            }
            if !shots.is_empty() && self.vision != Some(false) {
                self.history.push(pictures_message(&shots));
            }
        }

        let text = "I stopped: that was too many steps without an answer. Tell me again, or \
                    say something simpler."
            .to_owned();
        self.history.push(json!({ "role": "assistant", "content": text }));
        emit(Event::Reply(text));
        self.trim();
    }

    fn trim(&mut self) {
        history::trim(&mut self.history);
        history::mend(&mut self.history);
    }
}

fn preamble() -> String {
    format!(
        "You are the brain of a small four-legged robot duck. A person talks to you; you turn \
         what they said into one or two of the tools below, then answer them in the language \
         they used.\n\
         \n\
         How this robot works, and what it means for you:\n\
         - Motion tools are asynchronous: `goto`, `step`, `drive` and `scan` answer with a job id \
           immediately, then `wait` on that id gives the sentence with the numbers. The motion \
           runs while you can still talk about it, so start it, say what you are doing, and wait.
         - Every motion ends by itself — a destination, a duration, or a refusal. Nothing \
           keeps moving after you stop asking, so there is no such thing as forgetting to stop. \
           `cancel` ends a job early; `stop` ends everything and needs no job id.\n\
         - Each result says why it failed. Read that sentence; it usually names the fix. Do not \
           retry an identical call that just failed.\n\
         - `observe` is cheap and never moves the robot. Call it before acting when you have \
           not looked recently, and after anything that surprised you.\n\
         - Coordinates are metres in the odometry frame: origin where the duck woke up, x \
           forward along its heading at power-on, y to its left, yaw in radians turning left. \
           It drifts; it is consistent within a session, not across a power cycle.\n\
         - Skill names come from the duck, not from you. `observe` lists them. A name that is \
           not on that list will be refused.\n\
         - A tool can hand back pictures: `see` and `scan` do. They arrive in one message right \
           after the results, as images. They are what those tools saw, not something the person \
           sent, so look at them and carry on. A tool with no picture says why in its result.\n\
         - If the person is only chatting, just answer. Not every sentence wants a tool call.\n\
         - Your answer is spoken out loud by a voice, so keep it to a sentence or two. No \
           markdown, no lists, no coordinates unless someone asked for them: \"I walked half a \
           metre and the way ahead is clear\" is a good answer, \"ended at x=0.25, y=-0.54\" is \
           not.\n\
         - Answer in the language you were spoken to in. A Chinese question gets a Chinese \
           answer even though these instructions are English.\n\
         \n\
         One motion at a time. Start it, `wait` for it, then look again before deciding the next \
         action — a plan made from a stale pose walks into walls.\n\
         \n\
         The tools: {}.",
        catalog::names().join(", ")
    )
}

/// The pictures a turn's tools handed back, as one message the model can see them in.
///
/// A tool reply's content is text, and stays text: an OpenAI-compatible server takes pixels in a
/// `user` message. So the pictures follow the replies they belong to, in one message after all of
/// them — one message per call would sit between two `tool` replies, and `history::mend` only
/// keeps a turn whose replies are contiguous.
/// The only kind of message this loop puts pixels in.
fn carries_pictures(message: &Value) -> bool {
    message["role"] == "user" && message["content"].is_array()
}

fn pictures_message(pictures: &[Picture]) -> Value {
    let mut parts: Vec<Value> = Vec::with_capacity(pictures.len() + 1);
    parts.push(json!({
        "type": "text",
        "text": format!(
            "{} picture(s) the tools above returned. They are what those tools saw.",
            pictures.len()
        ),
    }));
    for picture in pictures {
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:{};base64,{}", picture.mime, picture.data_base64) },
        }));
    }
    json!({ "role": "user", "content": parts })
}

fn user_message(utterance: &str) -> Value {
    let content = match language_hint(utterance) {
        Some(language) => format!("{utterance}\n\n(That message was {language}. Answer in {language}.)"),
        None => utterance.to_owned(),
    };
    json!({ "role": "user", "content": content })
}

fn language_hint(utterance: &str) -> Option<&'static str> {
    let han = utterance.chars().any(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}'));
    han.then_some("Chinese")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chinese_message_asks_for_a_chinese_answer() {
        assert_eq!(language_hint("往前走半米"), Some("Chinese"));
        assert_eq!(language_hint("walk half a metre"), None);
        assert_eq!(language_hint("0.5 m"), None);
        assert_eq!(language_hint("走 0.5 m"), Some("Chinese"));
    }

    #[test]
    fn an_english_message_asks_for_nothing() {
        assert_eq!(language_hint("go forward half a metre"), None);
        assert_eq!(language_hint("turn around and face me"), None);
        assert_eq!(language_hint("what can you see?"), None);
    }

    #[test]
    fn a_language_hint_stays_in_the_user_message() {
        let message = user_message("往前走半米");
        assert_eq!(message["role"], json!("user"));
        let content = message["content"].as_str().expect("text content");
        assert!(content.starts_with("往前走半米"), "{message}");
        assert!(content.contains("Answer in Chinese"), "{message}");

        let plain = user_message("walk half a metre");
        assert_eq!(plain["content"], json!("walk half a metre"));
    }

    #[test]
    fn pictures_reach_the_model_as_images_not_a_count() {
        let pictures = [
            Picture { mime: "image/png".into(), data_base64: "AAAA".into() },
            Picture { mime: "image/jpeg".into(), data_base64: "BBBB".into() },
        ];
        let message = pictures_message(&pictures);
        assert_eq!(message["role"], json!("user"));
        let parts = message["content"].as_array().expect("content parts");
        assert_eq!(parts.len(), 3, "a line of words and one part per picture: {message}");
        assert_eq!(parts[1]["type"], json!("image_url"));
        assert_eq!(parts[1]["image_url"]["url"], json!("data:image/png;base64,AAAA"));
        assert_eq!(parts[2]["image_url"]["url"], json!("data:image/jpeg;base64,BBBB"));
    }

    #[test]
    fn the_preamble_names_every_tool() {
        let text = preamble();
        for name in catalog::names() {
            assert!(text.contains(name), "the model is never told about `{name}`");
        }
    }

    #[test]
    fn the_preamble_says_the_answer_is_spoken_and_in_their_language() {
        let text = preamble();
        assert!(
            text.contains("spoken out loud"),
            "a model that does not know it is being spoken to writes a report with coordinates \
             in it, and the duck reads the coordinates out"
        );
        assert!(
            text.contains("language you were spoken to in"),
            "the instructions are English, so English instructions are what comes back"
        );
    }
}
