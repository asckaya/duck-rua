# Tools

> **English** · [中文](zh-CN/tools.md)

The 22 tools are everything the model can see. Every action has an end state, every failure is
attributed to a `stop`, and every one of them carries a `hint` saying what to do next.

| tool | what it is for | what comes back |
|---|---|---|
| `observe` | one read of everything: pose, voltage, policy, who is driving, whether it would be refused, the nearest zone of head depth, where the map puts the duck, and how big that map is. Moves nothing; `json: true` returns the structured observation instead of the sentence | `text`, optionally JSON |
| `where` | coordinates only, with the `frame` name: `odom` (default) or `map` | `frame odom  x=… y=… yaw=…`; `frame: map` needs `mapd` |
| `see` | take a look ahead, optionally after aiming the head at `x`/`y`/`z` (trunk frame, metres). Returns an **image** and the pose/time it was taken at; the recognition is the model's job | `text` + JPEG |
| `scan` | turn around and look. `steps` 1–8, `images` 0–4 (fewer than the steps means evenly spaced), about 14 kB of base64 each; the first line says where and when the sweep started | `job`; `wait` gives `text` + up to 4 pictures |
| `head` | the head's four joints in radians (`neck_pitch`, `head_pitch`, `head_yaw`, `head_roll`); omitted joints keep their angle, `alpha` overrides the glide rate | `ok` / out of range |
| `step` | body frame: `forward` metres, `left` metres, `turn` radians. The turn happens first | `job`; `wait` gives `stop` + `travelled_m` |
| `goto` | a point in `frame` `odom` (default) or `map`, closed loop to 5 cm / 0.12 rad | `job`; `wait` gives `stop` + `err_m` + `err_yaw_rad` |
| `place` | named places: `remember` (frame `map` or `odom`), `forget`, `list`, `goto` | `ok` / the saved names |
| `drive` | a given twist for a fixed time, or `chunks` — up to 8 `[vx, vy, vyaw, seconds]` segments replayed back to back (a VLA prefix); twists are clamped by `motion::cap` | `job`; `wait` gives `stop` + `travelled_m` |
| `act` | run a one-shot skill, its name read from `robot.policies`; `command` `[x,y,z]` is the target a policy-driven skill takes, in metres | `ok` / the reason it was refused |
| `wait` | collect one action's result; with no `job`, whichever ends first. `timeout_s` defaults to waiting it out (300 s ceiling), and you may ask for less | `stop` + numbers, or "still queued / still running" |
| `cancel` | stop one action by `job`; with no `job`, stop them all and stop the duck | `cancelled` |
| `stop` | stop now, without consulting the model | `stopped` |
| `speak` | say something through the duck's own speaker (needs `[tts] play`; says so plainly if it cannot) | `ok` / no mouth, or synthesis failed |
| `say` | play a sound: `greet` `inquire` `chirp` `peck` `alarm` `coo` `wheee` `bwep` | `ok` / unknown name |
| `settle` | what the body is doing rather than where it is going: `wake` (start the walking policy, power up to home, end a seat) / `rest` (sit → rest pose → power down → restart the servos, ending limp) / `limp` (power down in place, it will sag) / `reboot` (restart the servos, ending with torque off) | `ok` / the four names |
| `play` | the duck's own games: `soccer` (find the ball, walk to it, kick, it drives itself) / `theremin` (depth as an instrument, your hand is the pitch) / `chorale` (find other ducks and sing together, `piece` by name or id) / `laser` (follow a dot on the floor) | `ok` / the reason it was refused |
| `face` | continuous expression: `mouth` 0–1 open and shut, the head lamp on/off, in `color` (white red green blue yellow cyan magenta) and `brightness` 0–1 | `ok` / out of range, or no lamp |
| `volume` | the speaker level in percent; omit `level` to read it, `0` mutes | `ok` / over 100, or no mixer |
| `posture` | a standing offset: `z` crouch (metres), `roll`/`pitch` (radians); **cannot walk while held** (the daemon switches to the stand network), `active:false` returns to neutral at once | `ok` / asking for an offset and a reset at the same time |
| `mode` | how it drives: `walk` on two legs, `roller` on wheels (no gait dead zone, cannot strafe); `roller` needs a `roller_*` policy in the skill table and is refused outright without one | `ok` / the modes this duck can drive |
| `autonomy` | hand the body to `autod` (`on:true`) or take it back (`on:false`); while it is out, the moving tools stand aside | `ok` / the reason it was refused |

`step` is the default "what a person said": `forward 0.5` is half a metre forward no matter what
frame you are thinking in. `goto` takes `frame: odom` (default — the origin is fixed at boot, the x
axis is the heading at that moment, and the duck turning does not turn the axes) or `frame: map`
(`mapd`'s frame, which survives reboots). To speak in body terms, use `step`.

When `scan` is asked for fewer images than steps they are taken evenly, so `steps 4, images 2`
shoots the first and third headings.

## An action is a job

`goto`, `step`, `drive`, `scan` and `place goto` return a job id immediately; the action runs in
the background and `wait` collects it.

- **One hand on the duck at a time**: a second action queues, and sends no command until it has the
  wheel. Queuing is not failure, and `wait` says it is queued.
- **`wait`'s `timeout_s` is how long *I* will wait, not how long it may run**: the default is to wait
  the action out, asking for less than its budget is legal and gets back "still running".
- **`cancel` stops the one you named**: a queued action has no twist, so cancelling it does not move
  the duck; cancelling everything (no `job`) does stop it. To stand still this instant, use `stop`.
- A WASD press on the panel or a touch on the gamepad counts as preemption — the running action ends
  as `preempted` and the duck stands still.
- **`executed` is stated separately**: `none` (no command was sent), `some` (one was), `unknown` (the
  connection died after sending). `reached` may be `none` too: when the start is already inside the
  tolerance there is nothing for the duck to drive.

## Stop reasons

| `stop` | meaning | what to do |
|---|---|---|
| `reached` | it is there | — |
| `timeout` | it timed out by itself | a smaller target, or a longer `timeout_s` |
| `stalled` | the command went out and the duck did not move (gait dead zone, held down, legs not getting purchase) | a bigger step, or look at `observe` |
| `diverging` | further away tick after tick | `observe` again; usually it is chasing a drifting coordinate |
| `preempted` | someone took the wheel while it was driving (gamepad, `autod`, another process) | do not grab it back, say so |
| `fallen` | it fell; wait for `autod` to get up | wait 6 s, then `observe` |
| `yielded` | the gamepad is driving | do not retry, wait |
| `taken` | the duck is in its own program, or someone else holds the wheel | do not retry, say so |
| `not_homed` | the policy just loaded and it is not standing yet | wait, and `observe` until `homed=yes`; `settle wake` starts it |
| `disabled` | policies are switched off in the robot's configuration (`[policy] enabled = false`) | nothing will drive it; turn that on and restart `robotd` |
| `unknown` | the daemon has not answered with its policy yet | wait a second, `observe` |
| `low_battery` | below the floor | charge it |
| `blocked` | something is directly ahead | turn, or take another route |
| `no_telemetry` | no fresh frame (link down, or the daemon wedged) | check `robotd` |

## The guard chain

In order, and the first hit returns. Items 2–5 only answer; they send nothing.

1. `fallen` — it fell; wait up to 6 s for `autod` to get it up
2. `yielded` — the gamepad is driving (`move.source == "padd"` and it is not the deadman)
3. `yielded` — the gamepad just let go (`pad_handback`, 1.5 s by default: 0.5 s of deadman plus 1 s
   for `autod`)
4. `taken` — `autonomous` is true, the duck is running itself
5. `taken` — `move.source` is a live writer that is neither us nor `padd`
6. `disabled` — `robot.policies` says `enabled: false`; waiting would wait for nothing
7. `not_homed` / `unknown` — not standing yet, or the daemon has not answered; a 6 s grace, and
   nothing is sent while waiting
8. `low_battery` — below 6.9 V
9. `blocked` — something within 25 cm ahead and the action is forward; the probe *is* the command
   this tick would send
10. the caller timed out / cancelled / panicked — `robot.stop()`

`observe`'s `drive` line gives `source`, `pad_held`, `autonomous` and `clamped_by`, so the model
knows whether the wheel is its before it looks.

The `tof` line gives the nearest zone of head depth: `tof    8x8 raw, 49 of 64 zones ranged;
nearest 0.376 m at row 7 col 6`, and with no sensor it says why (`no reading (tofd not answering;
it is a separate daemon)` if `tofd` is missing). It reports a row and a column rather than a
direction, because a zone is in the sensor's frame and turning it into "ahead and to the left" takes
the head's forward kinematics. The head looks down, so the nearest zone is usually the floor in
front of it, which is why `guard`'s `blocked` does not use it (`blocked` uses the command this tick
would send plus the forward ToF cone — see [`contracts.md`](contracts.md)).
