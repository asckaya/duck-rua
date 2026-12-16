use serde_json::{Value, json};
use std::time::Duration;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reasoning {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Ultra,
    Max,
}
impl Reasoning {
    pub const ALL: [Reasoning; 8] = [
        Reasoning::Off,
        Reasoning::Minimal,
        Reasoning::Low,
        Reasoning::Medium,
        Reasoning::High,
        Reasoning::XHigh,
        Reasoning::Ultra,
        Reasoning::Max,
    ];
    pub fn parse(text: &str) -> Result<Self, String> {
        match text.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Ok(Reasoning::Off),
            "minimal" => Ok(Reasoning::Minimal),
            "low" => Ok(Reasoning::Low),
            "medium" => Ok(Reasoning::Medium),
            "high" => Ok(Reasoning::High),
            "xhigh" => Ok(Reasoning::XHigh),
            "ultra" => Ok(Reasoning::Ultra),
            "max" => Ok(Reasoning::Max),
            _ => Err(format!(
                "`{text}` is not a reasoning level. Use one of: {}",
                Reasoning::ALL.map(Reasoning::effort).join(", ")
            )),
        }
    }
    pub fn effort(self) -> &'static str {
        match self {
            Reasoning::Off => "none",
            Reasoning::Minimal => "minimal",
            Reasoning::Low => "low",
            Reasoning::Medium => "medium",
            Reasoning::High => "high",
            Reasoning::XHigh => "xhigh",
            Reasoning::Ultra => "ultra",
            Reasoning::Max => "max",
        }
    }
}
#[derive(serde::Serialize)]
struct ChatBody<'a> {
    model: &'a str,
    messages: &'a [Value],
    tools: &'a Value,
    tool_choice: &'a str,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
}
#[derive(Debug, Clone)]
pub struct Llm {
    pub base_url: String,
    pub model: String,
    key: Option<String>,
    reasoning: Option<Reasoning>,
    vision: Option<bool>,
    max_steps: usize,
    client: reqwest::Client,
}
impl Llm {
    pub fn from_config(
        config: &agentd_config::Config,
        base: Option<String>,
        model: Option<String>,
    ) -> Result<Option<Self>, String> {
        let chose = |given: Option<String>, saved: &str| {
            given.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| saved.to_owned())
        };
        let (base_url, model) = (chose(base, &config.llm.base), chose(model, &config.llm.model));
        if base_url.trim().is_empty() || model.trim().is_empty() {
            return Ok(None);
        }
        let reasoning = match config.llm.reasoning.trim() {
            "" => None,
            asked => Some(Reasoning::parse(asked).map_err(|said| format!("[llm] reasoning: {said}"))?),
        };
        Ok(Some(
            Self::new(base_url, model, config.llm.key.clone().filter(|k| !k.is_empty()))
                .with_reasoning(reasoning)
                .with_max_steps(config.llm.max_steps),
        ))
    }
    pub fn new(base_url: impl Into<String>, model: impl Into<String>, key: Option<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            model: model.into(),
            key: key.filter(|k| !k.is_empty()),
            reasoning: None,
            vision: None,
            max_steps: agentd_config::DEFAULT_MAX_STEPS,
            client: reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build().expect("LLM HTTP client configuration"),
        }
    }
    pub fn with_reasoning(mut self, reasoning: Option<Reasoning>) -> Self {
        self.reasoning = reasoning;
        self
    }
    pub fn reasoning(&self) -> Option<Reasoning> {
        self.reasoning
    }
    pub fn with_vision(mut self, vision: Option<bool>) -> Self {
        self.vision = vision;
        self
    }
    pub fn vision(&self) -> Option<bool> {
        self.vision
    }
    pub fn with_max_steps(mut self, max_steps: usize) -> Self {
        self.max_steps = max_steps.max(1);
        self
    }
    pub fn max_steps(&self) -> usize {
        self.max_steps.max(1)
    }
    pub async fn ping(&self) -> Result<String, String> {
        let body = json!({ "model": self.model, "messages": [ { "role": "system", "content": "Reply with the single word: ready" }, { "role": "user", "content": "ready?" } ], "max_tokens": 8, "temperature": 0.0 });
        let mut request = self.client.post(format!("{}/chat/completions", self.base_url));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response =
            request.json(&body).send().await.map_err(|e| format!("could not reach {}: {e}", self.base_url))?;
        let status = response.status();
        let text = crate::fetch::capped(response, "the model")
            .await
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        if !status.is_success() {
            return Err(format!("{status}: {}", text.lines().next().unwrap_or("no reply body")));
        }
        let value: Value = serde_json::from_str(&text).map_err(|e| format!("the reply was not JSON: {e}"))?;
        let said = value["choices"][0]["message"]["content"].as_str().unwrap_or_default().trim().to_owned();
        if said.is_empty() {
            return Err(format!("{} answered with no content", self.model));
        }
        Ok(said)
    }
    pub fn describe(&self) -> String {
        format!("{} via {}", self.model, self.base_url)
    }
    pub(super) async fn chat(&self, messages: &[Value], tools: &Value) -> Result<Message, ChatError> {
        let body = ChatBody {
            model: &self.model,
            messages,
            tools,
            tool_choice: "auto",
            temperature: 0.2,
            reasoning_effort: self.reasoning.map(Reasoning::effort),
        };
        let started = std::time::Instant::now();
        let mut request = self.client.post(format!("{}/chat/completions", self.base_url));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response = request.json(&body).send().await.map_err(|e| {
            tracing::debug!(model = %self.model, error = %e, "llm request failed");
            ChatError { said: format!("could not reach the model: {e}"), about_images: false }
        })?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| ChatError { said: format!("the model's reply was unreadable: {e}"), about_images: false })?;
        if !status.is_success() {
            tracing::debug!(model = %self.model, %status, elapsed_ms = started.elapsed().as_millis() as u64, "llm rejected request");
            return Err(ChatError {
                about_images: status.is_client_error() && blames_images(&text),
                said: format!("the model answered {status}: {}", first_line(&text)),
            });
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| ChatError { said: format!("the model's reply was not JSON: {e}"), about_images: false })?;
        let message = interpret(&value).map_err(|said| ChatError { said, about_images: false })?;
        tracing::debug!(model = %self.model, calls = message.calls.len(), has_text = message.said.is_some(), elapsed_ms = started.elapsed().as_millis() as u64, "llm reply");
        Ok(message)
    }
}
#[derive(Debug, Clone)]
pub struct ChatError {
    pub said: String,
    pub about_images: bool,
}
fn blames_images(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    ["image", "vision", "multimodal", "media", "picture"].iter().any(|w| lower.contains(w))
}
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub said: Option<String>,
    pub calls: Vec<Call>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub args: Value,
}
fn interpret(value: &Value) -> Result<Message, String> {
    let message = value
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .ok_or_else(|| format!("no message in the reply: {}", first_line(&value.to_string())))?;
    let said =
        message.get("content").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
    let mut calls = Vec::new();
    if let Some(items) = message.get("tool_calls").and_then(Value::as_array) {
        for item in items {
            let function = item.get("function").unwrap_or(item);
            let Some(name) = function.get("name").and_then(Value::as_str) else {
                continue;
            };
            let args = match function.get("arguments") {
                Some(Value::String(text)) if text.trim().is_empty() => Value::Null,
                Some(Value::String(text)) => {
                    serde_json::from_str(text).unwrap_or_else(|_| json!({ "__unparsed": text }))
                }
                Some(other) => other.clone(),
                None => Value::Null,
            };
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("call_{}", calls.len()));
            calls.push(Call { id, name: name.to_owned(), args });
        }
    }
    Ok(Message { said, calls })
}
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    fn completion(message: Value) -> Value {
        json!({ "choices": [{ "message": message }] })
    }
    #[test]
    fn a_plain_answer_has_no_calls() {
        let message = interpret(&completion(json!({ "content": "  hello  " }))).expect("parsed");
        assert_eq!(message.said.as_deref(), Some("hello"));
        assert!(message.calls.is_empty());
    }
    #[test]
    fn arguments_arrive_as_a_string_and_are_decoded() {
        let message = interpret(&completion(json!({
            "content": null,
            "tool_calls": [{
                "id": "call_1",
                "type": "function",
                "function": { "name": "goto", "arguments": "{\"x\":1.5,\"y\":0.0}" }
            }]
        })))
        .expect("parsed");
        assert_eq!(message.calls.len(), 1);
        assert_eq!(message.calls[0].name, "goto");
        assert_eq!(message.calls[0].args["x"], 1.5);
        assert!(message.said.is_none(), "null content is not an empty answer");
    }
    #[test]
    fn arguments_arriving_as_an_object_are_accepted_too() {
        let message = interpret(&completion(json!({
            "tool_calls": [{ "function": { "name": "say", "arguments": {"tag": "greet"} } }]
        })))
        .expect("parsed");
        assert_eq!(message.calls[0].args["tag"], "greet");
        assert_eq!(message.calls[0].id, "call_0", "no id still needs one");
    }
    #[test]
    fn broken_pointers_do_not_lose_the_turn() {
        let message = interpret(&completion(json!({
            "tool_calls": [{ "function": { "name": "act", "arguments": "{not json" } }]
        })))
        .expect("parsed");
        assert_eq!(message.calls[0].name, "act");
        assert_eq!(message.calls[0].args["__unparsed"], "{not json");
    }
    #[test]
    fn a_reply_without_a_message_says_so_in_one_line() {
        let error = interpret(&json!({"error": "rate limited"})).expect_err("not a completion");
        assert!(error.starts_with("no message in the reply"), "{error}");
    }
    #[test]
    fn a_level_is_the_wire_word_and_off_is_none() {
        assert_eq!(Reasoning::parse("OFF").expect("off").effort(), "none");
        assert_eq!(Reasoning::parse(" high ").expect("high").effort(), "high");
        assert_eq!(Reasoning::parse("xhigh").expect("xhigh").effort(), "xhigh");
        let said = Reasoning::parse("bogus").expect_err("unknown level");
        assert!(said.contains("minimal, low, medium, high"), "{said}");
    }
    #[test]
    fn a_refusal_about_pictures_is_recognised_and_others_are_not() {
        assert!(blames_images("400: this model does not support image input"));
        assert!(blames_images("{\"error\":\"multimodal input is not enabled\"}"));
        assert!(!blames_images("429: rate limited"));
        assert!(!blames_images("400: tool_choice must be auto"));
    }
    #[test]
    fn the_request_says_nothing_about_thinking_unless_asked() {
        let messages = vec![json!({ "role": "user", "content": "hi" })];
        let body = |reasoning_effort: Option<&'static str>| {
            serde_json::to_value(ChatBody {
                model: "m",
                messages: &messages,
                tools: &json!([]),
                tool_choice: "auto",
                temperature: 0.2,
                reasoning_effort,
            })
            .expect("json")
        };
        assert!(body(None).get("reasoning_effort").is_none(), "absent is not the same as none");
        assert_eq!(body(Some("none"))["reasoning_effort"], "none");
        assert_eq!(body(Some("high"))["reasoning_effort"], "high");
    }
}
