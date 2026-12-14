use serde_json::{Value, json};

use super::Event;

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

pub fn pictures(output: &crate::tools::Output) -> Vec<Picture> {
    #[cfg(feature = "camera")]
    {
        output
            .images
            .iter()
            .map(|image| Picture { mime: image.mime.to_owned(), data_base64: crate::vision::encode(image) })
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
            Event::Result { name, text, failed, pictures } => json!({
                "kind": "result", "name": name, "text": text, "failed": failed,
                "images": pictures.iter().map(Picture::to_json).collect::<Vec<_>>(),
            }),
            Event::Reply(text) => json!({"kind": "reply", "text": text}),
            Event::Failure(text) => json!({"kind": "failure", "text": text}),
            Event::Notice(text) => json!({"kind": "notice", "text": text}),
        }
    }
}

pub fn render(event: &Event) -> String {
    match event {
        Event::Tool { name, args } => format!("→ {name} {}", compact(args)),
        Event::Result { name, text, failed, pictures } => {
            let mark = if *failed { "✗" } else { "✓" };
            let pictures = match pictures.len() {
                0 => String::new(),
                n => format!(" [{n} image]"),
            };
            format!("  {mark} {name}: {}{pictures}", text.lines().next().unwrap_or_default())
        }
        Event::Reply(text) => format!("🦆 {text}"),
        Event::Failure(text) => format!("! {text}"),
        Event::Notice(text) => format!("· {text}"),
    }
}

fn compact(args: &Value) -> String {
    match args {
        Value::Null => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        other => other.to_string(),
    }
}
