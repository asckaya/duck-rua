# Training interface
- Python env: `python/rua_env` (`uv sync`); Gym-style wrapper drives the same MCP tools.
- Contract: observation -> tool call -> wait/result; motion tools expose `job` id and `report`/`code`/`failed` fields.
- Coordinates are metres/yaw radians in odometry/map frames; guard stops are terminal and explicit.
- See `crates/agentd-mcp/src/catalog.rs` for authoritative names, schemas and descriptions.
