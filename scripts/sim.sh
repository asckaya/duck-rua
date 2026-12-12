#!/bin/sh
# One duck, simulated: MuJoCo physics on one side, the real `robotd` on the other.
#
#   scripts/sim.sh setup                 # a python venv for MuJoCo + the daemons this needs, once
#   scripts/sim.sh up                    # body + robotd, headless
#   scripts/sim.sh --set view=true up    # ... with the MuJoCo window open
#   scripts/sim.sh --set camera=true --set media=true up   # ... plus the two pictures the panel shows
#   eval "$(scripts/sim.sh env)"         # SOCK=… TOF=…
#   cargo run -p agentd -- observe
#   scripts/sim.sh down
#
# The body is `sim/microduck_sim` — vendored upstream code, Apache-2.0, with our third-person view
# added. The daemon is `robotd --sim`, which is the real daemon with the servo bus replaced by a
# socket: control loop, policies, safety, fall detection, odometry and the whole IPC surface are the
# code that runs on a real duck.
#
# `daemon/microduck-feetech-src/scripts/duck-sim up` is the full arrangement (configd, updaterd,
# sounds, several ducks) and is the right tool on Linux. Two upstream bugs keep it — and this
# script's `robotd` — from building on macOS at the pinned commit:
#
#   * `configd/src/wifi_ssh.rs:57` calls `libc::CLOCK_BOOTTIME`, which does not exist on Darwin;
#   * `robotctl/src/main.rs:4730` builds a `SkillDef` without `phase_end`/`phase_period`, anywhere.
#
# Neither is on the path between the agent and the robot, so `setup` builds only robotd (+ mediad
# for the camera). Both bugs are worth reporting upstream; they are not ours to paper over.
#
# Parameters live in `sim/config.toml`: one file, one place to see what a stack is made of.
# `-c FILE` reads a different file; `--set key=value` changes one setting for one run. Nothing is
# read from the environment, so a stack is always the file plus the flags someone typed — there is
# no third place for a value to hide in whatever shell happens to be running.
#
#   scripts/sim.sh config         # what this shell resolved, after the flags
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SIM="$ROOT/sim"
CONFIG="$SIM/config.toml"

usage() {
    cat >&2 <<'USAGE'
usage: scripts/sim.sh [-c FILE] [--set key=value]... <command>

  -c, --config FILE   the settings to read (default: sim/config.toml)
      --set key=value change one setting for this run, repeatable
                      (ports.body=7900, media=true, mode=fidelity)

commands
  setup    a python venv for MuJoCo, then build robotd, tofd and mediad
  up       body + robotd, headless; --set view=true for the MuJoCo window
  down     stop everything this state directory holds
  status   what is running, next to what the settings asked for
  env      the exports an agent needs: eval "$(scripts/sim.sh env)"
  config   every resolved setting
  log      tail a log: robotd (default), body, fidelity, tofd, mediad
USAGE
}

CMD=""
SETS=""
while [ $# -gt 0 ]; do
    case "$1" in
        -c | --config)
            [ $# -ge 2 ] || { usage; exit 2; }
            CONFIG="$2"
            shift 2
            ;;
        --set)
            [ $# -ge 2 ] || { usage; exit 2; }
            case "$2" in
                *=*) ;;
                *) echo "sim: --set wants key=value, not '$2'" >&2; exit 2 ;;
            esac
            SETS="$SETS $2"
            shift 2
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        -*)
            echo "sim: no option $1" >&2
            usage
            exit 2
            ;;
        *)
            CMD="$1"
            shift
            break
            ;;
    esac
done
[ -n "$CMD" ] || CMD=up

# TOML, read with awk rather than a library: this script runs before the venv exists (that is what
# `setup` creates) and on a macOS whose `python3` is 3.9, which has no `tomllib`. The subset below
# is the whole subset a config file needs — `[section]`, `key = "string" | number | true|false`,
# `#` comments — and anything outside it is an error rather than a silently ignored line.
#
# Output is one `section.key<TAB>value` line per setting; the case below is the allow-list, so a
# key nobody reads is a mistake the file's author hears about.
read_config() {
    awk '
        { sub(/\r$/, "") }
        /^[ \t]*(#|$)/ { next }
        /^[ \t]*\[/ {
            line = $0
            sub(/^[ \t]*\[/, "", line)
            sub(/\][ \t]*$/, "", line)
            if (line == "" || line ~ /^[^A-Za-z0-9_.-]/) {
                printf "sim: bad section header: %s\n", $0 > "/dev/stderr"
                failed = 1
                exit 1
            }
            section = line
            next
        }
        {
            line = $0
            if (!(eq = index(line, "="))) {
                printf "sim: not a setting: %s\n", line > "/dev/stderr"
                failed = 1
                exit 1
            }
            key = substr(line, 1, eq - 1)
            value = substr(line, eq + 1)
            gsub(/^[ \t]+|[ \t]+$/, "", key)
            gsub(/^[ \t]+|[ \t]+$/, "", value)
            if (value ~ /^".*"$/) {
                value = substr(value, 2, length(value) - 2)
            } else if (value == "true" || value == "false") {
                value = (value == "true") ? 1 : 0
            } else if (value !~ /^-?[0-9]+(\.[0-9]+)?$/) {
                printf "sim: %s is not a string, number or boolean: %s\n", key, value > "/dev/stderr"
                failed = 1
                exit 1
            }
            if (section == "") print key "\t" value
            else print section "." key "\t" value
        }
    ' "$1" || exit 1
}

# The file says `true`/`false`; this shell compares `1`/`0`. A file written back out (robotd's
# own TOML) needs the words again.
toml_bool() {
    [ "$1" = 1 ] && echo true || echo false
}

bool() {
    case "$2" in
        true | 1) echo 1 ;;
        false | 0) echo 0 ;;
        *) echo "sim: '$1' is true or false, not '$2'" >&2; exit 1 ;;
    esac
}

number() {
    case "$2" in
        "" | *[!0-9.]*) echo "sim: '$1' is a number, not '$2'" >&2; exit 1 ;;
    esac
    echo "$2"
}

# A relative path is read from the repository root, not from wherever the shell is: a stack
# should not depend on which directory someone happened to be standing in.
abspath() {
    case "$1" in
        /*) echo "$1" ;;
        ./* | ../*) echo "$ROOT/${1#./}" ;;
        *) echo "$1" ;;
    esac
}

# `~` in the file means the caller's home, as it does in a shell.
tilde() {
    case "$1" in
        "~") echo "$HOME" ;;
        "~/"*) echo "$HOME/${1#\~/}" ;;
        *) echo "$1" ;;
    esac
}

# One key, one place it lands. The file and `--set` come through here together, so they cannot end
# up disagreeing about what a key means.
assign() {
    case "$1" in
        repo) CFG_REPO="$(abspath "$(tilde "$2")")" ;;
        rl) CFG_RL="$2" ;;
        daemons) CFG_DAEMONS="$2" ;;
        scenes) CFG_SCENES="$(tilde "$2")" ;;
        state) CFG_STATE="$(tilde "$2")" ;;
        python) CFG_PY="$(tilde "$2")" ;;
        mode) CFG_MODE="$2" ;;
        scene) CFG_SCENE="$2" ;;
        view) CFG_VIEW="$(bool view "$2")" ;;
        camera) CFG_CAMERA="$(bool camera "$2")" ;;
        media) CFG_MEDIA="$(bool media "$2")" ;;
        walk) CFG_WALK="$(tilde "$2")" ;;
        ports.body) CFG_PORT="$(number ports.body "$2")" ;;
        ports.frame) CFG_FRAME_PORT="$(number ports.frame "$2")" ;;
        ports.view) CFG_VIEW_PORT="$(number ports.view "$2")" ;;
        ports.media) CFG_MEDIA_PORT="$(number ports.media "$2")" ;;
        fidelity.latency_ms) CFG_LATENCY_MS="$(number fidelity.latency_ms "$2")" ;;
        fidelity.scale) CFG_SCALE="$(number fidelity.scale "$2")" ;;
        robot.policy_enabled) CFG_POLICY_ENABLED="$(bool robot.policy_enabled "$2")" ;;
        robot.audio_device) CFG_AUDIO_DEVICE="$2" ;;
        robot.media_quality) CFG_MEDIA_QUALITY="$2" ;;
        robot.media_source) CFG_MEDIA_SOURCE="$2" ;;
        *) echo "sim: unknown setting '$1' (in $CONFIG or --set)" >&2; exit 1 ;;
    esac
}

[ -f "$CONFIG" ] || { echo "sim: no $CONFIG" >&2; exit 1; }
seen=""
while IFS="$(printf '\t')" read -r name value; do
    assign "$name" "$value"
    seen="$seen $name"
done <<EOF
$(read_config "$CONFIG")
EOF

for item in $SETS; do
    assign "${item%%=*}" "${item#*=}"
    seen="$seen ${item%%=*}"
done

# Every key is required: a file that forgot one is a file whose author meant something by it.
for required in repo rl daemons scenes state python mode scene view camera media walk \
                ports.body ports.frame ports.view ports.media \
                fidelity.latency_ms fidelity.scale \
                robot.policy_enabled robot.audio_device robot.media_quality robot.media_source; do
    case "$seen " in
        *" $required "*) ;;
        *) echo "sim: no '$required' in $CONFIG" >&2; exit 1 ;;
    esac
done

CHECKOUT="$CFG_REPO"
RL="$CHECKOUT/$CFG_RL"
DAEMONS="$CHECKOUT/$CFG_DAEMONS"
PORT="$CFG_PORT"
FRAME_PORT="$CFG_FRAME_PORT"
MEDIA_PORT="$CFG_MEDIA_PORT"
VIEW_PORT="$CFG_VIEW_PORT"
STATE="$CFG_STATE"
# Where the MJCF lives: vendored `sim/microduck_sim/body_server.py` resolves it from the same
# variable, so the scene and the loader never disagree about the directory.
SCENES="$CFG_SCENES"
[ -n "$SCENES" ] || SCENES="$RL/src/mjlab_microduck/robot/microduck"
# `mode = "sim"` is the ideal wire: the pose robotd reports is where the duck is, within a few
# millimetres, and every frame arrives. `mode = "fidelity"` puts a drifting wire in front of
# robotd, so what the model sees is what a duck on a table can actually tell it: an integrated
# pose that slides, a jittered 45 ms delay, a pack that sags under load. Tests use sim.
FIDELITY="$STATE/fidelity.sock"
TOFD_SOCK="$STATE/tofd.sock"
case "$CFG_MODE" in
    sim | fidelity) ;;
    *) echo "sim: mode is 'sim' or 'fidelity', not '$CFG_MODE'" >&2; exit 1 ;;
esac
# Which wire is up is a fact about the machine, not a setting: `up` starts the one the file names,
# but `status`, `env` and `down` have to describe the stack that is actually running — otherwise a
# stack started with `--set mode=fidelity` gets reported as sim, with the wrong socket path.
WIRE="$CFG_MODE"
if [ -S "$FIDELITY" ] && [ "$CFG_MODE" = sim ]; then
    WIRE=fidelity
fi
case "$WIRE" in
    sim) SOCK="$STATE/duck.sock" ;;
    fidelity) SOCK="$FIDELITY" ;;
esac
ROBOTD_SOCK="$STATE/duck.sock"
OS="$(uname -s)"

die() { echo "sim: $*" >&2; exit 1; }
say() { echo "== $*" >&2; }

# Our own venv, so this repository is the thing you install. The upstream checkout is then only a
# place meshes and daemons come from.
if [ -n "$CFG_PY" ]; then
    PY="$CFG_PY"
elif [ -x "$SIM/.venv/bin/python" ]; then
    PY="$SIM/.venv/bin/python"
elif [ -x "$RL/.venv/bin/python" ]; then
    PY="$RL/.venv/bin/python"
else
    PY="$SIM/.venv/bin/python"
fi

# A port is listening when something accepts a connection. `nc` is not on every Linux, and the
# python that is already here can answer the same question.
listening() {
    "$PY" - "$1" <<'PYEOF' 2>/dev/null
import socket, sys
s = socket.socket()
s.settimeout(0.3)
sys.exit(0 if s.connect_ex(("127.0.0.1", int(sys.argv[1]))) == 0 else 1)
PYEOF
}

wait_for_port() {
    i=0
    while [ "$i" -lt 150 ]; do
        listening "$1" && return 0
        i=$((i + 1))
        sleep 0.2
    done
    return 1
}

wait_for_socket() {
    i=0
    while [ "$i" -lt 100 ]; do
        [ -S "$1" ] && return 0
        i=$((i + 1))
        sleep 0.1
    done
    return 1
}

# One JSON-RPC line to a unix socket, one answer back. `robotd` speaks this and nothing else, and
# having a second, sloppier client here is how the two drift apart.
rpc() {
    "$PY" - "$1" "$2" "${3:-}" <<'PYEOF'
import json, socket, sys
path, method, params = sys.argv[1], sys.argv[2], sys.argv[3]
request = {"jsonrpc": "2.0", "id": 1, "method": method}
if params:
    request["params"] = json.loads(params)
s = socket.socket(socket.AF_UNIX)
s.settimeout(5)
s.connect(path)
s.sendall((json.dumps(request) + "\n").encode())
buf = b""
while b"\n" not in buf:
    chunk = s.recv(65536)
    if not chunk:
        break
    buf += chunk
line = buf.split(b"\n", 1)[0].decode()
print(line)
sys.exit(1 if '"error"' in line else 0)
PYEOF
}

setup() {
    [ -d "$SIM" ] || die "no $SIM"
    if [ ! -x "$SIM/.venv/bin/python" ] && [ -z "$CFG_PY" ]; then
        command -v uv >/dev/null 2>&1 ||
            die "uv is not installed — https://docs.astral.sh/uv/ (or pip install into sim/.venv yourself)"
        say "creating $SIM/.venv"
        # `uv sync` reads sim/pyproject.toml and honours sim/uv.lock, so two machines get the same
        # mujoco. A requirements file would work too and would drift the moment nobody re-pins it.
        ( cd "$SIM" && uv sync )
    fi
    [ -d "$DAEMONS" ] || die "no daemon checkout at $DAEMONS (repo = … in $CONFIG)"
    say "building robotd (and mediad, for the camera, and tofd for the head)"
    ( cd "$DAEMONS" && cargo build -p robotd )
    # The head's depth sensor is its own daemon (`tofd`, package `tof`) — nothing else touches
    # that bus. It speaks the same wire as robotd but on its own socket, so it is built and
    # started separately rather than folded in.
    ( cd "$DAEMONS" && cargo build -p tof ) || say "tofd did not build — the panel's depth grid will be empty"
    if ( cd "$DAEMONS" && cargo build -p mediad --features gstreamer ); then
        say "mediad built"
    else
        say "mediad did not build — the panel's head camera will be unavailable"
        case "$OS" in
            Darwin) say "  brew install gstreamer libnice-gstreamer" ;;
            *)      say "  apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libnice-dev" ;;
        esac
    fi
    say "done. next: scripts/sim.sh up"
}

policies() {
    POLICIES="$STATE/policies"
    mkdir -p "$POLICIES"
    # The set is `releases/<version>/` with `current` pointing at one of them, not a flat directory:
    # `seed-policies.sh` is the same script a board runs, and pretending otherwise here would mean
    # testing against a layout no robot has.
    if [ ! -f "$POLICIES/current/velstand.onnx" ]; then
        say "no policy set here — fetching the official one (needs the network once)"
        sh "$DAEMONS/scripts/seed-policies.sh" "$POLICIES" || true
    fi
    [ -f "$POLICIES/current/velstand.onnx" ] ||
        die "no current/velstand.onnx in $POLICIES; the fetch failed and a duck without a gait only sits"
}

# The gait that will actually be loaded: `walk =` if set, else the official velstand. Printed on
# `up` because "which model is walking" is the first thing to check when it does not walk.
walk_policy() {
    if [ -n "$CFG_WALK" ]; then
        [ -f "$CFG_WALK" ] || die "walk = $CFG_WALK does not exist"
        echo "$CFG_WALK"
    else
        echo "$POLICIES/current/velstand.onnx"
    fi
}

up() {
    [ -x "$PY" ] || die "no python at $PY — run: scripts/sim.sh setup"
    [ -d "$DAEMONS" ] || die "no daemon checkout at $DAEMONS (repo = … in $CONFIG)"
    [ -x "$DAEMONS/target/debug/robotd" ] || die "no robotd — run: scripts/sim.sh setup"
    "$PY" -c 'import mujoco' 2>/dev/null || die "$PY has no mujoco — run: scripts/sim.sh setup"

    down
    mkdir -p "$STATE"

    policies
    WALK="$(walk_policy)"
    say "gait $(shasum -a 256 "$WALK" 2>/dev/null | cut -c1-12 || sha256sum "$WALK" | cut -c1-12)  $WALK"
    # `stand = "none"`: velstand walks and stands, and there is no separate standing network. The
    # pre-v5 pair (alpha_walking + alpha_stand) does not walk in MuJoCo at all.
    cat > "$STATE/robotd.toml" <<TOML
[policy]
enabled = $(toml_bool "$CFG_POLICY_ENABLED")
walk = "$WALK"
stand = "none"
sitstand = "$POLICIES/current/alpha_sitstand.onnx"
ground_pick = "$POLICIES/current/alpha_ground_pick.onnx"
kick_left = "$POLICIES/current/ball_kick_left.onnx"
kick_right = "$POLICIES/current/ball_kick_right.onnx"
roulade = "$POLICIES/current/roulade.onnx"

[audio]
# No board codec here; robotd passes the device to aplay and logs the failure per sound.
device = "$CFG_AUDIO_DEVICE"

[emotions]
dir = "$DAEMONS/robotd/emotions"

[media]
# 640x360 at 30 is the rung that matches the body's camera, which renders 640x360. The sim camera
# reads raw frames with no handshake, so a mismatched rung is a picture nobody can read rather than
# an error the pipeline can recover from. (No backticks in here: this heredoc is unquoted, so a
# backtick would run the command it quotes.)
quality = "$CFG_MEDIA_QUALITY"
source = "$CFG_MEDIA_SOURCE"
TOML

    # The body is the only process that knows anything about physics, and it must be up before the
    # daemon's first `read`, because a failed exchange drops the socket for that tick.
    if [ "$CFG_VIEW" = 1 ]; then
        RUNNER="$PY"
        # macOS only: MuJoCo's viewer has to own the main thread, which is what `mjpython` is for.
        # Under plain `python` it raises and silently falls back to headless, which looks exactly
        # like "the window did not open". On Linux the normal interpreter is enough.
        if [ "$OS" = Darwin ] && [ -x "$(dirname "$PY")/mjpython" ]; then
            RUNNER="$(dirname "$PY")/mjpython"
        elif [ "$OS" = Darwin ]; then
            say "note: no mjpython beside $PY, so the window may not open on macOS"
        fi
        say "starting the body on 127.0.0.1:$PORT with a window (view = true)"
        VIEW=""
    else
        RUNNER="$PY"
        say "starting the body on 127.0.0.1:$PORT headless"
        VIEW="--headless"
    fi
    # An empty floor makes every walk look successful, so the default scene has a ball, a table, a
    # crate and a cone. A scene is a file in `sim/scenes/` named by the config, laid over the
    # upstream one; `"scene": "empty"` keeps the bare floor the upstream training scene ships.
    SCENE=""
    if [ "$CFG_SCENE" != empty ]; then
        [ -f "$SIM/scenes/$CFG_SCENE.xml" ] ||
            die "no sim/scenes/$CFG_SCENE.xml (config says scene = '$CFG_SCENE')"
        if [ -f "$SCENES/scene.xml" ]; then
            sed "s|@SCENES@|$SCENES|g" "$SIM/scenes/$CFG_SCENE.xml" > "$STATE/scene_$CFG_SCENE.xml"
            SCENE="--scene $STATE/scene_$CFG_SCENE.xml"
            say "scene $CFG_SCENE"
        else
            say "note: no upstream scene at $SCENES, so the floor stays empty"
        fi
    fi
    EYES=""
    if [ "$CFG_CAMERA" = 1 ]; then
        EYES="--cameras a --frame-port $FRAME_PORT --camera-fps 30"
        say "head camera on 127.0.0.1:$FRAME_PORT (camera = true)"
    fi
    if [ "$CFG_MEDIA" = 1 ]; then
        # One renderer for the panel's outside view. It needs nothing from `mediad`: the panel asks
        # `agentd` for it, and `agentd` decodes the same header the body sends a camera pipeline.
        EYES="$EYES --view-port $VIEW_PORT"
        say "simulator view on 127.0.0.1:$VIEW_PORT"
    fi
    # `PYTHONPATH` rather than an install: the body is three files and a `-m`, and an editable
    # install would put a `.pth` in the venv that this script then has to keep track of.
    # `exec` inside the subshell, and the redirects on the subshell: a plain `( ... & )` leaves the
    # subshell alive for as long as the body runs, holding this script's stdout — which turns
    # `sim.sh up | tail` into a command that never returns, long after the stack is up.
    ( cd "$SIM" && MICRODUCK_RL="$RL" PYTHONPATH="$SIM" \
        exec nohup "$RUNNER" -m microduck_sim.body_server \
        --port "$PORT" --ducks 1 --keyframe SIT $VIEW $EYES $SCENE ) \
        > "$STATE/body.log" 2>&1 < /dev/null &
    echo $! > "$STATE/body.pid"
    wait_for_port "$PORT" || die "the body never listened — see $STATE/body.log"

    say "starting robotd"
    ORT_DYLIB_PATH="$(find "$(dirname "$PY")/../lib/python3"*/site-packages/onnxruntime/capi \
        \( -name 'libonnxruntime.so*' -o -name 'libonnxruntime*.dylib' \) 2>/dev/null | head -1)"
    [ -n "$ORT_DYLIB_PATH" ] || die "no onnxruntime library beside $PY — run: scripts/sim.sh setup"
    DUCK_RUNTIME_DIR="$STATE" ORT_DYLIB_PATH="$ORT_DYLIB_PATH" \
        nohup "$DAEMONS/target/debug/robotd" --sim "127.0.0.1:$PORT" \
        --params "$STATE/robotd.toml" --socket "$ROBOTD_SOCK" \
        > "$STATE/robotd.log" 2>&1 &
    echo $! > "$STATE/robotd.pid"
    wait_for_socket "$ROBOTD_SOCK" || die "robotd never created $ROBOTD_SOCK — see $STATE/robotd.log"

    # The depth sensor, on its own socket, reading the same body. `--sim` has `tofd` ask the
    # simulator for `{"op":"tof"}` instead of opening a SPI device, so the 8x8 it publishes is
    # ray-cast from the very pose the duck is standing in.
    if [ -x "$DAEMONS/target/debug/tofd" ]; then
        say "starting tofd on $TOFD_SOCK"
        nohup "$DAEMONS/target/debug/tofd" --sim "127.0.0.1:$PORT" --socket "$TOFD_SOCK" \
            > "$STATE/tofd.log" 2>&1 &
        echo $! > "$STATE/tofd.pid"
    else
        say "no tofd at $DAEMONS/target/debug/tofd — the depth grid will be empty (scripts/sim.sh setup)"
    fi

    if [ "$CFG_MEDIA" = 1 ]; then
        if [ ! -x "$DAEMONS/target/debug/mediad" ]; then
            say "no mediad at $DAEMONS/target/debug/mediad — skipping the camera (scripts/sim.sh setup)"
        else
            # No `--rotate`: the default is the board's mount angle, and that is right here too. The
            # body's simulated camera is rolled to match the Zero 3W's mount, so a frame that skips
            # the turn shows a sideways room. Turning pixels in the pipeline would cost a core and
            # 22 fps; the daemon only tells, and the one consumer that cannot be told — a PNG in a
            # browser — is turned in `snapshot::png`, once per request.
            say "starting mediad on 127.0.0.1:$MEDIA_PORT (media = true)"
            nohup "$DAEMONS/target/debug/mediad" --config "$STATE/robotd.toml" \
                --sim-camera "127.0.0.1:$FRAME_PORT" --robot-socket "$ROBOTD_SOCK" \
                --frame-socket "$STATE/media.sock" --host 127.0.0.1 --web-port "$MEDIA_PORT" \
                --no-remote \
                > "$STATE/mediad.log" 2>&1 &
            echo $! > "$STATE/mediad.pid"
            # First run scans ~270 plugins and can take minutes; it is not a failure, and saying so
            # once is cheaper than making the next person time it again.
            if [ ! -d "$HOME/.cache/gstreamer-1.0" ]; then
                say "first run: mediad is scanning GStreamer's plugin registry, this can take a few minutes"
            fi
        fi
    fi

    # A freshly loaded policy holds the pose (`policy=held`, `homed=no`) and every move is refused
    # until the robot is told to stand. `robot.enable` with `on`, not `robot.init`: init
    # position-ramps to the home pose with nothing balancing, and this duck cannot hold a pose
    # without a policy driving it, so the ramp tips it flat. `enable` hands it straight to the
    # policy, which stands it up from seated.
    if [ "$WIRE" = fidelity ]; then
        # The wire is what makes the pose drift, so it has to be up before anything starts
        # integrating — including the stand-up below, which is the first thing that moves.
        say "putting a drifting wire between robotd and the client ($SOCK)"
        nohup "$PY" "$SIM/fidelity.py" --from "$ROBOTD_SOCK" --to "$FIDELITY" \
            --latency-ms "$CFG_LATENCY_MS" \
            --scale "$CFG_SCALE" \
            > "$STATE/fidelity.log" 2>&1 &
        echo $! > "$STATE/fidelity.pid"
        wait_for_socket "$FIDELITY" || die "the fidelity wire never came up — see $STATE/fidelity.log"
    fi

    say "enabling the robot (it will stand itself up)"
    rpc "$SOCK" robot.enable '{"on": true}' >/dev/null 2>&1 || true
    stood=no
    i=0
    while [ "$i" -lt 100 ]; do
        # Trunk height, not gravity: a duck sitting on its bottom has a vertical trunk too, so
        # gravity alone calls a seated duck standing. STAND is 0.12, SIT is 0.07.
        read_z="$("$PY" - "$PORT" <<'PYEOF' 2>/dev/null || true
import json, socket, sys
s = socket.socket(); s.settimeout(2); s.connect(("127.0.0.1", int(sys.argv[1])))
f = s.makefile("rw")
f.write(json.dumps({"op": "hello", "protocol": 1, "joints": 15}) + "\n"); f.flush(); f.readline()
f.write('{"op":"read"}\n'); f.flush()
r = json.loads(f.readline())
print("%.3f" % r.get("trunk_z", -1.0))
PYEOF
)"
        case "$read_z" in
            0.1[0-9]|0.1[0-9][0-9]|0.2*) stood=yes; break ;;
        esac
        i=$((i + 1))
        sleep 0.2
    done
    if [ "$stood" = yes ]; then
        say "standing (trunk $read_z m)"
    else
        say "warning: it did not stand up (trunk ${read_z:-?} m, standing is about 0.12) — see $STATE/body.log"
        grep -q "behind real time" "$STATE/body.log" 2>/dev/null &&
            say "the simulator is behind real time; the policy cannot balance at the wrong speed"
    fi

    say "up ($WIRE). try: cargo run -p agentd -- --socket $SOCK observe"
}

down() {
    for name in robotd body mediad fidelity tofd; do
        if [ -f "$STATE/$name.pid" ]; then
            pid="$(cat "$STATE/$name.pid")"
            # The pidfile is a claim, not a fact: after a crash on a busy machine it can name a
            # process that has nothing to do with us.
            if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
                cmd="$(ps -o command= -p "$pid" 2>/dev/null || true)"
                case "$cmd" in
                    *robotd*|*body_server*|*mediad*|*fidelity*|*tofd*)
                        kill "$pid" 2>/dev/null || true
                        # The MuJoCo body does not always take a SIGTERM while it is inside a
                        # physics step, and a leftover body holds port 7801 — which makes the next
                        # `up` look like it failed to start rather than that this one failed to stop.
                        i=0
                        while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 20 ]; do
                            i=$((i + 1))
                            sleep 0.1
                        done
                        kill -9 "$pid" 2>/dev/null || true
                        ;;
                esac
            fi
            rm -f "$STATE/$name.pid"
        fi
    done
    # A pidfile only knows about the last `up`. A body left over from an older run keeps 7801 and
    # makes the next `up` look like it failed to start rather than failed to stop, so sweep for the
    # processes themselves. Each pattern carries the port or the path that makes it ours.
    for pattern in "microduck_sim.body_server --port $PORT" "robotd --sim 127.0.0.1:$PORT" \
                   "$DAEMONS/target/debug/mediad" "sim/fidelity.py" \
                   "$DAEMONS/target/debug/tofd --sim 127.0.0.1:$PORT"; do
        pkill -f "$pattern" 2>/dev/null || true
    done
    # `mediad` makes its own socket next to these; a stack that is down leaves all four gone.
    rm -f "$ROBOTD_SOCK" "$FIDELITY" "$TOFD_SOCK" "$STATE/media.sock"
}

case "$CMD" in
    get)
        # One value, for another script that needs the same answer this shell just resolved.
        case "${1:-}" in
            mode) echo "$WIRE" ;;
            scene) echo "$CFG_SCENE" ;;
            state) echo "$STATE" ;;
            walk) echo "${CFG_WALK:-$POLICIES/current/velstand.onnx}" ;;
            ports.body) echo "$PORT" ;;
            ports.frame) echo "$FRAME_PORT" ;;
            ports.view) echo "$VIEW_PORT" ;;
            ports.media) echo "$MEDIA_PORT" ;;
            *) die "no setting '${1:-}' — config prints them all" ;;
        esac
        ;;
    config)
        printf 'file     %s\n' "$CONFIG"
        printf 'repo     %s\n' "$CHECKOUT"
        printf 'rl       %s\n' "$RL"
        printf 'daemons  %s\n' "$DAEMONS"
        printf 'scenes   %s\n' "$SCENES"
        printf 'state    %s\n' "$STATE"
        printf 'python   %s\n' "$PY"
        printf 'mode     %s\n' "$WIRE"
        printf 'scene    %s\n' "$CFG_SCENE"
        printf 'walk     %s\n' "${CFG_WALK:-the official velstand}"
        printf 'view     %s\n' "$CFG_VIEW"
        printf 'camera   %s\n' "$CFG_CAMERA"
        printf 'media    %s\n' "$CFG_MEDIA"
        printf 'ports    body %s · frame %s · view %s · media %s\n' \
            "$PORT" "$FRAME_PORT" "$VIEW_PORT" "$MEDIA_PORT"
        printf 'fidelity latency %s ms · scale %s\n' "$CFG_LATENCY_MS" "$CFG_SCALE"
        printf 'robot    policy %s · audio %s · media %s/%s\n' \
            "$CFG_POLICY_ENABLED" "$CFG_AUDIO_DEVICE" "$CFG_MEDIA_QUALITY" "$CFG_MEDIA_SOURCE"
        ;;
    setup) setup ;;
    up) up ;;
    down) down ;;
    env) echo "SOCK=$SOCK"
         echo "TOF=$TOFD_SOCK" ;;
    status)
        printf 'mode     '; echo "$WIRE"
        printf 'socket   '; [ -S "$SOCK" ] && echo "$SOCK" || echo absent
        printf 'wire     '; [ -S "$FIDELITY" ] && echo "$FIDELITY" || echo absent
        printf 'tof      '; [ -S "$TOFD_SOCK" ] && echo "$TOFD_SOCK" || echo absent
        printf 'body     '; listening "$PORT" && echo "listening on $PORT" || echo silent
        printf 'camera   '; listening "$FRAME_PORT" && echo "frames on $FRAME_PORT" || echo off
        printf 'view     '; listening "$VIEW_PORT" && echo "frames on $VIEW_PORT" || echo off
        printf 'mediad   '; listening "$MEDIA_PORT" && echo "http on $MEDIA_PORT" || echo off
        [ -S "$SOCK" ] && rpc "$SOCK" robot.health 2>&1 | head -c 400 && echo
        ;;
    log) tail -n 40 "$STATE/${2:-robotd}.log" ;;
    *) die "usage: sim.sh config|setup|up|down|status|env|log [robotd|body|mediad|fidelity|tofd]" ;;
esac
