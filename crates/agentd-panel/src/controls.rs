use crate::state::Panel;
use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) async fn skills(State(panel): State<Panel>) -> Json<Value> {
    let skills = panel.tools.duck().skills();
    Json(json!({ "skills": skills }))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ToolCall {
    name: String,
    #[serde(default)]
    args: Value,
}

pub(crate) async fn tool(State(panel): State<Panel>, Json(call): Json<ToolCall>) -> Json<Value> {
    let output = panel.tools.call(&call.name, call.args).await;
    Json(output.to_json())
}

#[derive(Debug, Deserialize)]
pub(crate) struct Twist {
    #[serde(default)]
    vx: f64,
    #[serde(default)]
    vy: f64,
    #[serde(default)]
    vyaw: f64,
}

pub(crate) async fn teleop(State(panel): State<Panel>, Json(twist): Json<Twist>) -> Json<Value> {
    let (applied, _) =
        agentd_core::motion::cap(duck_ipc_proto::MoveParams { vx: twist.vx, vy: twist.vy, vyaw: twist.vyaw });
    if applied.vx != 0.0 || applied.vy != 0.0 || applied.vyaw != 0.0 {
        panel.tools.jobs().cancel(None).await;
    }
    match panel.tools.duck().move_by(applied) {
        Ok(()) => Json(json!({ "ok": true, "applied": [applied.vx, applied.vy, applied.vyaw] })),
        Err(error) => Json(json!({ "ok": false, "error": error.to_string() })),
    }
}

pub(crate) async fn sound_buttons() -> Json<Value> {
    Json(json!({ "sounds": sounds() }))
}

pub fn sounds() -> Vec<Value> {
    const SHOWN: [&str; 3] = ["greet", "inquire", "chirp"];
    for tag in SHOWN {
        debug_assert!(agentd_mcp::tools::SOUNDS.contains(&tag));
    }
    SHOWN
        .into_iter()
        .map(|tag| {
            json!({
                "name": "say",
                "args": { "tag": tag },
                "label": tag,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_name_tools_and_sounds_that_exist() {
        for button in sounds() {
            let name = button["name"].as_str().expect("name");
            assert!(agentd_mcp::catalog::get(name).is_some(), "a button points at `{name}`, which is not a tool");
            let tag = button["args"]["tag"].as_str().expect("tag");
            assert!(agentd_mcp::tools::SOUNDS.contains(&tag), "`{tag}` is not in the voice bank");
        }
    }

    const _: () = assert!(
        agentd_core::motion::MAX_VX <= 0.4
            && agentd_core::motion::MAX_VY <= 0.3
            && agentd_core::motion::MAX_VYAW <= 1.2
    );
}
