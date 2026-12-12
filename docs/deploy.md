# Deploy

> **English** · [中文](zh-CN/deploy.md)

The target state: one more process on the board, `~/agentd/bin/agentd`, and one file of
configuration, `~/.config/agentd/agentd.toml` (`0600`, keys included). `robotd`, `mediad`, `tofd`
and xiaozhi are left alone.

```
robotd ──/run/robotd.sock──┐
mediad ── :8080/frame ─────┤
xiaozhi ── sound card ─────┴── agentd ── http://<lan>/v1 ── LLM / ASR / TTS
                                 └─ panel 0.0.0.0:8770 (the address a phone or laptop uses to reach the duck; `--addr 127.0.0.1:8770` to keep it local)
```

agentd reads `robotd.sock`, so the user it runs as has to be in the `robot` group. Recognition and
synthesis are on the network and take no sound card on the board.

## Scripts

```
cargo xtask deploy                  # build + copy up + read-only self-check + hit the endpoints from the board
cargo xtask deploy --check-only      # endpoints only
cargo xtask deploy --dry-run         # print what it would do
```

The steps: cross-compile → print host / arch / uptime / free memory / whether the socket is there /
whether another agentd is running → **curl every non-loopback endpoint in the config from the board
itself** → copy the binary and the config → run `--version` and `observe` (read-only, the duck does
not move).

To undo: `rm -rf ~/agentd ~/.config/agentd`.

## Cross-compiling

```sh
rustup target add aarch64-unknown-linux-musl
RUSTFLAGS="-C linker=rust-lld" cargo build --release --target aarch64-unknown-linux-musl -p agentd
```

| build | size | C toolchain |
|---|---|---|
| `-p agentd` | 3.0 MB | no |
| `--features web,think,mcp` | 9.8 MB | no |
| `--features https` | 12.9 MB | yes (`aws-lc-rs`) |
| `--features web,think,mcp,wake` | 10.8 MB | yes (`aarch64-linux-gnu-gcc`) |

`wake` is the one feature that changes the **target triple**: it wants `libsherpa-onnx-c-api.so` and
`libonnxruntime.so` (41 MB, glibc), and static musl will not link them. So `cargo xtask deploy` on seeing
`wake` switches to `aarch64-unknown-linux-gnu`, and copies the two `.so` files, four models and
`deploy/wake-keywords.txt` up into `~/agentd/lib` and `~/agentd/models/kws` as well. Both are
one-time downloads cached in `.cache/` (already in `.gitignore`), so the first deployment costs an
extra 45 MB of traffic.

```sh
cargo xtask deploy --features web,think,mcp,wake
```

The default carries no TLS. To talk to an https endpoint, add `https` to `AGENTD_DEPLOY_FEATURES`
and have a C cross toolchain ready.

## Starting at boot

`deploy/agentd.service` is a **user unit**, running under the duck's own account: the speaker is
`/dev/snd` in the `audio` group and the config is in `~/.config/agentd/`, both of which belong to
that account. `cargo xtask service` is its whole interface:

```sh
cargo xtask service install     # copy the unit, enable --now, turn on linger
cargo xtask service restart
cargo xtask service status
cargo xtask service logs
cargo xtask service uninstall
```

The unit's `ExecStart` names the file with `--config %h/.config/agentd/agentd.toml`. Apart from
that path agentd only knows `$XDG_CONFIG_HOME/agentd/agentd.toml`; the `/etc/microduck/` on the
board is an install directory, not a settings file, and is never read. `Restart=always`,
`RestartSec=2`, and no `After=robotd.service` — restarting a daemon should not restart the agent
with it.

`install` will `pkill` a hand-started process (it holds 8770 and the sound card, and the unit would
fail to start).

**linger** is the one step that needs root: `sudo loginctl enable-linger microduck`. Without it the
user manager dies with the last login session and agentd stops with it.

## Who is driving

Three parties: the gamepad (`padd`), `autod`, and agentd. `robotd`'s slot is last-writer-wins.

- The gamepad is driving: agentd only answers and sends nothing; after the gamepad lets go it waits
  another `pad_handback` (1.5 s = 0.5 s of deadman plus 1 s for `autod`).
- `autonomous` is true, or `move.source` is someone else: agentd only answers and sends nothing.
- Otherwise the skill layer re-sends a twist at 20 Hz.

## "Go somewhere"

`goto` eats odom coordinates: the origin is fixed at boot, the x axis is the heading at that moment,
and the duck turning does not turn the axes. `where`'s `yaw` is positive to the left. The origin
resets at every boot and long distances drift, on the order of 0.3% per metre (in simulation).

| how | what it needs | how far it is good |
|---|---|---|
| `step --forward 0.5` | nothing | any single conversation |
| a named place (a remembered odom pose) | walking it once | this boot |
| the `mapd` map frame | upstream `mapd` + `[map] enabled` | across boots |

`where --frame map` and the `observe` map line read `map.status` every two seconds, and say so when
there is no map daemon to answer instead of inventing a pose.
