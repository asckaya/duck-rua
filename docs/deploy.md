# Deploy
- Build host binary: `cargo build -p agentd --release --features web,think,mcp,http,wake`.
- Static arm64 musl binary: `just arm`.
- Config: `$XDG_CONFIG_HOME/agentd/agentd.toml` (default `~/.config/agentd/agentd.toml`), optional `SOUL.md` beside it.
- Service units: `agentd.service`, `agentd-listen.service`; default sockets: `/run/robotd.sock`, `/run/tofd/tof.sock`, `/run/mapd/map.sock` (override with `--socket`, `--tof`, `--map`).
- Logging: `--log FILTER` (EnvFilter syntax, default `info`), `--log-file PATH`, `--log-format text|json`.
- Runtime dependencies: Unix sockets for `robotd`/`tofd`/`mapd`, HTTP camera, optional LLM/ASR/TTS endpoints, `arecord` for microphone.
