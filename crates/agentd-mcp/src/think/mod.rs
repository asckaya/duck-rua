//! The loop that runs here, for a duck that brings its own brain.
//!
//! `serve --mcp` hands the tools to somebody else's agent. This hands them to a chat
//! completion: one turn in, a sequence of tool calls and a sentence out. Everything the model
//! is allowed to do it does through [`Tools`], so the guards, the deadman and the frames are
//! the same ones a person at a keyboard gets — the model is not a privileged operator, it is
//! another client.
//!
//! Two decisions worth knowing before reading further:
//!
//! - **Receding horizon.** The model is asked for *one* action per reply, and is told to look
//!   again between actions. Long plans made from a stale pose are how a walking robot ends up
//!   inside a wall; a plan re-made from a fresh observation is only as wrong as the observation.
//! - **No framework.** The wire format is a `POST` with `tools` and a JSON reply. A router
//!   library would be a dependency that decides for us when to retry, how to trim context and
//!   what a tool call looks like — and all three of those are decisions this project would
//!   rather make in one file that can be read in a sitting.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::catalog;
use crate::tools::Tools;

mod history;
mod llm;
mod render;

pub use llm::{Call, Llm, Message};
pub use render::{Picture, pictures, render};

/// How many times one utterance may call a tool before the loop stops it.
///
/// A model that has not converged after this many observations is not going to, and the
/// alternative to stopping is a robot that keeps nudging itself around a room on its own.
const MAX_STEPS: usize = 8;

/// What the loop reports while it works, so a page or a terminal can show progress instead of
/// a spinner.
#[derive(Debug, Clone)]
pub enum Event {
    /// The model is about to do something.
    Tool { name: String, args: Value },
    /// What that produced, in the same words the tool returned.
    Result {
        name: String,
        text: String,
        failed: bool,
        pictures: Vec<Picture>,
    },
    /// The model's answer to the person.
    Reply(String),
    /// The loop stopped because something is wrong — not because the duck refused.
    Failure(String),
}

/// A conversation with a robot at the other end of it.
pub struct Brain {
    llm: Llm,
    tools: Arc<Tools>,
    history: Vec<Value>,
}

impl std::fmt::Debug for Brain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Brain")
            .field("model", &self.llm.model)
            .field("history", &self.history.len())
            .finish()
    }
}

impl Brain {
    pub fn new(llm: Llm, tools: Arc<Tools>) -> Self {
        let mut history = vec![json!({ "role": "system", "content": preamble() })];
        history.shrink_to_fit();
        Self {
            llm,
            tools,
            history,
        }
    }

    pub fn describe(&self) -> String {
        self.llm.describe()
    }

    /// Forget the conversation, keep the briefing.
    pub fn reset(&mut self) {
        self.history.truncate(1);
    }

    /// Answer one utterance, calling tools as needed, reporting as it goes.
    ///
    /// `emit` is called synchronously between steps so a caller can stream progress without
    /// having to reason about ordering afterwards.
    pub async fn ask(&mut self, utterance: &str) {
        self.ask_with(utterance, |_| {}).await
    }

    pub async fn ask_with<F: FnMut(Event)>(&mut self, utterance: &str, mut emit: F) {
        // The instruction in the preamble is a standing one and models drift off it after a
        // few turns. A per-turn line costs one sentence and is right where the answer is
        // being written.
        if let Some(language) = language_hint(utterance) {
            self.history.push(json!({
                "role": "system",
                "content": format!("That last message was {language}. Answer in {language}."),
            }));
        }
        self.history
            .push(json!({ "role": "user", "content": utterance }));
        let mut nudged = false;

        for _ in 0..MAX_STEPS {
            let message = match self.llm.chat(&self.history).await {
                Ok(message) => message,
                Err(error) => {
                    // Do not leave a half-finished turn in the transcript: the next one would
                    // start by answering an unanswerable question.
                    self.history.truncate(self.history.len() - 1);
                    emit(Event::Failure(error));
                    return;
                }
            };

            if message.calls.is_empty() {
                let said = message.said.unwrap_or_default();
                // A reply while a motion is still running orphans it: the duck keeps walking,
                // the person hears a sentence with no numbers in it, and the next question can
                // queue a second motion behind an invisible first one. Ask once for `wait`.
                if !nudged && self.tools.jobs().busy().await {
                    nudged = true;
                    self.history
                        .push(json!({ "role": "assistant", "content": said }));
                    self.history.push(json!({
                        "role": "user",
                        "content": "A motion you started is still running. Call `wait` for its \
                                    result, or `cancel` it, before answering with words.",
                    }));
                    continue;
                }
                self.history
                    .push(json!({ "role": "assistant", "content": said }));
                emit(Event::Reply(said));
                self.trim();
                return;
            }

            // The assistant turn that asked for the tools, echoed back verbatim so the ids in
            // the tool results match something.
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

            for call in message.calls {
                emit(Event::Tool {
                    name: call.name.clone(),
                    args: call.args.clone(),
                });
                let output = self.tools.call(&call.name, call.args).await;
                let images = output.images.len();
                emit(Event::Result {
                    name: call.name.clone(),
                    text: output.text.clone(),
                    failed: output.failed,
                    pictures: pictures(&output),
                });
                let mut content = output.text;
                if images > 0 {
                    // The model cannot see them here; saying how many there were is enough
                    // for it to know the answer came from a picture rather than a sensor.
                    content.push_str(&format!("\n[{images} image(s) attached to this result]"));
                }
                self.history.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": content,
                }));
            }
        }

        let text = "I stopped: that was too many steps without an answer. Tell me again, or \
                    say something simpler."
            .to_owned();
        self.history
            .push(json!({ "role": "assistant", "content": text }));
        emit(Event::Reply(text));
        self.trim();
    }

    /// Keep the briefing and the recent conversation; drop the middle.
    fn trim(&mut self) {
        history::trim(&mut self.history);
        history::mend(&mut self.history);
    }
}

/// What the model knows about being a duck before anyone says anything.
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

/// Which language a message is in, when the script makes it obvious.
///
/// Only the case that has actually gone wrong: Chinese speech arriving from a browser's
/// recogniser and coming back as English. Everything else is left to the model.
fn language_hint(utterance: &str) -> Option<&'static str> {
    let han = utterance
        .chars()
        .any(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}'));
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
        // Mixed input follows the script the person actually typed in.
        assert_eq!(language_hint("走 0.5 m"), Some("Chinese"));
    }

    /// English needs no hint: the instructions are English, so a model already answers in it.
    #[test]
    fn an_english_message_asks_for_nothing() {
        assert_eq!(language_hint("go forward half a metre"), None);
        assert_eq!(language_hint("turn around and face me"), None);
        assert_eq!(language_hint("what can you see?"), None);
    }

    #[test]
    fn the_preamble_names_every_tool() {
        let text = preamble();
        for name in catalog::names() {
            assert!(
                text.contains(name),
                "the model is never told about `{name}`"
            );
        }
    }

    /// The two things the first real conversation got wrong. Both are things a model cannot
    /// guess about this robot: it does not know that its answer is read out loud, and it does
    /// not know that a Chinese household expects Chinese back.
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
