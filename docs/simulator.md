# Simulator
- `cargo xtask sim setup` prepares Python/MuJoCo env and daemons; `cargo xtask sim up` starts robotd/tofd/mapd/mediad; `cargo xtask sim e2e` runs the end-to-end check.
- Sim cameras: HTTP head camera `/frame`; simulator view TCP `127.0.0.1:7902` (raw header + RGB frames).
- Panel default `http://<host>:8770`; `[camera] degrade = true` blurs/noises/lowers quality.
- `cargo xtask demo` runs the fake-daemon demo; `cargo xtask try` runs the simulator walkthrough.
