use serde_json::{Value, json};

use super::Event;

/// One picture that came back with a result, ready to hand to a page.
///
/// Deliberately not [`crate::vision::Image`]: the loop must compile without the camera feature,
/// and a page wants a string it can drop into a `src`, not bytes it has to encode.
#[derive(Debug, Clone)]
pub struct Picture {
    pub mime: String,
    pub data_base64: String,
}

impl Picture {
    fn to_json(&self) -> Value {
        json!({"mime": self.mime, "data_base64": self.data_base64})
    }
}

/// The pictures a tool returned, in the shape a page can render.
///
/// Without the camera feature nothing can produce one, so the count is honestly zero rather
/// than a compile error in a binary that never shows pictures.
pub fn pictures(output: &crate::tools::Output) -> Vec<Picture> {
    #[cfg(feature = "camera")]
    {
        output
            .images
            .iter()
            .map(|image| Picture {
                mime: image.mime.to_owned(),
                data_base64: crate::vision::encode(image),
            })
            .collect()
    }
    #[cfg(not(feature = "camera"))]
    {
        let _ = output;
        Vec::new()
    }
}

impl Event {
    pub fn to_json(&self) -> Value {
        match self {
            Event::Tool { name, args } => json!({"kind": "tool", "name": name, "args": args}),
            Event::Result {
                name,
                text,
                failed,
                pictures,
            } => json!({
                "kind": "result", "name": name, "text": text, "failed": failed,
                // The page wants the pictures themselves; a count would make it say
                // "2 pictures" about a duck it cannot see.
                "images": pictures.iter().map(Picture::to_json).collect::<Vec<_>>(),
            }),
            Event::Reply(text) => json!({"kind": "reply", "text": text}),
            Event::Failure(text) => json!({"kind": "failure", "text": text}),
        }
    }
}

/// One event, on one line, for a terminal or a log. The page renders its own markup; this is
/// what a person sees when nobody is rendering anything.
pub fn render(event: &Event) -> String {
    match event {
        Event::Tool { name, args } => format!("→ {name} {}", compact(args)),
        Event::Result {
            name,
            text,
            failed,
            pictures,
        } => {
            let mark = if *failed { "✗" } else { "✓" };
            let pictures = match pictures.len() {
                0 => String::new(),
                n => format!(" [{n} image]"),
            };
            format!(
                "  {mark} {name}: {}{pictures}",
                text.lines().next().unwrap_or_default()
            )
        }
        Event::Reply(text) => format!("🦆 {text}"),
        Event::Failure(text) => format!("! {text}"),
    }
}

/// Tool arguments on one line, and nothing at all when there are none: `→ stop` reads better
/// than `→ stop null`.
fn compact(args: &Value) -> String {
    match args {
        Value::Null => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        other => other.to_string(),
    }
}
