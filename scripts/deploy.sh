#!/bin/sh
# Install agentd on the duck.
#
# It writes exactly two things:
#   ~/agentd/bin/agentd                  the binary
#   ~/.config/agentd/agentd.toml          the settings, mode 0600
#
# and with `wake` in the features also `~/agentd/lib/*.so`, `~/agentd/models/kws/` and
# `~/agentd/models/vad/`.
#
# Steps: build aarch64 → read the duck's state → test the endpoints from the duck → copy the
# binary, the settings and (with `wake`) the libraries and models → `--version` → `observe`.
#
# Usage:
#   ./scripts/deploy.sh                  # web,think,mcp
#   ./scripts/deploy.sh --features web,think,mcp,wake
#   ./scripts/deploy.sh --features web
#   ./scripts/deploy.sh --dry-run        # print the steps, change nothing
#   ./scripts/deploy.sh --check-only     # test the endpoints from the duck, nothing else
#   DUCK=other-host ./scripts/deploy.sh
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(dirname "$here")

# A login shell on this machine puts Homebrew's `cargo` ahead of rustup's, and Homebrew's has no
# rlib for the musl target — the build then fails with "can't find crate for `core`" and a note
# about `rustup target add`, which is already true of the rustup toolchain. Put the shim first.
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
export PATH

duck=${DUCK:-duck}
dry_run=no
check_only=no
# What goes on the duck: the panel, the voice, the loop, the MCP server — everything, minus TLS,
# because every endpoint it talks to is plain http and `rustls` would put C in the build. Add
# `https` here if one of your endpoints is https, and have a C cross-compiler ready.
features=web,think,mcp
while [ $# -gt 0 ]; do
    case $1 in
        --features) [ $# -ge 2 ] || { echo "--features needs a list" >&2; exit 2; }
                    features=$2; shift 2 ;;
        --dry-run) dry_run=yes; shift ;;
        --check-only) check_only=yes; shift ;;
        -h|--help) awk 'NR>1 && /^#/ {sub(/^# ?/, ""); print; next} NR>1 {exit}' "$0"; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

say() { printf '== %s\n' "$*"; }
run() {
    if [ "$dry_run" = yes ]; then printf '   would: %s\n' "$*"; else "$@"; fi
}
remote() { ssh -o ConnectTimeout=8 "$duck" "$@"; }

# --- 1. the binary -------------------------------------------------------------------------
# musl by default: one file, no runtime at all. `wake` needs the two sherpa-onnx .so files, which
# are glibc's and cannot be linked into a static binary, so that feature changes the target and
# brings the libraries along.
case ",$features," in
    *,wake,*) target=aarch64-unknown-linux-gnu ;;
    *) target=aarch64-unknown-linux-musl ;;
esac
binary="$root/target/$target/release/agentd"
sherpa="$root/.cache/sherpa"
kws="$root/.cache/kws"
vad="$root/.cache/vad"

if [ "$check_only" = no ]; then
    say "building $target"
    if [ "$dry_run" = yes ]; then
        printf '   would: cargo build --release --target %s -p agentd --no-default-features --features %s\n' "$target" "$features"
    else
        case $target in
            *musl*)
                ( cd "$root" && RUSTFLAGS="-C linker=rust-lld" \
                    cargo build --release --target "$target" -p agentd --no-default-features --features $features ) ;;
            *)
                # The glibc cross compiler comes from `messense/macos-cross-toolchains`; rustup only
                # brings the std for this target.
                rustup target add "$target" >/dev/null 2>&1 || true
                command -v aarch64-linux-gnu-gcc >/dev/null 2>&1 || {
                    echo "   need aarch64-linux-gnu-gcc: brew install messense/macos-cross-toolchains/aarch64-unknown-linux-gnu" >&2
                    exit 1
                }
                ( cd "$root" && CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
                    SHERPA_ONNX_ARCHIVE_DIR="$sherpa" \
                    cargo build --release --target "$target" -p agentd --no-default-features --features $features ) ;;
        esac
        ls -l "$binary" | awk '{printf "== %s bytes\n", $5}'
        file "$binary" | sed 's/^/== /'
    fi
fi

# The libraries and the spotter are downloads, not sources: fetch them once, keep them under
# .cache/ (which is in .gitignore), and hand the paths to the copy step below.
if [ "$target" != aarch64-unknown-linux-musl ] && [ "$dry_run" = no ]; then
    libs="$sherpa/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib/lib"
    if [ ! -f "$libs/libsherpa-onnx-c-api.so" ]; then
        say "fetching the sherpa-onnx libraries (13.6 MB)"
        mkdir -p "$sherpa"
        tarball="$sherpa/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib.tar.bz2"
        [ -f "$tarball" ] || curl -fsSL -o "$tarball" \
            https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu-lib.tar.bz2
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
        stem="$unpack/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01"
        # The release ships two epochs and two precisions; int8 + epoch-12 is the pair that fits
        # in 5 MB and still hears the word on this CPU.
        cp "$stem/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/encoder.onnx"
        cp "$stem/decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/decoder.onnx"
        cp "$stem/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx" "$kws/joiner.onnx"
        cp "$stem/tokens.txt" "$kws/"
        rm -rf "$unpack"
    fi
    # 629 kB: the sentence ender, without which `listen` refuses to guess what a question is.
    if [ ! -f "$vad/silero_vad.onnx" ]; then
        say "fetching the voice activity model (0.6 MB)"
        mkdir -p "$vad"
        curl -fsSL -o "$vad/silero_vad.onnx" \
            https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx
    fi
fi

# --- 2. is the duck there, and is agentd already running ------------------------------------
say "checking $duck"
if ! remote true >/dev/null 2>&1; then
    echo "   cannot reach $duck. Is the duck on, and is the VPN up?" >&2
    exit 1
fi
remote 'printf "   host %s  %s  %s\n" "$(hostname)" "$(uname -m)" "$(cat /etc/os-release | grep -oP "(?<=^VERSION_CODENAME=).*")"
printf "   uptime %s\n" "$(uptime | sed "s/.*up //;s/,.*//")"
printf "   free   %s\n" "$(free -m | awk "/^Mem:/{printf \"%s MiB available\", \$7}")"
printf "   robotd socket: %s\n" "$(test -S /run/robotd.sock && echo present || echo MISSING)"
printf "   disk at \$HOME: %s free\n" "$(df -h "$HOME" | awk "NR==2{print \$4}")"
# `bin/agentd` and not `agentd`: this very command line contains the word, and a check that
# reports the ssh call itself as a running daemon is a check nobody reads twice.
if pgrep -f "bin/agentd" >/dev/null; then echo "   WARNING: agentd is already running here"; else echo "   no agentd running"; fi'

# --- 5. can the duck reach the model endpoints? --------------------------------------------
# These are the duck's own IPs, not ours: the duck sits on 192.0.2.x and the models on 192.0.2.x,
# which is exactly the pair that may or may not route to each other.
say "asking the duck to reach the model endpoints"
config=$HOME/.config/agentd/agentd.toml
endpoints=$(sed -En 's/^[[:space:]]*(base|url)[[:space:]]*=[[:space:]]*"(http[^"]*)".*/\2/p' "$config" 2>/dev/null | sort -u)
if [ -z "$endpoints" ]; then
    echo "   no endpoints in $config" >&2
else
    for url in $endpoints; do
        case $url in
            *127.0.0.1*|*localhost*) printf '   %-45s (the duck'"'"'s own loopback, not tested from here)\n' "$url" ;;
            *)
                remote "printf '   %-45s ' '$url'
                    curl -s -o /dev/null -m 8 -w 'http %{http_code} in %{time_total}s\n' '$url/models' \
                        || echo 'unreachable'" ;;
        esac
    done
fi

if [ "$check_only" = yes ]; then
    exit 0
fi

# --- 3. copy ------------------------------------------------------------------------------
# Inside $HOME on purpose: no sudo, no /opt, nothing that a package manager or the OS update
# owns, and a single directory to delete if this was a mistake.
say "copying to $duck:~/agentd"
run remote 'mkdir -p ~/agentd/bin ~/.config/agentd'
if [ "$dry_run" = no ]; then
    scp -q -o ConnectTimeout=8 "$binary" "$duck:~/agentd/bin/agentd.tmp"
    remote 'mv ~/agentd/bin/agentd.tmp ~/agentd/bin/agentd && chmod 755 ~/agentd/bin/agentd'
    if [ "$target" != aarch64-unknown-linux-musl ]; then
        say "copying the ears: three libraries, four spotter files, one vad model"
        remote 'mkdir -p ~/agentd/lib ~/agentd/models/kws ~/agentd/models/vad'
        scp -q -o ConnectTimeout=8 "$libs/libonnxruntime.so" "$libs/libsherpa-onnx-c-api.so" \
            "$libs/libsherpa-onnx-cxx-api.so" "$duck:~/agentd/lib/"
        scp -q -o ConnectTimeout=8 "$kws/encoder.onnx" "$kws/decoder.onnx" "$kws/joiner.onnx" \
            "$kws/tokens.txt" "$duck:~/agentd/models/kws/"
        scp -q -o ConnectTimeout=8 "$root/deploy/wake-keywords.txt" \
            "$duck:~/agentd/models/kws/keywords.txt"
        scp -q -o ConnectTimeout=8 "$vad/silero_vad.onnx" "$duck:~/agentd/models/vad/"
    fi
    # The config carries an API key, so it is 0600 and never world-readable.
    scp -q -o ConnectTimeout=8 "$config" "$duck:~/.config/agentd/agentd.toml"
    remote 'chmod 600 ~/.config/agentd/agentd.toml'
    local_sha=$(shasum -a 256 "$binary" | cut -c1-16)
    remote_sha=$(remote 'sha256sum ~/agentd/bin/agentd' | cut -c1-16)
    say "sha256 $remote_sha (local $local_sha)"
    [ "$local_sha" = "$remote_sha" ] || { echo "   the copy does not match; not running it" >&2; exit 1; }
fi

# --- 4. read-only self-test ---------------------------------------------------------------
say "running it there (read-only: --version and observe, no motion)"
if [ "$dry_run" = no ]; then
    remote '~/agentd/bin/agentd --version'
    remote '~/agentd/bin/agentd --log warn observe 2>&1 | head -20' || \
        echo "   observe failed; that is expected if robotd is asleep or the socket moved"
fi

cat <<DONE

== done. Nothing was enabled, nothing was replaced.
   The settings this script wrote are at ~/.config/agentd/agentd.toml; pass
   `--config` to point a process somewhere else.
   To start the panel on the duck (every interface, so open the duck's own address):
       ssh $duck '\
           setsid -f ~/agentd/bin/agentd serve --web >> ~/agentd/panel.log 2>&1'
       # http://<the duck's address>:8770
   To keep it to the duck itself, add --addr 127.0.0.1:8770 and forward the port:
       ssh -L 8770:127.0.0.1:8770 $duck'
   to undo everything:
       ssh $duck 'rm -rf ~/agentd ~/.config/agentd'
DONE
