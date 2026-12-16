# Contracts
- `robot.move` is a notify with a 500 ms deadman; motion jobs poll state at the guard tick.
- Guard stop order: `fallen`, `yielded`, `taken`, `disabled`, `not_homed`, `low_battery`, `blocked`, `timeout`.
- Tool calls are stateless except `Jobs`, conversation history, places and config. `stop` cancels jobs and bypasses the catalog throttle.
- Observation is built from the latest `robot.state`, `health`, `policies`, `model`, `vetbook`, `bindings`, `map.grid`; stale telemetry blocks motion.
- Config is `agentd.toml`; `SOUL.md` beside it is capped at 20,000 characters and appended to the system prompt after operating rules.
- Acceptance: every mutating tool returns a structured `Output` with stable `code` and failure reason.
