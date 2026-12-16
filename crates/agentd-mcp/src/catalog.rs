use serde_json::{Value, json};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Always,
    Locomotion,
    Head,
    Camera,
    Map,
    Sound,
    Speech,
    Light,
    Config,
}
impl Category {
    pub const ALL: [Category; 9] = [
        Category::Always,
        Category::Locomotion,
        Category::Head,
        Category::Camera,
        Category::Map,
        Category::Sound,
        Category::Speech,
        Category::Light,
        Category::Config,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Always => "always",
            Category::Locomotion => "locomotion",
            Category::Head => "head",
            Category::Camera => "camera",
            Category::Map => "map",
            Category::Sound => "sound",
            Category::Speech => "speech",
            Category::Light => "light",
            Category::Config => "config",
        }
    }
}
#[derive(Debug)]
pub struct ToolDef {
    pub name: &'static str,
    pub category: Category,
    pub description: &'static str,
    pub schema: fn() -> Value,
}
const OBSERVE: &str = "Look without moving. Reports pose, battery, gate and skills; call again after surprises.";
const WHERE: &str = "Locate the duck. Position and yaw in odom (default) or map frame; cheap to loop.";
const SEE: &str = "Take a head photo. Returns picture, ground distance and pose; pass x,y,z to aim the head.";
const SCAN: &str = "Look around. Turns through headings and returns a picture at each as a job.";
const HEAD: &str = "Aim the head. Moves neck_pitch, head_pitch, head_yaw and head_roll in radians.";
const STEP: &str = "Move relative. Forward, left and turn from current heading; returns a job id.";
const GOTO: &str = "Drive to a point. x,y in odom or map frame, stops there; returns a job id for wait.";
const DRIVE: &str = "Hold velocity. vx/vy/vyaw for seconds, or replay [vx,vy,vyaw,seconds] chunks; returns a job id.";
const PLACE: &str = "Named places. Remember, list, forget or go to x,y in the map or odom frame.";
const ACT: &str = "Run a skill. Name one from observe; optional command sets the policy twist target.";
const WAIT: &str = "Collect a job. Result by job id, or the next finished job when the id is omitted.";
const CANCEL: &str = "Drop a job. Cancel one by id or every job when the id is omitted.";
const STOP: &str = "Halt now. Stops every motion, whether or not the robot is answering.";
const SAY: &str = "Play a sound. Built-in duck calls: alarm, greet, inquire, peck, chirp, coo, wheee, bwep.";
const SPEAK: &str = "Speak aloud. Says one or two sentences through the duck's own speaker.";
const SETTLE: &str = "Set body state. rest, wake, limp or reboot; wake stands the duck up.";
const PLAY: &str = "Pick a game. soccer, theremin, chorale or laser, on or off; optional piece.";
const FACE: &str = "Set face and lamp. Beak opening, lamp on/off, colour and brightness.";
const VOLUME: &str = "Control volume. Read or set speaker percent; 0 mutes the speaker.";
const POSTURE: &str = "Hold a pose. z/roll/pitch standing offset; clear with active:false before walking.";
const MODE: &str = "Choose drive mode. Walk on legs or roller on wheels; changes movement laws.";
const AUTONOMY: &str = "Hand over control. Give the body to the duck's own program (on:true) or take it back.";
const SKILLS: &str = "List skills. Named skills with duration, unwind and the .onnx policy behind them.";
const POLICY_LIST: &str = "Inspect policies. Shows each slot's .onnx, drive mode and load errors.";
const POLICY_LOAD: &str = "Swap a policy. Load another .onnx into a slot live; path `none` empties it.";
const SKILL_ADD: &str = "Add a skill. Name one backed by an .onnx path and duration; creates or updates it.";
const SKILL_REMOVE: &str = "Remove a skill. Drops a config-added entry; built-ins and the .onnx file stay.";
use crate::tools::{
    ActArgs, AutonomyArgs, CancelArgs, DriveArgs, FaceArgs, GotoArgs, HeadArgs, ModeArgs, PlaceArgs, PlayArgs,
    PolicyListArgs, PolicyLoadArgs, PostureArgs, SayArgs, ScanArgs, SeeArgs, SettleArgs, SkillAddArgs, SkillRemoveArgs,
    SkillsArgs, SpeakArgs, StepArgs, VolumeArgs, WaitArgs, WhereArgs,
};
macro_rules! tool {
    ($name:literal, $cat:ident, $desc:ident, $schema:expr) => {
        ToolDef { name: $name, category: Category::$cat, description: $desc, schema: $schema }
    };
}
pub const CATALOG: &[ToolDef] = &[
    tool!("observe", Always, OBSERVE, || no_args()),
    tool!("where", Always, WHERE, || schema_of::<WhereArgs>()),
    tool!("see", Camera, SEE, || schema_of::<SeeArgs>()),
    tool!("scan", Camera, SCAN, || schema_of::<ScanArgs>()),
    tool!("head", Head, HEAD, || schema_of::<HeadArgs>()),
    tool!("step", Locomotion, STEP, || schema_of::<StepArgs>()),
    tool!("goto", Locomotion, GOTO, || schema_of::<GotoArgs>()),
    tool!("drive", Locomotion, DRIVE, || schema_of::<DriveArgs>()),
    tool!("place", Map, PLACE, || schema_of::<PlaceArgs>()),
    tool!("act", Locomotion, ACT, || schema_of::<ActArgs>()),
    tool!("wait", Locomotion, WAIT, || schema_of::<WaitArgs>()),
    tool!("cancel", Locomotion, CANCEL, || schema_of::<CancelArgs>()),
    tool!("stop", Locomotion, STOP, || no_args()),
    tool!("say", Sound, SAY, || schema_of::<SayArgs>()),
    tool!("speak", Speech, SPEAK, || schema_of::<SpeakArgs>()),
    tool!("settle", Locomotion, SETTLE, || schema_of::<SettleArgs>()),
    tool!("play", Locomotion, PLAY, || schema_of::<PlayArgs>()),
    tool!("face", Light, FACE, || schema_of::<FaceArgs>()),
    tool!("volume", Sound, VOLUME, || schema_of::<VolumeArgs>()),
    tool!("posture", Locomotion, POSTURE, || schema_of::<PostureArgs>()),
    tool!("mode", Config, MODE, || schema_of::<ModeArgs>()),
    tool!("autonomy", Config, AUTONOMY, || schema_of::<AutonomyArgs>()),
    tool!("skills", Config, SKILLS, || schema_of::<SkillsArgs>()),
    tool!("policy_list", Config, POLICY_LIST, || schema_of::<PolicyListArgs>()),
    tool!("policy_load", Config, POLICY_LOAD, || schema_of::<PolicyLoadArgs>()),
    tool!("skill_add", Config, SKILL_ADD, || schema_of::<SkillAddArgs>()),
    tool!("skill_remove", Config, SKILL_REMOVE, || schema_of::<SkillRemoveArgs>()),
];
pub fn get(name: &str) -> Option<&'static ToolDef> {
    CATALOG.iter().find(|tool| tool.name == name)
}
pub fn names() -> Vec<&'static str> {
    CATALOG.iter().map(|tool| tool.name).collect()
}
pub fn select(spec: &str) -> Result<Vec<&'static str>, String> {
    let tokens: Vec<&str> = spec.split(',').map(str::trim).filter(|t| !t.is_empty()).collect();
    let negatives = !tokens.is_empty() && tokens.iter().all(|t| t.starts_with('-'));
    let mut keep = vec![tokens.is_empty() || negatives; CATALOG.len()];
    for token in tokens {
        let (remove, name) = match token.strip_prefix('-') {
            Some(name) => (true, name.trim()),
            None => (false, token),
        };
        if name == "all" || name == "*" {
            keep.fill(!remove);
            continue;
        }
        let matched: Vec<usize> = if let Some(cat) = Category::ALL.iter().find(|c| c.as_str() == name) {
            CATALOG.iter().enumerate().filter(|(_, t)| t.category == *cat).map(|(i, _)| i).collect()
        } else if let Some(i) = CATALOG.iter().position(|t| t.name == name) {
            vec![i]
        } else {
            return Err(format!(
                "unknown tool or category `{name}`. Categories: {}. Tools: {}",
                Category::ALL.map(Category::as_str).join(", "),
                names().join(", ")
            ));
        };
        for i in matched {
            keep[i] = !remove;
        }
    }
    Ok(CATALOG.iter().zip(keep).filter(|(_, k)| *k).map(|(t, _)| t.name).collect())
}
pub fn openai_tools() -> Value {
    Value::Array(
        CATALOG
            .iter()
            .map(|tool| {
                let parameters = (tool.schema)();
                json!({ "type": "function", "function": {
                    "name": tool.name, "description": tool.description, "parameters": parameters
                }})
            })
            .collect(),
    )
}
fn no_args() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}
#[cfg(feature = "schema")]
fn schema_of<T: schemars::JsonSchema>() -> Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(T)).expect("generated schema serialises");
    if let Value::Object(ref mut map) = schema {
        for key in ["$schema", "title", "definitions", "$defs"] {
            map.remove(key);
        }
    }
    schema
}
#[cfg(not(feature = "schema"))]
fn schema_of<T>() -> Value {
    let _ = std::marker::PhantomData::<T>;
    no_args()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_tool_has_a_description_long_enough_to_teach_a_model() {
        for tool in CATALOG {
            assert!(tool.description.len() > 60, "`{}` needs a longer description", tool.name);
        }
    }
    #[test]
    fn every_tool_has_a_class_and_the_classes_are_all_used() {
        for tool in CATALOG {
            assert!(Category::ALL.contains(&tool.category), "{}", tool.name);
        }
        for category in Category::ALL {
            assert!(CATALOG.iter().any(|t| t.category == category), "empty {}", category.as_str());
        }
    }
    #[test]
    fn a_spec_keeps_and_drops_whole_classes() {
        assert_eq!(select("all").expect("all").len(), names().len());
        let no_camera = select("all,-camera").expect("no camera");
        assert!(!no_camera.contains(&"see") && !no_camera.contains(&"scan"));
        assert!(no_camera.contains(&"observe") && no_camera.contains(&"step"));
        let core = select("always,locomotion").expect("core");
        assert!(core.contains(&"observe") && core.contains(&"step") && !core.contains(&"see"));
        let quiet = select("-speech").expect("quiet");
        assert!(!quiet.contains(&"speak") && quiet.contains(&"say"));
        assert!(select("no_such_class").is_err());
    }
    #[test]
    fn the_names_are_unique_and_sorted_by_use() {
        let names = names();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "duplicate tool name in {names:?}");
    }
    #[test]
    #[cfg(feature = "schema")]
    fn schemas_carry_arguments_and_no_metadata() {
        let goto = (get("goto").expect("goto").schema)();
        assert_eq!(goto["type"], "object");
        assert_eq!(goto["properties"]["x"]["type"], "number", "{goto}");
        assert_eq!(goto["required"], json!(["x", "y"]), "{goto}");
        assert!(goto.get("$schema").is_none(), "{goto}");
        assert!(goto.get("title").is_none(), "{goto}");
        assert_eq!((get("observe").expect("observe").schema)()["type"], "object");
    }
    #[test]
    fn act_exposes_its_aimed_command() {
        let tools = openai_tools();
        let act = tools.as_array().expect("array").iter().find(|t| t["function"]["name"] == "act").expect("act");
        assert!(act["function"]["parameters"]["properties"].get("command").is_some());
    }
}
