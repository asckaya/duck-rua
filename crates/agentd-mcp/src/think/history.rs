use serde_json::Value;

/// Messages kept between turns. Older ones are dropped from the front, never the system prompt:
/// the transcript is context for the conversation, not a log.
const HISTORY: usize = 24;

/// Drop the middle of a transcript, never the first message.
///
/// The cut lands on a turn boundary. Cutting anywhere would eventually leave a tool result in
/// the tail whose `tool_calls` message had been dropped, and every OpenAI-shaped API refuses a
/// transcript like that — the whole conversation stops working, not just the torn turn.
pub(super) fn trim(history: &mut Vec<Value>) {
    if history.len() <= HISTORY {
        return;
    }
    let keep = HISTORY - 1;
    let mut cut = history.len() - keep;
    while cut < history.len() && history[cut].get("role").and_then(Value::as_str) != Some("user") {
        cut += 1;
    }
    if cut >= history.len() {
        // Nothing but the tail of a turn to keep: drop from the oldest full turn instead.
        cut = history.len() - keep;
    }
    let tail = history.split_off(cut);
    history.truncate(1);
    history.extend(tail);
}

/// Make a transcript sendable again.
///
/// A run that stopped early — a dropped connection, a cancelled request, a tool that took
/// longer than the person was willing to wait — leaves the first half of a tool turn in the
/// transcript. The next request would carry an assistant message with `tool_calls` and no
/// answers to them, and the API rejects the entire conversation with
/// "an assistant message with 'tool_calls' must be followed by tool messages". One interrupted
/// sentence must not cost the person the rest of the conversation.
pub(super) fn mend(history: &mut Vec<Value>) {
    let mut kept: Vec<Value> = Vec::with_capacity(history.len());
    let mut index = 0;
    while index < history.len() {
        let message = &history[index];
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default();

        let wanted = message
            .get("tool_calls")
            .and_then(Value::as_array)
            .map(|calls| {
                calls
                    .iter()
                    .filter_map(|call| call.get("id").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        if wanted.is_empty() {
            // A result with nothing calling for it is the other half of a torn turn.
            if role != "tool" {
                kept.push(message.clone());
            }
            index += 1;
            continue;
        }

        let mut replies = Vec::new();
        let mut cursor = index + 1;
        while cursor < history.len() {
            let reply = &history[cursor];
            let answered = reply.get("role").and_then(Value::as_str) == Some("tool")
                && reply.get("tool_call_id").and_then(Value::as_str).is_some();
            if !answered {
                break;
            }
            replies.push(reply.clone());
            cursor += 1;
        }

        if replies.len() == wanted.len() {
            kept.push(message.clone());
            kept.extend(replies);
        }
        index = cursor;
    }
    *history = kept;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_turn_that_stopped_early_does_not_poison_the_next_one() {
        let mut history = vec![json!({"role": "system", "content": "briefing"})];
        history.push(json!({"role": "user", "content": "walk over there"}));
        history.push(json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [
                {"id": "a", "type": "function", "function": {"name": "goto", "arguments": "{}"}},
                {"id": "b", "type": "function", "function": {"name": "wait", "arguments": "{}"}},
            ],
        }));
        // The connection dropped after the first tool answered.
        history.push(json!({"role": "tool", "tool_call_id": "a", "content": "started"}));
        history.push(json!({"role": "user", "content": "hello?"}));

        mend(&mut history);

        assert!(
            history
                .iter()
                .all(|message| message.get("tool_calls").is_none()),
            "a tool call with no answers is refused by the API, so it cannot stay"
        );
        assert!(
            history
                .iter()
                .all(|message| message.get("role").and_then(Value::as_str) != Some("tool")),
            "the answer to it cannot stay on its own either"
        );
        assert_eq!(history.last().expect("tail")["content"], "hello?");
    }

    #[test]
    fn a_complete_tool_turn_survives_mending() {
        let mut history = vec![json!({"role": "system", "content": "briefing"})];
        history.push(json!({ "role": "user", "content": "walk over there" }));
        history.push(json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [{"id": "a", "type": "function", "function": {"name": "goto", "arguments": "{}"}}],
        }));
        history.push(json!({"role": "tool", "tool_call_id": "a", "content": "started"}));

        let before = history.clone();
        mend(&mut history);

        assert_eq!(history, before, "a well-formed transcript is left alone");
    }

    #[test]
    fn trimming_never_separates_a_tool_call_from_its_result() {
        let mut history = vec![json!({"role": "system", "content": "briefing"})];
        for round in 0..HISTORY {
            history.push(json!({"role": "user", "content": round.to_string()}));
            history.push(json!({
                "role": "assistant",
                "content": null,
                "tool_calls": [{"id": format!("c{round}"), "type": "function",
                                "function": {"name": "goto", "arguments": "{}"}}],
            }));
            history.push(
                json!({"role": "tool", "tool_call_id": format!("c{round}"), "content": "ok"}),
            );
            trim(&mut history);
            mend(&mut history);
        }

        for (index, message) in history.iter().enumerate() {
            if message.get("role").and_then(Value::as_str) != Some("tool") {
                continue;
            }
            let answered = message["tool_call_id"].as_str().expect("id");
            let previous = &history[index - 1];
            let calls = previous
                .get("tool_calls")
                .and_then(Value::as_array)
                .expect("a tool message always follows its call");
            assert!(
                calls
                    .iter()
                    .any(|call| call.get("id").and_then(Value::as_str) == Some(answered)),
                "{answered} lost the message that asked for it"
            );
        }
    }

    #[test]
    fn history_keeps_the_briefing_and_the_recent_past() {
        let mut history = vec![json!({"role": "system", "content": "briefing"})];
        for i in 0..HISTORY * 2 {
            history.push(json!({"role": "user", "content": i.to_string()}));
            trim(&mut history);
        }
        assert_eq!(history.len(), HISTORY);
        assert_eq!(
            history[0]["role"], "system",
            "the briefing is never dropped"
        );
        assert_eq!(
            history.last().expect("tail")["content"],
            (HISTORY * 2 - 1).to_string(),
            "the newest message survives"
        );
    }
}
