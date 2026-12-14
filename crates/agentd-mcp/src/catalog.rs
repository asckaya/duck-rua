use agentd_core::duck::Speaks;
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

const OBSERVE: &str = "Look at the robot and get one line of truth, without moving it. Use this first, and again \
     after anything unexpected. Reports where the duck is, the battery, whether it is standing \
     (`fallen`), whether the daemon will accept a movement right now (`gate`), and the skills \
     this particular duck actually has. `gate: clear` means an action will be attempted; any \
     other value names the reason it would be refused, with a hint for what to do instead.";

const WHERE: &str = "Position only, one line, cheap enough to call in a loop. `frame: odom` (default) is \
     metres from where the duck woke up, x along its heading at power-on, y to its left, yaw in \
     radians with positive turning left; it drifts and is lost at every power cycle. `frame: map` \
     is the mapd frame, which survives reboots but only exists on a robot running mapd, and \
     fails with a sentence when the duck is lost in its map.";

const SEE: &str = "A photograph from the duck's head camera, plus how far the ground in front of it is, \
     where it thinks it is, and the robot time the frame was taken at. This is for *recognition*: what is that, is there a ball, is that \
     the person I want. It is not a sensor for steering — for that use `where` and the distance \
     to contact that this tool reports. Give `x`, `y`, `z` (trunk frame, metres) to turn the head \
     onto a point before the shutter; that is how you look at something on the floor in front of \
     you instead of at the horizon. If the duck has no camera you get a sentence saying so \
     rather than a fabricated picture.";

const SCAN: &str = "Turn in place through a few headings and return a picture at each, so you can survey a \
     room with one call instead of `see` in a loop. Costs time proportional to `steps` — each \
     step is a turn that must finish. Default four steps of 90 degrees, which covers the circle. \
     `images` caps the pictures (0-4, default 4); fewer than `steps` are spread evenly around the \
     circle rather than taken from the front. Each picture is about 14 kB, and the answer says how \
     many you were sent. Returns a job id: the sweep takes as long as its turns take, and `wait` \
     brings back the headings and the pictures.";

const HEAD: &str = "The head's four joints, in radians: `neck_pitch`, `head_pitch`, `head_yaw`, \
     `head_roll`. Signs are not the obvious ones: `neck_pitch` positive looks up, `head_pitch` \
     positive looks **down** (it is the joint that lowers the camera), `head_yaw` positive looks \
     left, and `head_roll` positive tilts left. This is the joint values themselves, where `see` \
     with `x/y/z` asks for a gaze point and lets the daemon solve it — use `head` for a sweep, a \
     shake, or holding a pose, and `see` when there is something to look at. Omitted joints keep \
     the angle they are measured at, so one field moves one joint; `alpha` overrides the glide \
     rate for a fast movement.";

const STEP: &str = "Move relative to where the duck is standing right now: metres forward, metres left, \
     radians to turn (positive is left, done before the walk). Use this for what a person says \
     — \"half a metre forward\", \"back up a little\", \"turn left and come here\" — because it needs \
     no coordinate frame, no map and no agreement about which way x points. Returns a job id: the \
     motion runs while you can keep talking, and `wait` collects the sentence with the numbers.";

const GOTO: &str = "Drive to a point and stop there, in `frame` `odom` (default) or `map`. The odom origin \
     is where the duck woke up: x forward along its heading at power-on, y to its left; it is \
     lost at every power cycle and it drifts, so only use it for a destination you got from \
     `where` or your own arithmetic this session, and prefer `step` for anything a person said. \
     A `map` point survives reboots but needs `mapd`, and is where `place` keeps its names. Starts the walk and answers with a job id; `wait` on that id tells you \
     whether it arrived, gave up, or was stopped, and how far off the duck ended up. Prefer this over `drive` for anything with a destination: it closes \
     the loop, so you do not have to estimate how long a walk will take. Expect `err_m` around \
     0.05 on a good run. A result other than `reached` explains itself — read that sentence.";

const DRIVE: &str = "Hold a velocity for a fixed number of seconds. `vx` forward, `vy` left, `vyaw` turn-left, \
     in metres and radians per second. For nudging, backing out of a corner, or turning on the \
     spot — not for going to a place, which is `goto`. `chunks` replays a bounded prefix of \
     `[vx, vy, vyaw, seconds]` segments back to back instead, which is how a learned policy's \
     action chunk runs. Unlike a raw velocity stream this always stops, so it cannot be left \
     running by a dropped connection. Returns a job id; `wait` on it for the report.";

const PLACE: &str = "Named places: remember where the duck is, list what it knows, forget one, or \
     go to one. A place saved in the `map` frame survives a reboot; one saved in `odom` lasts this \
     session. `goto` on a place is a normal `goto` — it returns a job, and `wait` collects it.";

const ACT: &str = "Perform one of the duck's named skills: a kick, a spin, a roulade, a stand-up. The \
     names are the duck's own and differ between robots — read them from `observe` first, \
     because a name that does not exist is refused. One skill at a time: these are scripted \
     motions that take over the body while they run, and the answer says the daemon took the \
     command, not that the skill has finished.";

const WAIT: &str = "Collect the result of a motion. Give it the job id a move returned, or omit the id to \
     collect whichever job finishes next. Blocks for at most its own timeout, which can be shorter \
     than the motion's: \"is it there yet\" and \"will it get there\" are different questions. A job \
     that is still queued is waiting for the wheels, not stuck.";

const CANCEL: &str = "Stop a motion by its job id, or every motion if you omit the id, and leave the duck \
     stopped. Use this when a plan changed, not when something is wrong — for that use `stop`, \
     which also works when this process is not the one driving.";

const STOP: &str = "Stop moving, immediately. Takes effect whether or not the robot is answering questions, \
     because it goes straight to the daemon instead of through any decision loop. Use it when \
     anything is wrong.";

const SAY: &str = "Make one of the duck's built-in noises: alarm, greet, inquire, peck, chirp, coo, wheee, \
     bwep. These are synthesised on the robot, so they need no audio stack and no network. Use \
     one to signal what you are about to do, or to answer a person who is not looking at the \
     screen.";

const SPEAK: &str = "Say a sentence out loud, through the duck's own speaker. Use this when the answer has \
     to be heard by whoever is in the room — not for reporting what you did, which the transcript \
     already does. One or two sentences; the person is standing next to a small robot.";

const SETTLE: &str = "Change what the body is doing when it is not walking. `wake` is the way back from \
     `rest` and from a fall: it powers the joints, starts the walking policy and, if the duck is \
     seated, ends the seat. It does not move anywhere. `rest` sits the duck down, eases it into \
     its rest pose, cuts the motor power and reboots the servos: it ends lying down and stays \
     there. `limp` cuts power where it stands, so it collapses. `reboot` restarts every servo \
     without posing, and ends with torque off — `wake` afterwards.";

const PLAY: &str = "Switch one of the duck's own games on or off. `soccer` hands the body to the duck's ball \
     code: it looks for the ball, walks to it and kicks it, on its own. `theremin` turns its \
     depth sensor into an instrument: a hand in front of the beak is the pitch, and the beak \
     opens with it. `chorale` starts listening — and singing — with other ducks; `piece` names \
     the tune (by name or id, from this duck's own list) and omitting it lets the duck choose. \
     `laser` follows a dot on the floor. A game moves the robot without being asked again, so \
     `off` (or `stop`) takes it back.";

const FACE: &str = "Set the duck's expression: how far the beak is open, 0 shut to 1 wide, and the lamp \
     on its head — on or off, its colour and its brightness. These are continuous settings \
     rather than motions, so nothing waits and nothing moves but the parts named. A colour or \
     brightness turns the lamp on unless `light: false` says otherwise. A greeting, a surprise, \
     a nod — those are `act` skills; this is what you can hold.";

const VOLUME: &str = "The speaker level, in percent. Omitted `level` reads it; a number sets it. \
     `0` mutes. A board with no mixer stores the level but cannot apply it, and the answer says \
     so instead of pretending.";

const POSTURE: &str = "Lean, crouch or sway from standing: metres of squat (`z`, negative lowers) and radians \
     of tilt (`roll`, `pitch`). It is a held offset, not a motion — it stays until it is changed or \
     cleared with `active: false`, which snaps back to neutral at once. **Holding one stops the \
     walk**: the daemon runs its standing network while a pose is held, so clear it before any \
     `step`, `goto` or `drive`, or the duck will stand there and be reported `stalled`. Use it to \
     frame a `see` (down for a low shelf), to look over an edge, or to recover a stance after a \
     tumble.";

const MODE: &str = "Choose how the duck drives. `walk` is the two-legged gait everything else assumes. \
     `roller` puts it on wheels: no gait dead band, so it can crawl and glide, and strafing \
     (`vy`) stops working because a two-wheel balance cannot slide sideways. The drive law \
     follows the mode for that reason. A mode this duck does not have comes back as a refusal \
     naming the ones it does.";

const AUTONOMY: &str = "Hand the body to the duck's own program (`on: true`) or take it back \
     (`on: false`). While it is on, `autod` may move the robot without being asked, and every \
     movement tool here yields instead of fighting it — the gate reports `yielded`. Use it for \
     a duck that should wander on its own, and take it back before asking for anything precise.";

const SKILLS: &str = "What this duck answers to by name: the one-shot skills in its config — each with how long \
     it runs, whether it winds down, and which `.onnx` backs it — plus the ones the daemon drives \
     itself. Read it before `act` when you are unsure a name exists, and after `skill_add` to see \
     the entry land. `act` refuses an unknown name with this list anyway.";

const POLICY_LIST: &str = "Which `.onnx` each slot is actually running — `walk`, `stand`, `sitstand`, `kick_left`, \
     `kick_right`, `roulade`, `ground_pick` — the drive mode, and why a slot fell back to the \
     default when an override failed to load. This is the map from intent to file, not to \
     behaviour: what the body does from there is `act`, `step` and `drive`.";

const POLICY_LOAD: &str = "Put a different `.onnx` in one slot, live. The daemon writes its config entry and reloads \
     itself, so the change survives a reboot and needs no restart from anything here; `none` in \
     `path` empties the slot. Swap `walk` to try a gait you just copied over, `roulade` to put a \
     roll behind that button. The daemon refuses a graph that is not 61 signals in and 14 out, and \
     refuses while it is driving — the refusal names which.";

const SKILL_ADD: &str = "Make an `.onnx` into a skill `robot.do` answers to, or change one this duck already has — \
     this is how a jump becomes something to ask for. Give `name`, the absolute `path` on the \
     robot, and how many seconds it runs; the twist it is fed, its unwind and its own scale only \
     when the policy wants them. One call: the daemon writes its config and reloads, so nothing \
     restarts, and a graph that does not fit the body is refused with the reason rather than \
     installed.";

const SKILL_REMOVE: &str = "Forget a skill this duck's config added. Built-ins the daemon implements itself — \
     `ground_pick`, `sit_toggle` — cannot be removed, and the answer says so rather than failing \
     quietly. The `.onnx` on disk is left alone: this removes the entry, not the file.";

use crate::tools::{
    ActArgs, AutonomyArgs, CancelArgs, DriveArgs, FaceArgs, GotoArgs, HeadArgs, ModeArgs, PlaceArgs, PlayArgs,
    PolicyListArgs, PolicyLoadArgs, PostureArgs, SayArgs, ScanArgs, SeeArgs, SettleArgs, SkillAddArgs, SkillRemoveArgs,
    SkillsArgs, SpeakArgs, StepArgs, VolumeArgs, WaitArgs, WhereArgs,
};

pub const CATALOG: &[ToolDef] = &[
    ToolDef { name: "observe", category: Category::Always, description: OBSERVE, schema: || no_args() },
    ToolDef { name: "where", category: Category::Always, description: WHERE, schema: || schema_of::<WhereArgs>() },
    ToolDef { name: "see", category: Category::Camera, description: SEE, schema: || schema_of::<SeeArgs>() },
    ToolDef { name: "scan", category: Category::Camera, description: SCAN, schema: || schema_of::<ScanArgs>() },
    ToolDef { name: "head", category: Category::Head, description: HEAD, schema: || schema_of::<HeadArgs>() },
    ToolDef { name: "step", category: Category::Locomotion, description: STEP, schema: || schema_of::<StepArgs>() },
    ToolDef { name: "goto", category: Category::Locomotion, description: GOTO, schema: || schema_of::<GotoArgs>() },
    ToolDef { name: "drive", category: Category::Locomotion, description: DRIVE, schema: || schema_of::<DriveArgs>() },
    ToolDef { name: "place", category: Category::Map, description: PLACE, schema: || schema_of::<PlaceArgs>() },
    ToolDef { name: "act", category: Category::Locomotion, description: ACT, schema: || schema_of::<ActArgs>() },
    ToolDef { name: "wait", category: Category::Locomotion, description: WAIT, schema: || schema_of::<WaitArgs>() },
    ToolDef {
        name: "cancel",
        category: Category::Locomotion,
        description: CANCEL,
        schema: || schema_of::<CancelArgs>(),
    },
    ToolDef { name: "stop", category: Category::Locomotion, description: STOP, schema: || no_args() },
    ToolDef { name: "say", category: Category::Sound, description: SAY, schema: || schema_of::<SayArgs>() },
    ToolDef { name: "speak", category: Category::Speech, description: SPEAK, schema: || schema_of::<SpeakArgs>() },
    ToolDef {
        name: "settle",
        category: Category::Locomotion,
        description: SETTLE,
        schema: || schema_of::<SettleArgs>(),
    },
    ToolDef { name: "play", category: Category::Locomotion, description: PLAY, schema: || schema_of::<PlayArgs>() },
    ToolDef { name: "face", category: Category::Light, description: FACE, schema: || schema_of::<FaceArgs>() },
    ToolDef { name: "volume", category: Category::Sound, description: VOLUME, schema: || schema_of::<VolumeArgs>() },
    ToolDef {
        name: "posture",
        category: Category::Locomotion,
        description: POSTURE,
        schema: || schema_of::<PostureArgs>(),
    },
    ToolDef { name: "mode", category: Category::Config, description: MODE, schema: || schema_of::<ModeArgs>() },
    ToolDef {
        name: "autonomy",
        category: Category::Config,
        description: AUTONOMY,
        schema: || schema_of::<AutonomyArgs>(),
    },
    ToolDef { name: "skills", category: Category::Config, description: SKILLS, schema: || schema_of::<SkillsArgs>() },
    ToolDef {
        name: "policy_list",
        category: Category::Config,
        description: POLICY_LIST,
        schema: || schema_of::<PolicyListArgs>(),
    },
    ToolDef {
        name: "policy_load",
        category: Category::Config,
        description: POLICY_LOAD,
        schema: || schema_of::<PolicyLoadArgs>(),
    },
    ToolDef {
        name: "skill_add",
        category: Category::Config,
        description: SKILL_ADD,
        schema: || schema_of::<SkillAddArgs>(),
    },
    ToolDef {
        name: "skill_remove",
        category: Category::Config,
        description: SKILL_REMOVE,
        schema: || schema_of::<SkillRemoveArgs>(),
    },
];

pub fn get(name: &str) -> Option<&'static ToolDef> {
    CATALOG.iter().find(|tool| tool.name == name)
}

pub fn names() -> Vec<&'static str> {
    CATALOG.iter().map(|tool| tool.name).collect()
}

/// `all`, a comma-separated list of categories and tool names, with `-` to remove.
///
/// `all,-camera` is every tool a duck without a camera can use; `always,locomotion` is only those
/// two classes. An unknown name is an error at startup, not a silently smaller surface.
pub fn select(spec: &str) -> Result<Vec<&'static str>, String> {
    let tokens: Vec<&str> = spec.split(',').map(str::trim).filter(|token| !token.is_empty()).collect();
    let negatives_only = !tokens.is_empty() && tokens.iter().all(|token| token.starts_with('-'));
    let mut keep = vec![tokens.is_empty() || negatives_only; CATALOG.len()];
    for token in tokens {
        let (remove, name) = match token.strip_prefix('-') {
            Some(name) => (true, name.trim()),
            None => (false, token),
        };
        if name == "all" || name == "*" {
            keep.fill(!remove);
            continue;
        }
        let matched: Vec<usize> = if let Some(category) = Category::ALL.iter().find(|c| c.as_str() == name) {
            CATALOG.iter().enumerate().filter(|(_, tool)| tool.category == *category).map(|(index, _)| index).collect()
        } else if let Some(index) = CATALOG.iter().position(|tool| tool.name == name) {
            vec![index]
        } else {
            return Err(format!(
                "unknown tool or category `{name}`. Categories: {}. Tools: {}",
                Category::ALL.map(Category::as_str).join(", "),
                names().join(", ")
            ));
        };
        for index in matched {
            keep[index] = !remove;
        }
    }
    Ok(CATALOG.iter().zip(keep).filter(|(_, keep)| *keep).map(|(tool, _)| tool.name).collect())
}

/// The tools as a model sees them, for the daemon this session is talking to.
///
/// A member the daemon refuses is dropped from the schema rather than documented as
/// unsupported: the model cannot waste a turn on something it cannot see.
pub fn openai_tools(speaks: Speaks) -> Value {
    Value::Array(
        CATALOG
            .iter()
            .map(|tool| {
                let mut parameters = (tool.schema)();
                if tool.name == "act" && !speaks.do_command {
                    drop_member(&mut parameters, "command");
                }
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": parameters,
                    }
                })
            })
            .collect(),
    )
}

pub(crate) fn drop_member(schema: &mut Value, member: &str) {
    if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        properties.remove(member);
    }
    if let Some(required) = schema.get_mut("required").and_then(Value::as_array_mut) {
        required.retain(|name| name != member);
    }
}

fn no_args() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

#[cfg(feature = "schema")]
fn schema_of<T: schemars::JsonSchema>() -> Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_else(|_| no_args());
    if let Value::Object(ref mut map) = schema {
        map.remove("$schema");
        map.remove("title");
        map.remove("definitions");
        map.remove("$defs");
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
            assert!(
                tool.description.len() > 60,
                "`{}` needs a description that says when to use it, not a label",
                tool.name
            );
        }
    }

    #[test]
    fn every_tool_has_a_class_and_the_classes_are_all_used() {
        for tool in CATALOG {
            assert!(Category::ALL.contains(&tool.category), "{}", tool.name);
        }
        for category in Category::ALL {
            assert!(CATALOG.iter().any(|tool| tool.category == category), "empty class {}", category.as_str());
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
        assert!(goto.get("$schema").is_none(), "providers reject this: {goto}");
        assert!(goto.get("title").is_none(), "{goto}");
        assert_eq!((get("observe").expect("observe").schema)()["type"], "object");
    }

    #[test]
    fn a_member_the_daemon_refuses_leaves_the_schema() {
        let act = |tools: &Value| {
            tools
                .as_array()
                .expect("an array")
                .iter()
                .find(|tool| tool["function"]["name"] == "act")
                .expect("act")
                .clone()
        };
        let full = openai_tools(Speaks::default());
        let old = openai_tools(Speaks { api: 65, do_command: false, ..Speaks::default() });
        assert!(act(&full)["function"]["parameters"]["properties"].get("command").is_some());
        assert!(act(&old)["function"]["parameters"]["properties"].get("command").is_none());
        assert_eq!(old.as_array().expect("an array").len(), full.as_array().expect("an array").len());
    }

    #[test]
    fn the_openai_shape_is_what_a_client_expects() {
        let tools = openai_tools(Speaks::default());
        let tools = tools.as_array().expect("an array");
        assert_eq!(tools.len(), CATALOG.len());
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["function"]["name"], "observe");
        assert!(tools[0]["function"]["parameters"]["properties"].is_object());
    }
}
