use crate::catalog;
use crate::tools::Tools;
use serde_json::{Value, json};
use std::sync::Arc;
mod history;
mod llm;
mod render;
pub use llm::{Call, Llm, Message, Reasoning};
pub use render::{Picture, pictures, render};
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
    vision: Option<bool>,
    schema: Value,
}
impl std::fmt::Debug for Brain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Brain").field("model", &self.llm.model).field("history", &self.history.len()).finish()
    }
}
impl Brain {
    /// Rules precede `SOUL.md`: personality is appended after operating constraints.
    pub fn new(llm: Llm, tools: Arc<Tools>, soul: Option<&str>) -> Self {
        let mut history = vec![json!({ "role": "system", "content": preamble(soul) })];
        history.shrink_to_fit();
        let (vision, schema) = (llm.vision(), catalog::openai_tools());
        Self { llm, tools, history, vision, schema }
    }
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
            "{} cannot see pictures, so frames stay on the page. `[llm] vision = \"off\"` skips the failed attempt next time.",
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
        tracing::debug!(model = %self.llm.model, chars = utterance.chars().count(), "think turn started");
        self.history.push(json!({ "role": "user", "content": utterance }));
        let mut nudged = false;
        for _ in 0..self.llm.max_steps() {
            let message = match self.chat(&mut emit).await {
                Ok(message) => message,
                Err(said) => {
                    tracing::debug!(model = %self.llm.model, error = %said, "think turn failed");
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
                    self.history.push(json!({ "role": "user", "content": "A motion you started is still running. Call `wait` for its result, or `cancel` it, before answering with words." }));
                    continue;
                }
                self.history.push(json!({ "role": "assistant", "content": said }));
                tracing::debug!(chars = said.chars().count(), "think reply");
                emit(Event::Reply(said));
                self.trim();
                return;
            }
            self.history.push(json!({ "role": "assistant", "content": message.said, "tool_calls": message.calls.iter().map(|call| json!({ "id": call.id, "type": "function", "function": { "name": call.name, "arguments": call.args.to_string() }, })).collect::<Vec<_>>() }));
            let mut shots = Vec::new();
            for call in message.calls {
                tracing::debug!(tool = %call.name, "tool call");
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
                self.history.push(json!({ "role": "tool", "tool_call_id": call.id, "content": content }));
                shots.extend(pictures);
            }
            if !shots.is_empty() && self.vision != Some(false) {
                self.history.push(pictures_message(&shots));
            }
        }
        let text =
            "I stopped: that was too many steps without an answer. Tell me again, or say something simpler.".to_owned();
        self.history.push(json!({ "role": "assistant", "content": text }));
        emit(Event::Reply(text));
        self.trim();
    }
    fn trim(&mut self) {
        history::trim(&mut self.history);
        history::mend(&mut self.history);
    }
}
fn preamble(soul: Option<&str>) -> String {
    let mut text = "You are the brain of a small robot duck. Use tools when needed, then answer briefly.\n- Motion tools return a job id; wait for the result, observe before deciding, and use `cancel`/`stop` to end motion.\n- Tool failures explain why: do not retry unchanged. `observe` is cheap and gives skill names.\n- Coordinates are metres in odometry: origin at wake-up, x forward, y left, yaw counter-clockwise.\n- `see`/`scan` pictures are tool output, not messages from the person.\n- Chat without tools when no action is needed. Answers are spoken aloud: one or two plain sentences, no markdown or raw coordinates unless asked.\n- Reply in the language the person used, even though these instructions are in English." .to_owned();
    if let Some(soul) = soul.map(str::trim).filter(|s| !s.is_empty()) {
        text.push_str("\n\n## Personality — SOUL.md\n\n");
        text.push_str("This file shapes your voice and style; the robot rules above still come first.\n\n");
        text.push_str(soul);
    }
    text
}
fn carries_pictures(message: &Value) -> bool {
    message["role"] == "user" && message["content"].is_array()
}
fn pictures_message(pictures: &[Picture]) -> Value {
    let mut parts: Vec<Value> = Vec::with_capacity(pictures.len() + 1);
    parts.push(json!({ "type": "text", "text": format!("{} picture(s) the tools above returned. They are what those tools saw.", pictures.len()) }));
    for picture in pictures {
        parts.push(json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{}", picture.mime, picture.data_base64) } }));
    }
    json!({ "role": "user", "content": parts })
}
#[cfg(test)]
mod tests {
    use super::*;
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
    fn the_preamble_says_the_answer_is_spoken_and_in_their_language() {
        let text = preamble(None);
        assert!(
            text.contains("spoken aloud"),
            "a model that does not know it is being spoken to writes a report with coordinates \
             in it, and the duck reads the coordinates out"
        );
        assert!(
            text.contains("language the person used"),
            "the instructions are English, so English instructions are what comes back"
        );
    }
    #[test]
    fn a_soul_file_is_part_of_the_system_prompt() {
        assert!(!preamble(None).contains("SOUL.md"));
        assert!(!preamble(Some("   ")).contains("SOUL.md"));
        let text = preamble(Some("  Be blunt and a little funny.  "));
        assert!(text.contains("## Personality — SOUL.md"), "{text}");
        assert!(text.ends_with("Be blunt and a little funny."), "{text}");
    }
}
