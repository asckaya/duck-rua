#!/bin/sh
# One command to a duck you can talk to, with no hardware and no API key.
#
#   ./scripts/try.sh               start everything, open the URL it prints
#   ./scripts/try.sh --ears        also run `listen`: say the wake word (docs/wake.md) and it answers
#   ./scripts/try.sh --addr 0.0.0.0:8770
#   ./scripts/try.sh down          stop everything this script started
#
# The duck's own parameters come from `sim/config.toml`; this script only overrides the two pictures
# it needs. `./scripts/try.sh up` after a `--set` in the file is the same stack, so the sockets and
# ports it reads below come from `cargo xtask sim env`, never from a guess.
#
# It runs three things that are normally separate:
#
#   MuJoCo body  +  robotd --sim    the duck, simulated at 50 Hz
#   mediad                          two pictures: the head camera and the outside view
#   agentd serve --web              the panel, the 19 tools, the model loop
#
# Without a model configured it starts `fake-llm.py` and `fake-speech.py`, which answer with
# keyword rules and a beep instead of a language model and a voice. That is deliberate: the
# point of this script is to show the *chain* working, and a script that refuses to start
# without an API key is a script nobody runs.
#
# Everything it starts is listed in `$STATE/try.pids`; `down` reads that list.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
cd "$root"
state="${TMPDIR:-/tmp}/agentd-try"
addr=127.0.0.1:8770
ears=no
pids="$state/try.pids"
mkdir -p "$state"

while [ $# -gt 0 ]; do
    case $1 in
        --addr) [ $# -ge 2 ] || { echo "--addr needs host:port" >&2; exit 2; }
                addr=$2; shift 2 ;;
        --ears) ears=yes; shift ;;
        up|down) command=$1; shift ;;
        -h|--help) awk 'NR>1 && /^#/ {sub(/^# ?/, ""); print; next} NR>1 {exit}' "$0"; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

say() { printf '== %s\n' "$*"; }

stop_all() {
    [ -f "$pids" ] || { say "nothing was running"; return 0; }
    # shellcheck disable=SC2046
    kill $(cat "$pids") 2>/dev/null || true
    rm -f "$pids"
    cargo xtask sim down >/dev/null 2>&1 || true
    say "stopped"
}

[ "${command:-up}" = "down" ] && { stop_all; exit 0; }
[ "${command:-up}" = "up" ] || { echo "usage: $0 [--addr host:port] [up|down]" >&2; exit 2; }

# Running twice is the normal case (a changed binary, a crashed body), so refuse to guess
# and ask for an explicit down instead of leaving two bodies fighting for port 7801.
if [ -f "$pids" ] && kill -0 "$(head -n1 "$pids")" 2>/dev/null; then
    say "already running; ./scripts/try.sh down first"
    exit 1
fi

for binary in "$root/target/debug/agentd" "$root/target/debug/fake-robotd"; do
    [ -x "$binary" ] || {
        say "missing $binary — build it with: cargo build --features web,fake"
        exit 1
    }
done

# --- the duck ------------------------------------------------------------------------------
# `camera=true` renders the head camera, `media=true` adds a third-person view and starts mediad.
say "starting the simulator (this takes ~20 s: MuJoCo, then robotd, then it stands up)"
cargo xtask sim --set camera=true --set media=true up || {
    say "the simulator did not come up; cargo xtask sim status for the reason"
    exit 1
}

# --- a model, if nobody configured one ------------------------------------------------------
# Settings come from a file, never from the environment: one file, one truth, and a temporary one
# here so trying this never overwrites a key somebody saved.
config="${XDG_CONFIG_HOME:-$HOME/.config}/agentd/agentd.toml"
if grep -qs '^\[llm\]' "$config"; then
    cp "$config" "$state/agentd.toml"
    config="$state/agentd.toml"
else
    say "no model configured: using the keyword fake so the chain is still visible"
    nohup python3 "$here/fake-llm.py" --port 8899 >"$state/fake-llm.log" 2>&1 &
    echo $! >>"$pids"
    nohup python3 "$here/fake-speech.py" --port 8898 >"$state/fake-speech.log" 2>&1 &
    echo $! >>"$pids"
    config="$state/agentd.toml"
    cat >"$config" <<'EOF'
[llm]
base = "http://127.0.0.1:8899/v1"
model = "fake"

[asr]
base = "http://127.0.0.1:8898/v1"
model = "fake"

[tts]
base = "http://127.0.0.1:8898/v1"
model = "fake"
EOF
fi

# The duck's mouth and the ears' address belong to this run, not to whichever file was on disk: the
# mouth is the page's speaker, and `listen` reaches the microphone through the panel's socket.
add_setting() {   # file section key value
    awk -v section="[$2]" -v key="$3" -v value="$4" '
        function flush() {
            if (!holding) return
            for (i = 1; i <= n; i++) print buf[i]
            if (!has) print key " = " value
            n = 0; has = 0; holding = 0
        }
        BEGIN { holding = 0; has = 0; n = 0; found = 0 }
        /^\[/ {
            flush()
            if ($0 == section) { holding = 1; found = 1 }
            print; next
        }
        {
            if (holding) { buf[++n] = $0; if ($0 ~ "^" key "[ \t]*=") has = 1 }
            else print
        }
        END {
            flush()
            if (!found) { print ""; print section; print key " = " value }
        }' "$1" >"$1.tmp" && mv "$1.tmp" "$1"
}

add_setting "$config" tts play "\"curl -sS --data-binary @- http://$addr/api/play?rate={rate}&channels={channels}\""
add_setting "$config" wake panel "\"http://$addr\""

# --- the panel -----------------------------------------------------------------------------
# The socket, the depth socket and the wire are whatever `cargo xtask sim` just resolved — ask it instead of
# guessing, or a `--set` in the file and a hardcoded default here drift apart silently.
wire_env="$(cargo xtask sim env)"
sim_socket="$(echo "$wire_env" | sed -n 's/^SOCK=//p')"
tof_socket="$(echo "$wire_env" | sed -n 's/^TOF=//p')"
sim_mode="$(cargo xtask sim get mode)"
view="$(cargo xtask sim get ports.view)"
say "wire: $sim_mode · socket: $sim_socket"
say "starting the panel on http://$addr"
# No `export`, no `env`: the panel is told which file to read and which sockets to open.
nohup "$root/target/debug/agentd" --config "$config" --socket "$sim_socket" \
    --tof "$tof_socket" serve --web --addr "$addr" ${view:+--view "127.0.0.1:$view"} \
    >"$state/panel.log" 2>&1 &
echo $! >>"$pids"

# Wait for the port rather than sleeping a guessed number of seconds.
i=0
while [ "$i" -lt 100 ]; do
    if curl -fsS "http://$addr/api/status" >/dev/null 2>&1; then
        break
    fi
    i=$((i + 1))
    sleep 0.2
done

if ! curl -fsS "http://$addr/api/status" >/dev/null 2>&1; then
    say "the panel did not answer; see $state/panel.log"
    exit 1
fi

# A duck that is still standing up answers every command with `not_homed`, so the panel being up
# is not the same thing as the duck being ready. Wait for the state the tools actually gate on.
i=0
while [ "$i" -lt 150 ]; do
    if curl -fsS "http://$addr/api/state" 2>/dev/null | grep -q 'homed=yes'; then
        break
    fi
    i=$((i + 1))
    sleep 0.2
done
if ! curl -fsS "http://$addr/api/state" 2>/dev/null | grep -q 'homed=yes'; then
    say "warning: the duck is not homed yet (it may still be standing up); commands will wait"
fi

say "ready: http://$addr"

# --- the ears, when asked for ----------------------------------------------------------------
# Three downloads once, into .cache/ like `deploy.sh` does: the spotter (33 MB), the sentence ender
# (0.6 MB) and the sherpa-onnx shared library for this machine (14 MB). `listen` then reads the
# page's microphone through `/api/mic.ws` and answers out loud through `[tts] play`.
if [ "$ears" = yes ]; then
    "$root/target/debug/agentd" listen --help >/dev/null 2>&1 || {
        say "this binary was built without `wake`: cargo build -p agentd --features web,think,mcp,wake"
        exit 1
    }
    kws="$root/.cache/kws"
    vad="$root/.cache/vad"
    sherpa="$root/.cache/sherpa"
    case "$(uname -s):$(uname -m)" in
        Darwin:arm64)  stem=sherpa-onnx-v2.0.4-onnxruntime-1.17.1-osx-arm64-shared
                       library=DYLD_LIBRARY_PATH ;;
        Linux:aarch64) stem=sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib
                       library=LD_LIBRARY_PATH ;;
        *) say "--ears has no sherpa-onnx build for $(uname -s) $(uname -m)"; exit 1 ;;
    esac
    libdir="$sherpa/$stem/lib"
    if [ ! -d "$libdir" ]; then
        say "fetching the sherpa-onnx libraries (14 MB)"
        mkdir -p "$sherpa"
        tarball="$sherpa/$stem.tar.bz2"
        [ -f "$tarball" ] || curl -fsSL -o "$tarball" \
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/$stem.tar.bz2"
        tar -xjf "$tarball" -C "$sherpa"
    fi
    if [ ! -f "$kws/encoder.onnx" ]; then
        say "fetching the spotter (32.7 MB)"
        mkdir -p "$kws"
        tarball="$root/.cache/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2"
        [ -f "$tarball" ] || curl -fsSL -o "$tarball" \
            https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2
        unpack=$(mktemp -d)
        tar -xjf "$tarball" -C "$unpack"
        from="$unpack/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01"
        cp "$from/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/encoder.onnx"
        cp "$from/decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/decoder.onnx"
        cp "$from/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/joiner.onnx"
        cp "$from/tokens.txt" "$kws/"
        rm -rf "$unpack"
    fi
    if [ ! -f "$vad/silero_vad.onnx" ]; then
        say "fetching the voice activity model (0.6 MB)"
        mkdir -p "$vad"
        curl -fsSL -o "$vad/silero_vad.onnx" \
            https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx
    fi
    say "starting the ears: say the wake word"
    nohup env "$library=$libdir" "$root/target/debug/agentd" --config "$config" \
        --socket "$sim_socket" --tof "$tof_socket" listen \
        --model "$kws" --keywords "$root/deploy/wake-keywords.txt" \
        --vad "$vad/silero_vad.onnx" --panel "http://$addr" \
        >"$state/listen.log" 2>&1 &
    echo $! >>"$pids"
fi

say "say 往前走半米 / 停 / 站起来 — or drag the model settings open and use a real one"
say "logs: $state/panel.log  $HOME/.cache/agentd-sim/"
say "stop: ./scripts/try.sh down"
