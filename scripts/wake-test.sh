#!/bin/sh
# Does the wake word hear the wake word — and nothing else?
#
# The hard part of a keyword spotter is not the true positives, it is the false ones: a word
# that fires on "往前走吧" is a word that turns a conversation into a robot. So this makes a
# batch of sentences with the speech server that already runs here, resamples them the way a
# microphone would deliver them, and asks `agentd wake` about each one.
#
#   scripts/wake-test.sh --model ~/agentd/models/kws --keywords ~/agentd/models/kws/keywords.txt
#
# Options:
#   -m, --model DIR      the spotter's four files (default: the [wake] section of the settings)
#   -k, --keywords FILE  one `x iǎo y ā @小鸭` per line
#   -b, --base URL       speech server (default: the [tts] section of the settings)
#   -o, --out DIR        where the recordings are kept (default: a temporary directory)
#   -v, --vad FILE       the voice activity model for that turn (default: [vad] model)
#   -s, --socket PATH    also run one whole turn against this duck's socket (see docs/wake.md)
#   -t, --tof PATH       the depth socket for that turn
#   -h, --help
#
# Exit: 0 when every sentence was judged right, 1 when one was not, 2 on a usage error.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
cd "$here/.."

model=""
keywords=""
base=""
out="${TMPDIR:-/tmp}/agentd-wake-test"
socket=""
tof=""
vad=""

usage() {
    sed -n '3,19p' "$0" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
    case "$1" in
        -m | --model) [ $# -ge 2 ] || { echo "wake-test: $1 needs a directory" >&2; exit 2; }
            model="$2"; shift 2 ;;
        -k | --keywords) [ $# -ge 2 ] || { echo "wake-test: $1 needs a file" >&2; exit 2; }
            keywords="$2"; shift 2 ;;
        -b | --base) [ $# -ge 2 ] || { echo "wake-test: $1 needs a URL" >&2; exit 2; }
            base="$2"; shift 2 ;;
        -o | --out) [ $# -ge 2 ] || { echo "wake-test: $1 needs a directory" >&2; exit 2; }
            out="$2"; shift 2 ;;
        -s | --socket) [ $# -ge 2 ] || { echo "wake-test: $1 needs a path" >&2; exit 2; }
            socket="$2"; shift 2 ;;
        -t | --tof) [ $# -ge 2 ] || { echo "wake-test: $1 needs a path" >&2; exit 2; }
            tof="$2"; shift 2 ;;
        -v | --vad) [ $# -ge 2 ] || { echo "wake-test: $1 needs a file" >&2; exit 2; }
            vad="$2"; shift 2 ;;
        -h | --help) usage; exit 0 ;;
        *) echo "wake-test: don't know $1 (try --help)" >&2; exit 2 ;;
    esac
done

# The settings are the source of truth for the model, the words and the server: a test that
# passes with paths nobody runs is a test of nothing.
settings="${XDG_CONFIG_HOME:-$HOME/.config}/agentd/agentd.toml"
setting() {
    # `section.key` from the TOML, or nothing. Same subset `cargo xtask sim` reads, for the same reason:
    # this has to run before anything that could parse TOML properly is installed.
    [ -f "$settings" ] || return 0
    awk -v want="$1" '
        /^[[:space:]]*\[/ { section = $0; gsub(/[][[:space:]]/, "", section); next }
        /=/ {
            key = $0; sub(/=.*/, "", key); gsub(/[[:space:]]/, "", key)
            if (section "." key != want) next
            value = $0; sub(/^[^=]*=[[:space:]]*/, "", value)
            sub(/[[:space:]]+#.*$/, "", value); gsub(/^"|"$/, "", value)
            print value
        }
    ' "$settings"
}

[ -n "$model" ] || model=$(setting "wake.model")
[ -n "$vad" ] || vad=$(setting "vad.model")
[ -n "$keywords" ] || keywords=$(setting "wake.keywords")
[ -n "$base" ] || base=$(setting "tts.base")
voice=$(setting "tts.voice")
[ -n "$voice" ] || voice="vivian"

if [ -z "$model" ] || [ -z "$keywords" ]; then
    echo "wake-test: no model or keywords; pass --model and --keywords" >&2
    exit 2
fi
# A keywords path written relative to the repository root is accepted too: the script has
# already cd'd there, so the only work is not to look for it twice.
if [ ! -f "$keywords" ] && [ -f "../$keywords" ]; then
    keywords="../$keywords"
fi
for binary in "$here/../target/debug/agentd" "$here/../target/release/agentd"; do
    [ -x "$binary" ] && agentd="$binary" && break
done
if [ -z "${agentd:-}" ]; then
    echo "wake-test: no agentd; cargo build -p agentd --features wake" >&2
    exit 2
fi
# sherpa-onnx is a C library and `agentd` links it: on the duck it sits in `~/agentd/lib`, on a
# laptop wherever it was unpacked. Neither `dyld` nor `ld.so` guesses, and macOS strips DYLD_*
# from anything started through /bin/sh, so it is set here rather than by the caller.
if [ -z "${SHERPA_ONNX_LIB_DIR:-}" ]; then
    for guess in "$(dirname "$agentd")/../lib" "$(dirname "$agentd")"; do
        if [ -f "$guess/libsherpa-onnx-c-api.dylib" ] || [ -f "$guess/libsherpa-onnx-c-api.so" ]; then
            SHERPA_ONNX_LIB_DIR="$guess"
            break
        fi
    done
fi
if [ -z "${SHERPA_ONNX_LIB_DIR:-}" ] || [ ! -d "$SHERPA_ONNX_LIB_DIR" ]; then
    echo "wake-test: cannot find sherpa-onnx's shared libraries; pass SHERPA_ONNX_LIB_DIR=DIR" >&2
    exit 2
fi
export SHERPA_ONNX_LIB_DIR
export DYLD_LIBRARY_PATH="$SHERPA_ONNX_LIB_DIR${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
export LD_LIBRARY_PATH="$SHERPA_ONNX_LIB_DIR${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

if ! command -v ffmpeg > /dev/null 2>&1; then
    echo "wake-test: ffmpeg is how a 24 kHz wav becomes a 16 kHz one" >&2
    exit 2
fi

mkdir -p "$out"

# What a duck hears in a kitchen: the word alone, the word inside a sentence, and four things
# that are not the word but start with the same syllables or the same rhythm.
say() {
    label="$1"; text="$2"; want="$3"
    wav="$out/$label.wav"
    if [ ! -s "$wav" ]; then
        curl -fsS -X POST "$base/audio/speech" \
            -H 'content-type: application/json' \
            -d "{\"model\":\"$(setting tts.model)\",\"voice\":\"$voice\",\"input\":\"$text\",\"response_format\":\"wav\"}" \
            -o "$wav.24" || { echo "wake-test: $label: the speech server refused" >&2; return 1; }
        ffmpeg -loglevel error -y -i "$wav.24" -ar 16000 -ac 1 -c:a pcm_s16le "$wav"
        rm -f "$wav.24"
    fi

    if ! said=$("$agentd" wake "$wav" --model "$model" --keywords "$keywords" 2>&1); then
        printf '  ERROR %-10s “%s” → %s\n' "$label" "$text" "$said"
        return 1
    fi
    got=$(printf '%s' "$said" | sed -n 's/.*"heard": *\([^,}]*\).*/\1/p')
    [ "$got" = "null" ] && got=""
    if [ "$want" = "yes" ] && [ -n "$got" ]; then
        printf '  ok    %-10s “%s” → %s\n' "$label" "$text" "$got"
        return 0
    fi
    if [ "$want" = "no" ] && [ -z "$got" ]; then
        printf '  ok    %-10s “%s” → nothing\n' "$label" "$text"
        return 0
    fi
    printf '  WRONG %-10s “%s” → %s (wanted %s)\n' "$label" "$text" "${got:-nothing}" \
        "$([ "$want" = "yes" ] && echo the word || echo nothing)"
    return 1
}

echo "wake-test: $model"
echo "  words: $(grep -v '^#' "$keywords" | tr '\n' ' ')"
echo "  voice: $voice, recordings in $out"

bad=0
say alone "小鸭。" yes || bad=$((bad + 1))
say sentence "小鸭，往前走两步。" yes || bad=$((bad + 1))
say greeting "你好小鸭。" yes || bad=$((bad + 1))
say twice "小鸭小鸭。" yes || bad=$((bad + 1))
say other "你好，小青蛙。" no || bad=$((bad + 1))
say weather "今天天气不错。" no || bad=$((bad + 1))
say forward "往前走吧。" no || bad=$((bad + 1))
say name "小丫，你来一下。" yes || bad=$((bad + 1))

if [ "$bad" -gt 0 ]; then
    echo "wake-test: $bad of 8 wrong"
    exit 1
fi
echo "wake-test: 8 of 8 right"

# The word by itself is half the question. The other half is what happens next: a sentence
# through the microphone, into the transcriber, into the model, out through the tools. That is
# one `listen` turn replayed from the recording — the simulator is what makes it safe, because
# "往前走两步" really does walk.
if [ -n "$socket" ]; then
    echo
    echo "wake-test: one turn against $socket"
    ffmpeg -loglevel error -y -i "$out/sentence.wav" -af "apad=pad_dur=1.0" "$out/sentence-long.wav"
    turn=$("$agentd" --socket "$socket" ${tof:+--tof "$tof"} listen \
        --model "$model" --keywords "$keywords" ${vad:+--vad "$vad"} \
        --recording "$out/sentence-long.wav" 2>&1)
    printf '%s\n' "$turn" | sed 's/^/  | /'
    if printf '%s' "$turn" | grep -q '→ '; then
        echo "wake-test: the turn used a tool"
    else
        echo "wake-test: the turn heard the word and replied, but touched nothing" >&2
        exit 1
    fi

    # The other half of the word by itself: it is a call, so it is answered — and the answer
    # is not a transcription of the name's own tail.
    echo
    echo "wake-test: the word on its own"
    ffmpeg -loglevel error -y -i "$out/alone.wav" -af "apad=pad_dur=1.0" "$out/alone-long.wav"
    call=$("$agentd" --socket "$socket" ${tof:+--tof "$tof"} listen \
        --model "$model" --keywords "$keywords" ${vad:+--vad "$vad"} \
        --recording "$out/alone-long.wav" 2>&1)
    printf '%s\n' "$call" | sed 's/^/  | /'
    if printf '%s' "$call" | grep -q 'no question in what was heard'; then
        echo "wake-test: the word alone was not treated as a call" >&2
        exit 1
    fi
    echo "wake-test: the word alone was a call"
fi
