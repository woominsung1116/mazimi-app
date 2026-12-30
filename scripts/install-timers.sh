#!/bin/bash
# =============================================================================
# Mazimi: install the host timers in scripts/systemd (deploy.sh runs this; by
# hand: sudo bash scripts/install-timers.sh). Safe to run again.
#
# Backup, cleanup and watchdog are always switched on. A timer that does other
# work and that somebody switched off (form-auto.sh stop, systemctl disable)
# stays off. The cost guard is not touched: it can stop this server, so only a
# person installs it and switches it on (docs/oracle-runbook.md, section 1).
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
UNIT_DIR="${SYSTEMD_UNIT_DIR:-/etc/systemd/system}"
BY_HAND=mazimi-cost-guard
ALWAYS_ON=" mazimi-backup.timer mazimi-host-cleanup.timer mazimi-watchdog.timer "

if [[ $(id -u) -ne 0 ]]; then
    echo "Host timers need root: sudo bash $REPO_ROOT/scripts/install-timers.sh" >&2
    exit 1
fi
command -v systemctl >/dev/null 2>&1 && [[ -d "$UNIT_DIR" ]] || { echo "No systemd on this host" >&2; exit 1; }

# Retired: the worker revalidates sources itself, and this unit started compose
# without the production settings.
if [[ -e "$UNIT_DIR/mazimi-revalidate.timer" || -e "$UNIT_DIR/mazimi-revalidate.service" ]]; then
    systemctl disable --now mazimi-revalidate.timer >/dev/null 2>&1 || true
    rm -f "$UNIT_DIR/mazimi-revalidate.timer" "$UNIT_DIR/mazimi-revalidate.service"
    echo "Removed the retired mazimi-revalidate timer"
fi

# Asked before the files are copied: a unit that was never here is new, not off.
keep_off=" "
for path in "$REPO_ROOT"/scripts/systemd/*.timer; do
    timer=$(basename "$path")
    [[ "$timer" != "$BY_HAND".* ]] || continue
    [[ "$ALWAYS_ON" != *" $timer "* ]] || continue
    case "$(systemctl is-enabled "$timer" 2>/dev/null || true)" in
        disabled | masked) keep_off+="$timer " ;;
    esac
done

for path in "$REPO_ROOT"/scripts/systemd/*; do
    unit=$(basename "$path")
    [[ "$unit" != "$BY_HAND".* ]] || continue
    [[ "$keep_off" != *" $unit "* ]] || continue
    # Units name the default checkout /opt/mazimi; point them at this one.
    sed "s#/opt/mazimi#$REPO_ROOT#g" "$path" > "$UNIT_DIR/$unit"
    chmod 0644 "$UNIT_DIR/$unit"
done
systemctl daemon-reload

for path in "$REPO_ROOT"/scripts/systemd/*.timer; do
    timer=$(basename "$path")
    [[ "$timer" != "$BY_HAND".* ]] || continue
    if [[ "$keep_off" == *" $timer "* ]]; then
        echo "$timer was switched off by hand and stays off (sudo systemctl enable --now $timer)"
    else
        systemctl enable --now "$timer" >/dev/null
        echo "$timer is on"
    fi
done
