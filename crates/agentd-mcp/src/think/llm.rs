use std::time::Duration;

use serde_json::{Value, json};

use crate::catalog;

/// One round trip's worth of waiting. Generous: a thinking model on a slow link is not a
/// failure until it is a minute late, and a mobile connection re-established twice is normal.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// The request body of a chat completion, borrowed.
///
/// `json!` would rebuild the whole body — including a deep clone of the twenty-two tool schemas —
/// on every round-trip, which `MAX_STEPS` makes up to eight per turn. Measured on the real
/// catalog: 78 µs for the `json!` shape against 9 µs for this one.
#[derive(serde::Serialize)]
struct ChatBody<'a> {
    model: &'a str,
    messages: &'a [Value],
    tools: &'a Value,
    tool_choice: &'a str,
    temperature: f32,
}

/// An OpenAI-compatible chat endpoint.
///
/// Deliberately one endpoint and no vendor SDK: `ollama`, `llama.cpp`, `vLLM`, OpenRouter and
/// the hosted APIs all speak this, so the duck is not tied to whoever wrote the client.
#[derive(Debug, Clone)]
pub struct Llm {
    pub base_url: String,
    pub model: String,
    key: Option<String>,
    client: reqwest::Client,
}

impl Llm {
    /// From stored settings, with the command line allowed to overrule the file.
    ///
    /// `None` is not an error: a duck that walks without a brain is a finished product, and the
    /// page says so rather than failing to start.
    pub fn from_config(
        config: &agentd_config::Config,
        base: Option<String>,
        model: Option<String>,
    ) -> Result<Option<Self>, String> {
        let chose = |given: Option<String>, saved: &str| {
            given
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| saved.to_owned())
        };
        let base_url = chose(base, &config.llm.base);
        let model = chose(model, &config.llm.model);
        if base_url.trim().is_empty() || model.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(Self::new(
            base_url,
            model,
            config.llm.key.clone().filter(|key| !key.is_empty()),
        )))
    }

    /// The one constructor: a base URL, a model, maybe a key.
    pub fn new(base_url: impl Into<String>, model: impl Into<String>, key: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            // A model that has not answered in a minute is not going to, and the duck should
            // not hold a conversation slot open in the hope that it will.
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            model: model.into(),
            key: key.filter(|key| !key.is_empty()),
            client,
        }
    }

    /// One round trip with no tools, to find out whether the settings are right.
    ///
    /// Worth a button: a typo in a base URL fails at the moment a person says something, which
    /// is the worst possible time to discover it.
    pub async fn ping(&self) -> Result<String, String> {
        let body = json!({
            "model": self.model,
            "messages": [
                { "role": "system", "content": "Reply with the single word: ready" },
                { "role": "user", "content": "ready?" },
            ],
            "max_tokens": 8,
            "temperature": 0.0,
        });
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("could not reach {}: {error}", self.base_url))?;
        let status = response.status();
        let text = crate::fetch::capped(response, "the model")
            .await
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "{status}: {}",
                text.lines().next().unwrap_or("no reply body")
            ));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("the reply was not JSON: {error}"))?;
        let said = value["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if said.is_empty() {
            return Err(format!("{} answered with no content", self.model));
        }
        Ok(said)
    }

    /// For a page that wants to say which brain it has.
    pub fn describe(&self) -> String {
        format!("{} via {}", self.model, self.base_url)
    }

    pub(super) async fn chat(&self, messages: &[Value]) -> Result<Message, String> {
        let body = ChatBody {
            model: &self.model,
            messages,
            tools: catalog::openai_tools(),
            tool_choice: "auto",
            // Low, but not zero: some providers reject 0 and the duck does not need creativity.
            temperature: 0.2,
        };
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let response = request
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("could not reach the model: {error}"))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|error| format!("the model's reply was unreadable: {error}"))?;
        if !status.is_success() {
            return Err(format!(
                "the model answered {status}: {}",
                first_line(&text)
            ));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| format!("the model's reply was not JSON: {error}"))?;
        interpret(&value)
    }
}

/// What one reply means, whether it is a decision or an answer.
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

/// Read a completion, tolerating the two shapes providers actually send.
///
/// `arguments` arrives as a JSON *string* from OpenAI and friends, but a few local servers
/// send the object directly; both are accepted because being strict here fails the whole turn
/// over a detail nobody controls.
fn interpret(value: &Value) -> Result<Message, String> {
    let message = value
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .ok_or_else(|| {
            format!(
                "no message in the reply: {}",
                first_line(&value.to_string())
            )
        })?;

    let said = message
        .get("content")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);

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
            calls.push(Call {
                id,
                name: name.to_owned(),
                args,
            });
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
        assert!(
            message.said.is_none(),
            "null content is not an empty answer"
        );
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
}
