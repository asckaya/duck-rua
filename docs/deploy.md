# Deploy

> **English** · [中文](zh-CN/deploy.md)

Target: `~/agentd/bin/agentd` plus `~/.config/agentd/agentd.toml` (`0600`). Other daemons untouched.

```
robotd ──/run/robotd.sock──┐
mediad ── :8080/frame ─────┼── agentd ── http://<lan>/v1 ── LLM / ASR / TTS
xiaozhi ── sound card ─────┘      └─ panel 0.0.0.0:8770
```

The user agentd runs as must be in the `robot` group (socket access).

## Commands

```sh
cargo xtask deploy                   # build, copy, read-only self-check, curl endpoints
cargo xtask deploy --check-only
cargo xtask deploy --dry-run
```

Undo: `rm -rf ~/agentd ~/.config/agentd`.

## Personality

Put an optional `SOUL.md` next to the active `agentd.toml` — by default
`~/.config/agentd/SOUL.md`. agentd reads it at startup and appends it to the model's system prompt
as the duck's voice, tone, and style. Missing or blank is fine and uses the default prompt; the
base robot rules still take precedence. The file is trimmed and capped at 20,000 characters;
restart agentd after changing it.

```md
# SOUL.md - Who You Are

- Skip filler and get to the point.
- Have opinions; say when an idea is bad.
- Be concise unless depth is actually useful.
```

## Cross-compile

```sh
rustup target add aarch64-unknown-linux-musl
RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
```

| build | size | C toolchain |
|---|---|---|
| `-p agentd` | 3.0 MB | no |
| `--features web,think,mcp` | 9.8 MB | no |
| `--features https` | 12.9 MB | yes |
| `--features web,think,mcp,wake` | 10.8 MB | yes (`aarch64-linux-gnu-gcc`) |

`wake` links sherpa-onnx and onnxruntime (glibc), so deploy switches to
`aarch64-unknown-linux-gnu` and copies the two `.so` files and models to `~/agentd/lib` and
`~/agentd/models/kws`. Downloads are cached in `.cache/`.

## systemd

`deploy/agentd.service` is a user unit (sound card and config belong to the duck's account).

```sh
cargo xtask service install     # copy, enable --now, linger
cargo xtask service restart|status|logs|uninstall
```

`Restart=always`, `RestartSec=2`, no `After=robotd.service`. `install` kills a hand-started agentd
(it holds 8770 and the sound card). Linger needs root once:
`sudo loginctl enable-linger microduck`.

## Who is driving

`robotd`'s twist slot is last-writer-wins.

- Pad driving: agentd answers only, and waits `pad_handback` (1.5 s) after release.
- `autonomous` or a foreign `move.source`: agentd answers only.
- Otherwise the skill loop re-sends at 20 Hz.

## Coordinates

`goto` takes odom: origin at boot, x along the boot heading, resets every boot, drifts ~0.3 %/m.
`where` yaw is positive left.

| how | needs | lasts |
|---|---|---|
| `step --forward 0.5` | nothing | one conversation |
| named place (odom) | walking it once | this boot |
| `mapd` map frame | `mapd` + `[map] enabled` | across boots |
