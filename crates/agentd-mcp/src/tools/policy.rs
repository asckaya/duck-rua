//! The policy side of the body: which `.onnx` each slot runs, and the named one-shot skills.
//!
//! Every write here is one IPC call. `robotd` owns `robotd.toml`, writes the entry itself and
//! reloads itself, so this process never needs a write handle on `/etc` and a client cannot leave
//! config and behaviour disagreeing by forgetting a second call.
//!
//! The gate is not here: the daemon refuses a graph that is not `obs[1,61] -> actions[1,14]`, and
//! refuses a live swap while it is driving. Those sentences are worth more than a copy of them, so
//! they are passed through rather than predicted.

use duck_ipc_proto::{PoliciesResult, SkillParams, SkillsResult};
use serde::Deserialize;

use super::{Output, Tools, told};

/// Longest a skill may be asked to run before it looks like a typo rather than a policy.
const MAX_DURATION_S: f64 = 60.0;

impl Tools {
    /// What this duck answers to, by name.
    pub async fn skills(&self, _args: SkillsArgs) -> Output {
        self.warm().await;
        match self.duck.skills_now().await {
            Ok(table) => Output::ok(answer_skills(&table)),
            // The polled copy still answers for a daemon that has gone quiet, and a list that is
            // a second old beats no list at all — as long as the sentence says which it is.
            Err(error) => match self.duck.skills_table() {
                Some(cached) => {
                    Output::ok(format!("({error}; this list is from the last poll)\n{}", answer_skills(&cached)))
                }
                None => Output::fail(format!("the daemon did not answer: {error}")),
            },
        }
    }

    /// Which file each slot is actually running.
    pub async fn policy_list(&self, _args: PolicyListArgs) -> Output {
        self.warm().await;
        match self.duck.policies_now().await {
            Ok(policies) => Output::ok(describe_policies(&policies)),
            Err(error) => match self.duck.policies() {
                Some(cached) => {
                    Output::ok(format!("({error}; this list is from the last poll)\n{}", describe_policies(&cached)))
                }
                None => Output::fail(format!("the daemon did not answer: {error}")),
            },
        }
    }

    /// Put a different `.onnx` in one slot.
    pub async fn policy_load(&self, args: PolicyLoadArgs) -> Output {
        self.warm().await;
        if let Err(said) = absolute("policy_load", "path", &args.path, args.path.eq_ignore_ascii_case("none")) {
            return Output::fail(said);
        }

        match self.duck.load_policy(&args.slot, &args.path).await {
            Ok(result) => told(result.accepted, result.reason, || {
                if args.path.eq_ignore_ascii_case("none") {
                    format!("`{}` is empty now", args.slot)
                } else {
                    format!("`{}` runs {} now", args.slot, args.path)
                }
            })
            .map_or_else(Output::fail, Output::ok),
            Err(error) => Output::fail(format!("`{}` was refused: {error}", args.slot)),
        }
    }

    /// Add a skill, or change one this duck already has.
    pub async fn skill_add(&self, args: SkillAddArgs) -> Output {
        self.warm().await;
        if args.command.is_some() && !self.duck.speaks().skill_command {
            return Output::fail(
                "this duck's daemon has no per-run skill twists: the skill runs its configured \
                 `command`",
            );
        }
        let asked = self.duck.skills_now().await.ok();
        let cached = self.duck.skills_table();
        let known = asked.as_ref().or(cached.as_deref());
        let params = match params_from(args, known) {
            Ok(params) => params,
            Err(said) => return Output::fail(said),
        };
        let name = params.name.clone();
        let asked = describe(&params);

        match self.duck.set_skill(params).await {
            Err(error) => {
                self.duck.note_skill_command_refusal(&error);
                Output::fail(format!("`{name}` was refused: {error}"))
            }
            Ok(result) => match told(result.accepted, result.reason, String::new) {
                Err(refusal) => Output::fail(refusal),
                // Read the entry back rather than describe the request: a change may have named
                // one field, and the answer should be the entry as it stands now.
                Ok(_) => {
                    let now = self.duck.skills_now().await.ok();
                    let detail = now
                        .as_ref()
                        .and_then(|table| table.skills.iter().find(|skill| skill.name == name))
                        .map_or(asked, describe);
                    Output::ok(format!("`{name}` is {detail} now"))
                }
            },
        }
    }

    /// Forget a skill this duck's config added.
    pub async fn skill_remove(&self, args: SkillRemoveArgs) -> Output {
        self.warm().await;
        let name = args.name.trim();
        if name.is_empty() {
            return Output::fail("bad arguments for `skill_remove`: `name` is empty");
        }
        if let Some(table) = self.duck.skills_table()
            && table.built_in.iter().any(|built| built == name)
        {
            return Output::fail(format!(
                "`{name}` is built in — the daemon drives it itself, so there is no entry to remove"
            ));
        }

        match self.duck.remove_skill(name).await {
            Ok(result) => told(result.accepted, result.reason, || format!("`{name}` is gone from this duck"))
                .map_or_else(Output::fail, Output::ok),
            Err(error) => Output::fail(format!("`{name}` was refused: {error}")),
        }
    }
}

/// The skill list as a model reads it. Empty is a sentence, not an empty string.
fn answer_skills(table: &SkillsResult) -> String {
    if table.skills.is_empty() && table.built_in.is_empty() {
        return "this duck has no skills".to_owned();
    }
    let mut text = String::new();
    if !table.skills.is_empty() {
        text.push_str(&format!("skills, in the order `robot.do` tries them ({}):\n", table.skills.len()));
        for skill in &table.skills {
            text.push_str(&format!("  {:<14} {}\n", skill.name, describe(skill)));
        }
    }
    if !table.built_in.is_empty() {
        text.push_str(&format!("built in, driven by the daemon itself: {}\n", table.built_in.join(", ")));
    }
    text.trim_end().to_owned()
}

/// Every slot, and what it is actually running rather than what was asked for.
fn describe_policies(policies: &PoliciesResult) -> String {
    let mut text = format!(
        "mode {}, policies {}\n",
        policies.mode,
        if policies.enabled { "enabled" } else { "disabled — nothing is running, holding the pose" }
    );
    for slot in &policies.slots {
        let running = match (&slot.path, &slot.error) {
            (Some(path), None) => path.clone(),
            (Some(path), Some(error)) => format!("{path}  (asked for something else: {error})"),
            (None, _) => "empty".to_owned(),
        };
        let overridden = if slot.overridden { "  *set here" } else { "" };
        text.push_str(&format!("  {:<12} {running}{overridden}\n", slot.slot));
    }
    text.trim_end().to_owned()
}

/// One skill as a line: how long it runs, what it winds down into, and where its file is.
fn describe(skill: &SkillParams) -> String {
    let mut parts = Vec::new();
    match skill.duration {
        Some(duration) => parts.push(format!("{duration:.1} s")),
        None => parts.push("no length".to_owned()),
    }
    if let Some(unwind) = skill.unwind_s.filter(|s| *s > 0.0) {
        parts.push(format!("+ {unwind:.1} s unwind"));
    }
    if let Some(scale) = skill.action_scale.filter(|s| (*s - 1.0).abs() > f64::EPSILON) {
        parts.push(format!("action_scale {scale}"));
    }
    match &skill.path {
        Some(path) => parts.push(path.clone()),
        None => parts.push("this robot's own set".to_owned()),
    }
    parts.join(" · ")
}

/// The daemon resolves no relative path — its working directory is not the caller's — so one is
/// refused here instead of quietly naming a different file on the robot.
fn absolute(tool: &str, field: &str, path: &str, allowed_literal: bool) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err(format!("bad arguments for `{tool}`: `{field}` is empty"));
    }
    if allowed_literal || path.starts_with('/') {
        return Ok(());
    }
    Err(format!("bad arguments for `{tool}`: `{field}` must be absolute, `/home/…` — got `{path}`"))
}

fn finite(tool: &str, field: &str, value: f64) -> Result<f64, String> {
    if value.is_finite() { Ok(value) } else { Err(format!("bad arguments for `{tool}`: `{field}` is not a number")) }
}

fn triple(tool: &str, field: &str, value: [f64; 3]) -> Result<[f64; 3], String> {
    if value.iter().all(|v| v.is_finite()) {
        Ok(value)
    } else {
        Err(format!("bad arguments for `{tool}`: `{field}` is not three finite numbers"))
    }
}

/// A skill this robot does not have yet needs a length; one it already has may be changed by
/// naming a single field, which is what makes "make `jump` run 1.5 s instead" one argument.
fn params_from(args: SkillAddArgs, known: Option<&SkillsResult>) -> Result<SkillParams, String> {
    let name = args.name.trim().to_owned();
    if name.is_empty() {
        return Err("bad arguments for `skill_add`: `name` is empty".to_owned());
    }

    let existing = known.and_then(|table| table.skills.iter().find(|skill| skill.name == name));
    let duration = match args.duration {
        Some(duration) => {
            let duration = finite("skill_add", "duration", duration)?;
            if duration <= 0.0 || duration > MAX_DURATION_S {
                return Err(format!(
                    "bad arguments for `skill_add`: `duration` is {duration} s; a skill runs for more than \
                     0 and at most {MAX_DURATION_S} s"
                ));
            }
            Some(duration)
        }
        None if existing.is_some() => None,
        None => {
            return Err(format!(
                "bad arguments for `skill_add`: `{name}` is not on this duck, so `duration` is required — \
                 a policy that does not end itself has no length of its own"
            ));
        }
    };

    if let Some(path) = args.path.as_deref() {
        absolute("skill_add", "path", path, false)?;
    }
    let command = args.command.map(|value| triple("skill_add", "command", value)).transpose()?;
    let unwind = args.unwind.map(|value| triple("skill_add", "unwind", value)).transpose()?;
    let unwind_s = args.unwind_s.map(|value| finite("skill_add", "unwind_s", value)).transpose()?;
    if let Some(unwind_s) = unwind_s
        && !(0.0..=MAX_DURATION_S).contains(&unwind_s)
    {
        return Err(format!(
            "bad arguments for `skill_add`: `unwind_s` is {unwind_s} s; it is between 0 and {MAX_DURATION_S} s"
        ));
    }
    for (field, value) in [("action_scale", args.action_scale), ("gain_ratio", args.gain_ratio)] {
        if let Some(value) = value {
            let value = finite("skill_add", field, value)?;
            if value <= 0.0 {
                return Err(format!("bad arguments for `skill_add`: `{field}` is {value}; it is a multiplier"));
            }
        }
    }
    let entry_pose = match args.entry_pose.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("standing" | "seated") => args.entry_pose.clone(),
        Some(other) => {
            return Err(format!(
                "bad arguments for `skill_add`: `entry_pose` is `{other}`; it is `standing` or `seated`"
            ));
        }
    };

    Ok(SkillParams {
        name,
        path: args.path,
        duration,
        command,
        unwind,
        unwind_s,
        chain: args.chain,
        action_scale: args.action_scale,
        gain_ratio: args.gain_ratio,
        entry_pose,
        overridden: false,
    })
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct SkillsArgs {}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct PolicyListArgs {}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PolicyLoadArgs {
    /// Which slot: `walk`, `stand`, `sitstand`, `ground_pick`, `kick_left`, `kick_right` or
    /// `roulade`. A name this build does not have comes back as a refusal naming the ones it does.
    pub slot: String,
    /// The `.onnx` to run there, absolute, or `none` to empty the slot. The file has to still be
    /// there at the next boot: a slot whose file has gone falls back to this robot's own policy.
    pub path: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, default)]
pub struct SkillAddArgs {
    /// What `robot.do` answers to — `jump`, `bow`. The key of the entry: an existing name is
    /// replaced.
    pub name: String,
    /// The `.onnx`, absolute. Omitted means this robot's own set ships it under `<name>.onnx`.
    pub path: Option<String>,
    /// Seconds it runs. Required for a name this duck does not already have.
    pub duration: Option<f64>,
    /// The twist fed to the network while it runs, three numbers in the policy's own units.
    /// Omitted is zeros, which is what a one-shot trained on zero padding expects.
    pub command: Option<[f64; 3]>,
    /// The twist driven on the way back, for a policy that does not end itself.
    pub unwind: Option<[f64; 3]>,
    /// Seconds spent driving `unwind` before the gait takes over.
    pub unwind_s: Option<f64>,
    /// Whether a request arriving mid-run starts another one behind it.
    pub chain: Option<bool>,
    /// Scales raw output into a joint offset, when this skill wants its own.
    pub action_scale: Option<f64>,
    /// Servo gain relative to the gait's, when this skill wants its own.
    pub gain_ratio: Option<f64>,
    /// The pose it starts from: `standing` or `seated`.
    pub entry_pose: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SkillRemoveArgs {
    /// The skill to forget. Only entries this duck's config added can go; a built-in is the
    /// daemon's own code and has nothing to remove.
    pub name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(name: &str, duration: Option<f64>) -> SkillAddArgs {
        SkillAddArgs { name: name.to_owned(), duration, ..SkillAddArgs::default() }
    }

    #[test]
    fn a_new_skill_needs_a_length() {
        let said = params_from(args("jump", None), None).expect_err("no length");
        assert!(said.contains("`duration` is required"), "{said}");
    }

    #[test]
    fn an_existing_skill_can_be_changed_by_one_field() {
        let table = SkillsResult {
            skills: vec![SkillParams { name: "jump".to_owned(), duration: Some(1.0), ..SkillParams::default() }],
            built_in: Vec::new(),
        };
        let params = params_from(args("jump", None), Some(&table)).expect("existing");
        assert_eq!(params.name, "jump");
        assert_eq!(params.duration, None, "absent keeps what the entry has");
        assert!(!params.overridden, "a client cannot make a built-in an override");
    }

    #[test]
    fn a_relative_path_is_refused() {
        let said = absolute("policy_load", "path", "walk.onnx", false).expect_err("relative");
        assert!(said.contains("must be absolute"), "{said}");
        assert!(absolute("policy_load", "path", "none", true).is_ok());
    }

    #[test]
    fn a_duration_outside_the_scale_is_refused() {
        assert!(params_from(args("jump", Some(0.0)), None).is_err());
        assert!(params_from(args("jump", Some(1e6)), None).is_err());
        assert!(params_from(args("jump", Some(f64::NAN)), None).is_err());
        assert!(params_from(args("jump", Some(1.5)), None).is_ok());
    }

    #[test]
    fn an_unknown_entry_pose_is_refused() {
        let posed = SkillAddArgs { entry_pose: Some("sitting".to_owned()), ..args("jump", Some(1.0)) };
        let said = params_from(posed, None).expect_err("unknown pose");
        assert!(said.contains("`entry_pose` is `sitting`"), "{said}");
    }
}
