# Tools
Categories and schemas live in `crates/agentd-mcp/src/catalog.rs`; dispatch is in `crates/agentd-mcp/src/tools/mod.rs`.
- Locomotion tools (`goto`, `step`, `drive`, `scan`) return a `job` id; `wait` collects `report` or failure, `cancel` stops by id or all.
- Motion results use stop reasons from guard/planner (`reached`, `timeout`, `blocked`, `preempted`, etc.) and include error metres/yaw, elapsed ms, frames, travelled metres.
- `observe`/`where`/`see` are read-only; `see` and `scan` return resized JPEG images.
- `act` runs a named skill; `settle` controls rest/wake/limp/reboot; `posture`, `mode`, `autonomy`, `play`, `face`, `volume`, `speak`, `say` control body/sound.
- Places persist in `$XDG_CACHE_HOME/agentd/places.json`; `policy_*`/`skill_*` edit daemon policies and skills.
- Failures classify as `refused`, `invalid`, `unavailable`, `timeout`, or `failed`.
