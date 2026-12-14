# Tools

> **English** · [中文](zh-CN/tools.md)

27 tools, one catalog: `crates/agentd-mcp/src/catalog.rs` holds every name, description and schema.
This page covers what the catalog cannot: jobs and stop reasons.

Motion tools (`goto`, `step`, `drive`, `scan`, `place goto`) return a job id at once and run in the
background; `wait` collects the result.

- One hand on the duck at a time: a second motion queues and sends nothing until it holds the wheel.
- `wait.timeout_s` is how long *the caller* waits, not the motion's budget; the default is to wait
  the motion out (300 s ceiling).
- `cancel` ends the named job; with no id it ends every motion and stops the duck.
- A pad press or panel teleop preempts a running motion (`preempted`).
- `executed` says whether a command was actually sent: `none`, `some`, `unknown`.

## Classes

`--tools` selects what the server advertises (a hidden tool is refused, not silently run):

| class | tools |
|---|---|
| `always` | observe, where |
| `locomotion` | step, goto, drive, act, settle, posture, play, wait, cancel, stop |
| `head` | head |
| `camera` | see, scan |
| `map` | place |
| `sound` | say, volume |
| `speech` | speak |
| `light` | face |
| `config` | mode, autonomy, skills, policy_list, policy_load, skill_add, skill_remove |

`--tools all,-camera` is a duck without a camera; `--tools always,locomotion` is a navigation-only
surface. Names work too (`--tools all,-play`). Unknown names fail at startup.

## Policies and skills

`skills` and `policy_list` read what the body is running; `policy_load`, `skill_add` and
`skill_remove` change it. Every write is one IPC call and `robotd` owns the file: it writes
`robotd.toml` and reloads itself, so nothing restarts here and this process never needs a write
handle on `/etc`.

What the daemon will not take comes back as its own sentence rather than a guess from here: a
graph that is not `obs[1,61] -> actions[1,14]`, a live swap while it is driving, a built-in skill
(`ground_pick`, `sit_toggle`) that has no entry to remove. `policy_load` needs an absolute path —
the daemon resolves nothing relative, because its working directory is not the caller's.

## Stop reasons

| `stop` | meaning | what to do |
|---|---|---|
| `reached` | goal inside tolerance | continue |
| `timeout` | ran out of time | nearer target or longer `timeout_s` |
| `stalled` | command sent, body did not move | bigger step, or `observe` |
| `diverging` | distance grew tick after tick | `observe`; the coordinate is drifting |
| `preempted` | someone took the wheel | do not retry, say so |
| `fallen` | duck fell | wait for it to get up, then `observe` |
| `yielded` | person on the pad | wait |
| `taken` | duck's own program, or another driver | wait, do not fight |
| `not_homed` | policy loaded but not standing | wait; `settle wake` starts it |
| `disabled` | policies off in configuration | enable in `robotd.toml`, restart |
| `unknown` | policy state not reported yet | wait a second, `observe` |
| `low_battery` | below 6.9 V | charge |
| `blocked` | obstacle within 25 cm ahead | turn or take another route |
| `no_telemetry` | no fresh frame | check `robotd` |

## Guard order

First hit returns; items 2–5 answer without sending anything.

`fallen` → `yielded` (pad held) → `yielded` (pad released < 1.5 s ago) → `taken` (`autonomous`) →
`taken` (live foreign writer) → `disabled` → `not_homed`/`unknown` (6 s grace) → `low_battery` →
`blocked` (forward command only) → caller timeout / cancel.

`observe` reports the same facts: `drive` carries `source`, `pad_held`, `autonomous`, `clamped_by`;
`tof` carries the nearest zone. The zone is in the sensor frame (row, column), not a direction.
