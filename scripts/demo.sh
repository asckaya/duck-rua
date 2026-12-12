#!/bin/sh
# A tour of the agent layer with no duck and no simulator.
#
# What this exercises: the real IPC client, the real guard chain, the real 20 Hz skill loop, and
# the real answers a model would get. What it cannot exercise: walking. The daemon underneath is
# a unicycle, so "reached" here proves the plumbing and nothing about physics. That claim needs
# `cargo xtask sim` (MuJoCo) or the duck.
#
#   scripts/demo.sh          # run the tour and exit
#   scripts/demo.sh --keep   # leave the fake daemon up, print the two commands to poke it
set -eu

cd "$(dirname "$0")/.."
SOCK="${TMPDIR:-/tmp}/agentd-demo-$$.sock"
KEEP=no
[ "${1:-}" = "--keep" ] && KEEP=yes

echo "== building"
cargo build -q -p agentd --features fake
cargo run -q -p agentd-test-support --example fake_duck -- "$SOCK" >/dev/null 2>&1 &
FAKE=$!
trap 'kill $FAKE 2>/dev/null || true; rm -f "$SOCK"' EXIT INT TERM

# The fake writes its socket when it is ready, not when it is spawned.
i=0
while [ ! -S "$SOCK" ]; do
    i=$((i + 1))
    [ "$i" -gt 100 ] && { echo "the fake daemon never came up" >&2; exit 1; }
    sleep 0.1
done

AGENTD="./target/debug/agentd --socket $SOCK"

if [ "$KEEP" = yes ]; then
    echo
    echo "the fake daemon is up on $SOCK; in another shell:"
    echo "  $AGENTD observe"
    echo "  $AGENTD goto 0.3 0.2"
    echo "  $AGENTD act standup"
    echo "  $AGENTD walk --vx 0.1 --seconds 1"
    echo
    echo "ctrl-c here to stop the daemon."
    wait $FAKE
    exit 0
fi

echo
echo "== observe: what the robot is, in one read (it never moves anything)"
$AGENTD observe

echo
echo "== where: the pose, and which frame it is in"
$AGENTD where

echo
echo "== act: a skill the daemon publishes"
$AGENTD act standup

echo
echo "== act: a skill it does not have — refused, with the list it does have"
$AGENTD act sit_toggle || echo "(exit $?: refused, as it should be)"

echo
echo "== walk: a fixed velocity for one second, then a stop"
$AGENTD walk --vx 0.1 --seconds 1

echo
echo "== goto: closed loop to a point, at 20 Hz, with the guard chain in front of it"
$AGENTD goto 0.3 0.2

echo
echo "== stop: does not go through the model, does not wait for anything"
$AGENTD stop

echo
echo "done. for real physics: cargo xtask sim up && target/debug/agentd --socket \$HOME/.cache/agentd-sim/duck.sock observe"
