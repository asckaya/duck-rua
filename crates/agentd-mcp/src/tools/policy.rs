use super::{Output, Tools, args, told};
use duck_ipc_proto::{PoliciesResult, SkillParams, SkillsResult};
const MAX_DURATION_S: f64 = 60.0;
impl Tools {
    pub async fn skills(&self, _args: SkillsArgs) -> Output {
        self.warm().await;
        match self.duck.skills_now().await {
            Ok(table) => Output::ok(answer_skills(&table)),
            Err(error) => match self.duck.skills_table() {
                Some(cached) => Output::ok(format!("({error}; list from last poll)\n{}", answer_skills(&cached))),
                None => Output::fail(format!("the daemon did not answer: {error}")),
            },
        }
    }
    pub async fn policy_list(&self, _args: PolicyListArgs) -> Output {
        self.warm().await;
        match self.duck.policies_now().await {
            Ok(policies) => Output::ok(describe_policies(&policies)),
            Err(error) => match self.duck.policies() {
                Some(cached) => Output::ok(format!("({error}; list from last poll)\n{}", describe_policies(&cached))),
                None => Output::fail(format!("the daemon did not answer: {error}")),
            },
        }
    }
    pub async fn policy_load(&self, args: PolicyLoadArgs) -> Output {
        self.warm().await;
        if let Err(said) = absolute("policy_load", "path", &args.path, args.path.eq_ignore_ascii_case("none")) {
            return Output::fail(said);
        }
        match self.duck.load_policy(&args.slot, &args.path).await {
            Ok(r) => told(r.accepted, r.reason, || {
                if args.path.eq_ignore_ascii_case("none") {
                    format!("`{}` is empty now", args.slot)
                } else {
                    format!("`{}` runs {} now", args.slot, args.path)
                }
            })
            .map_or_else(Output::fail, Output::ok),
            Err(e) => Output::fail(format!("`{}` was refused: {e}", args.slot)),
        }
    }
    pub async fn skill_add(&self, args: SkillAddArgs) -> Output {
        self.warm().await;
        let asked = self.duck.skills_now().await.ok();
        let cached = self.duck.skills_table();
        let params = match params_from(args, asked.as_ref().or(cached.as_deref())) {
            Ok(params) => params,
            Err(said) => return Output::fail(said),
        };
        let name = params.name.clone();
        let asked = describe(&params);
        match self.duck.set_skill(params).await {
            Err(error) => Output::fail(format!("`{name}` was refused: {error}")),
            Ok(result) => match told(result.accepted, result.reason, String::new) {
                Err(refusal) => Output::fail(refusal),
                Ok(_) => {
                    let now = self.duck.skills_now().await.ok();
                    let detail =
                        now.as_ref().and_then(|t| t.skills.iter().find(|s| s.name == name)).map_or(asked, describe);
                    Output::ok(format!("`{name}` is {detail} now"))
                }
            },
        }
    }
    pub async fn skill_remove(&self, args: SkillRemoveArgs) -> Output {
        self.warm().await;
        let name = args.name.trim();
        if name.is_empty() {
            return Output::fail("bad arguments for `skill_remove`: `name` is empty");
        }
        if let Some(table) = self.duck.skills_table()
            && table.built_in.iter().any(|b| b == name)
        {
            return Output::fail(format!("`{name}` is built in — nothing to remove"));
        }
        match self.duck.remove_skill(name).await {
            Ok(r) => told(r.accepted, r.reason, || format!("`{name}` is gone from this duck"))
                .map_or_else(Output::fail, Output::ok),
            Err(e) => Output::fail(format!("`{name}` was refused: {e}")),
        }
    }
}
fn answer_skills(table: &SkillsResult) -> String {
    if table.skills.is_empty() && table.built_in.is_empty() {
        return "this duck has no skills".to_owned();
    }
    let mut text = String::new();
    if !table.skills.is_empty() {
        text.push_str(&format!("skills, in `robot.do` order ({}):\n", table.skills.len()));
        for skill in &table.skills {
            text.push_str(&format!("  {:<14} {}\n", skill.name, describe(skill)));
        }
    }
    if !table.built_in.is_empty() {
        text.push_str(&format!("built in, driven by the daemon itself: {}\n", table.built_in.join(", ")));
    }
    text.trim_end().to_owned()
}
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
        text.push_str(&format!("  {:<12} {running}{}\n", slot.slot, if slot.overridden { "  *set here" } else { "" }));
    }
    text.trim_end().to_owned()
}
fn describe(skill: &SkillParams) -> String {
    let mut parts = Vec::new();
    parts.push(skill.duration.map_or_else(|| "no length".to_owned(), |d| format!("{d:.1} s")));
    if let Some(unwind) = skill.unwind_s.filter(|s| *s > 0.0) {
        parts.push(format!("+ {unwind:.1} s unwind"));
    }
    if let Some(scale) = skill.action_scale.filter(|s| (*s - 1.0).abs() > f64::EPSILON) {
        parts.push(format!("action_scale {scale}"));
    }
    parts.push(skill.path.clone().unwrap_or_else(|| "this robot's own set".to_owned()));
    parts.join(" · ")
}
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
fn params_from(args: SkillAddArgs, known: Option<&SkillsResult>) -> Result<SkillParams, String> {
    let name = args.name.trim().to_owned();
    if name.is_empty() {
        return Err("bad arguments for `skill_add`: `name` is empty".to_owned());
    }
    let existing = known.and_then(|t| t.skills.iter().find(|s| s.name == name));
    let duration = match args.duration {
        Some(d) => {
            let d = finite("skill_add", "duration", d)?;
            if d <= 0.0 || d > MAX_DURATION_S {
                return Err(format!(
                    "bad arguments for `skill_add`: `duration` is {d} s; more than 0 and at most {MAX_DURATION_S} s"
                ));
            }
            Some(d)
        }
        None if existing.is_some() => None,
        None => {
            return Err(format!(
                "bad arguments for `skill_add`: `{name}` is not on this duck, so `duration` is required"
            ));
        }
    };
    if let Some(path) = args.path.as_deref() {
        absolute("skill_add", "path", path, false)?;
    }
    let command = args.command.map(|v| triple("skill_add", "command", v)).transpose()?;
    let unwind = args.unwind.map(|v| triple("skill_add", "unwind", v)).transpose()?;
    let unwind_s = args.unwind_s.map(|v| finite("skill_add", "unwind_s", v)).transpose()?;
    if let Some(u) = unwind_s
        && !(0.0..=MAX_DURATION_S).contains(&u)
    {
        return Err(format!("bad arguments for `skill_add`: `unwind_s` is {u} s; between 0 and {MAX_DURATION_S} s"));
    }
    for (field, value) in [("action_scale", args.action_scale), ("gain_ratio", args.gain_ratio)] {
        if let Some(v) = value {
            let v = finite("skill_add", field, v)?;
            if v <= 0.0 {
                return Err(format!("bad arguments for `skill_add`: `{field}` is {v}; it is a multiplier"));
            }
        }
    }
    let entry_pose = match args.entry_pose.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("standing" | "seated") => args.entry_pose.clone(),
        Some(other) => {
            return Err(format!(
                "bad arguments for `skill_add`: `entry_pose` is `{other}`; use `standing` or `seated`"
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
args! { default SkillsArgs {} default PolicyListArgs {} struct PolicyLoadArgs {
        /// Slot name.
        slot: String,
        /// Absolute .onnx path, or `none`.
        path: String,
    }
    default SkillAddArgs {
        /// Skill name.
        name: String,
        /// Absolute .onnx path.
        path: Option<String>,
        /// Duration in seconds.
        duration: Option<f64>,
        /// Twist target [x,y,z].
        command: Option<[f64; 3]>,
        /// Unwind twist [x,y,z].
        unwind: Option<[f64; 3]>,
        /// Unwind seconds.
        unwind_s: Option<f64>,
        /// Chain mid-run requests.
        chain: Option<bool>,
        /// Output joint scale.
        action_scale: Option<f64>,
        /// Servo gain ratio.
        gain_ratio: Option<f64>,
        /// standing or seated.
        entry_pose: Option<String>,
    }
    struct SkillRemoveArgs {
        /// Skill name.
        name: String,
    }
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
