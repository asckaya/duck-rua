#!/bin/sh
# Install, restart and read the log of the duck's agentd service.
#
# The unit is a *user* unit (`systemctl --user`), because the parts of the duck the panel uses
# belong to the account: the speaker is group `audio`, and the settings live in
# `~/.config/agentd/`. Linger is what keeps it running after the ssh session closes, and
# enabling it is the one step that may need a password — if polkit refuses, this says so
# instead of pretending to have done it.
#
# Usage:
#   ./scripts/service.sh install      # copy the unit, enable, start, linger
#   ./scripts/service.sh install listen   # the ears instead of the panel
#   ./scripts/service.sh restart
#   ./scripts/service.sh status
#   ./scripts/service.sh logs        # ~/agentd/<panel|listen>.log, last 40 lines
#   ./scripts/service.sh stop
#   ./scripts/service.sh uninstall
#   DUCK=other-host ./scripts/service.sh status
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(dirname "$here")
duck="${DUCK:-duck}"
# Two units, one script: `panel` is the page's server and is what runs today; `listen` is the
# ears. They are separate processes because they fail differently.
which="${2:-panel}"
case "$which" in
    panel) name=agentd ;;
    listen) name=agentd-listen ;;
    *) printf 'service: unknown unit %s (panel or listen)\n' "$which" >&2; exit 2 ;;
esac
unit="$root/deploy/$name.service"
log_log="~/agentd/$([ "$which" = panel ] && echo panel || echo listen).log"

say() { printf '%s\n' "$*"; }
die() { printf 'service: %s\n' "$*" >&2; exit 1; }

[ -f "$unit" ] || die "no unit at $unit"

# Everything runs as the duck's own login account, whatever it is called.
remote() {
    ssh -o ConnectTimeout=8 "$duck" "sh -s" <<EOF
$1
EOF
}

# Is the service installed at all? `is-enabled` on a missing unit is an error, not "disabled".
installed() {
    remote "systemctl --user list-unit-files $name.service >/dev/null 2>&1 &&
            systemctl --user is-enabled $name.service >/dev/null 2>&1"
}

case "${1:-}" in
install)
    say "== stopping anything started by hand"
    # A process outside the unit would keep the port and the speaker, and the unit would
    # restart forever against "address already in use".
    if [ "$which" = panel ]; then
        remote 'pkill -f "bin/agentd serve" 2>/dev/null || true
                sleep 1
                pgrep -af "bin/agentd serve" || echo "nothing running by hand"'
    else
        remote 'pkill -f "bin/agentd listen" 2>/dev/null || true
                sleep 1
                pgrep -af "bin/agentd listen" || echo "nothing running by hand"'
    fi

    say "== copying the unit"
    ssh -o ConnectTimeout=8 "$duck" 'mkdir -p ~/.config/systemd/user'
    scp -q "$unit" "$duck:.config/systemd/user/$name.service"

    say "== enabling"
    remote "systemctl --user daemon-reload
            systemctl --user enable --now $name.service
            systemctl --user --no-pager --lines=0 status $name.service | head -6"

    say "== linger (runs after the ssh session ends, and at boot)"
    if remote 'loginctl show-user "$(id -un)" | grep -q "Linger=yes"'; then
        say "already on"
    elif remote 'loginctl enable-linger "$(id -un)" 2>/dev/null'; then
        say "on"
    else
        say "NOT on — run this once as root:"
        say "  sudo loginctl enable-linger microduck"
        say "until then the service starts when someone logs in and stops when the last"
        say "session ends (logind reaps the user manager)."
    fi

    if [ "$which" = panel ]; then
        say "== panel"
        remote 'hostname -I 2>/dev/null | cut -d" " -f1 | sed "s|^|  http://|; s|$|:8770|"'
    else
        say "== ears; the log is where a heard word lands"
        remote 'tail -n 5 ~/agentd/listen.log 2>/dev/null || echo "  (nothing logged yet)"'
    fi
    ;;
restart)
    remote "systemctl --user restart $name.service && sleep 1 && systemctl --user --no-pager --lines=0 status $name.service | head -6"
    ;;
status)
    remote "systemctl --user --no-pager --lines=8 status $name.service"
    ;;
logs)
    # The units append to a file because this board's journal is not persistent: `journalctl
    # --user` on a fresh boot answers "No journal files were found", which is not a useful log.
    say "== following $log_log; ^C to stop"
    ssh -o ConnectTimeout=8 -t "$duck" "test -f $log_log && tail -n 40 -f $log_log || echo 'no $log_log yet (has the unit started?)'"
    ;;
stop)
    remote "systemctl --user stop $name.service && systemctl --user --no-pager --lines=0 status $name.service | head -4"
    ;;
uninstall)
    remote "systemctl --user disable --now $name.service 2>/dev/null || true
            rm -f ~/.config/systemd/user/$name.service
            systemctl --user daemon-reload
            echo 'unit removed; ~/agentd and ~/.config/agentd are untouched'"
    ;;
*)
    awk 'NR>1 && /^#/ {sub(/^# ?/, ""); print; next} NR>1 {exit}' "$0"
    exit 2
    ;;
esac
