#!/bin/bash
# =============================================================================
# Mazimi: how this host tells somebody. Used by the timers, the watchdog,
# backup.sh, and by hand:
#
#   ops-notify.sh test                                  # one test message on every alarm channel
#   ops-notify.sh open <key> <error|warning> <message>  # open a host incident and send it
#   ops-notify.sh close <key>                           # it is over
#   ops-notify.sh unit-failed|unit-ok <unit>            # for systemd units
#   ops-notify.sh backup ok|failed|off                  # a backup was made; state of its off-host copy
#   ops-notify.sh ping                                  # OPS_HOST_HEARTBEAT_URL, if set
#
# The worker image does the work (incident list, mail, webhook), in a container
# of its own, so a stopped worker does not matter. Without Docker the webhook is
# called from here. Nobody can report a dead host from the host: that is what
# the outside service behind the heartbeat address is for.
# =============================================================================
set -euo pipefail
umask 077

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/.env.production"
STATE_DIR="${OPS_NOTIFY_STATE_DIR:-/var/lib/mazimi-ops}"
# An incident that goes on is sent again after this long, not every few minutes.
REPEAT_MINUTES=360

log() { echo "[ops-notify] $*" >&2; }

# A value from the settings file: the last KEY=value line, quotes stripped. The
# file is not sourced, so a timer does not hold every secret.
setting() {
    sed -n "s/^$1=//p" "$ENV_FILE" 2>/dev/null | tail -n 1 | sed -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'\$/\1/"
}

worker_tool() {
    timeout 90 docker compose --env-file "$ENV_FILE" -f "$REPO_ROOT/compose.yml" \
        run --rm -T --no-deps worker ops-notify "$@"
}

# The address is a secret, so it goes to curl on stdin and not in the process list.
call_url() {
    local url="$1"
    shift
    printf 'url = "%s"\n' "$url" \
        | curl --config - --fail --silent --show-error --max-time 10 --retry 2 --output /dev/null "$@"
}

webhook() {
    local url field=text message
    url="$(setting OPS_ALERT_WEBHOOK_URL)"
    [[ "$url" == https://* ]] || return 1
    [[ "$(setting OPS_ALERT_WEBHOOK_FORMAT)" == discord ]] && field=content
    message="$(printf '%s' "$1" | tr -d '"\\' | tr '\n\r\t' '   ')"
    call_url "$url" --header 'Content-Type: application/json' --data "{\"$field\":\"[Mazimi][HOST] $message\"}"
}

marker() {
    [[ "$1" =~ ^[A-Za-z0-9@._-]{1,100}$ ]] || { log "bad key"; exit 2; }
    mkdir -p "$STATE_DIR"
    echo "$STATE_DIR/$1"
}

open_incident() {
    local key="$1" severity="$2" message="$3" file
    file="$(marker "$key")"
    if [[ -n "$(find "$file" -mmin "-$REPEAT_MINUTES" 2>/dev/null)" ]]; then
        log "$key goes on; it was already reported"
        return 0
    fi
    worker_tool open "$key" "$severity" "$message" || webhook "$message" || {
        log "NOBODY WAS TOLD: $message"
        return 1
    }
    touch "$file"
}

close_incident() {
    local file
    file="$(marker "$1")"
    [[ -e "$file" ]] || return 0
    worker_tool close "$1" || return 1
    rm -f "$file"
}

case "${1:-}:$#" in
    test:1) worker_tool test ;;
    open:4) open_incident "$2" "$3" "$4" ;;
    close:2) close_incident "$2" ;;
    unit-failed:2)
        open_incident "unit-$2" error \
            "서버 예약 작업 $2 이(가) 실패했습니다. 서버에서 journalctl -u $2.service -n 100 으로 이유를 확인하세요." ;;
    unit-ok:2) close_incident "unit-$2" ;;
    backup:2) worker_tool backup "$2" ;;
    ping:1)
        url="$(setting OPS_HOST_HEARTBEAT_URL)"
        [[ -n "$url" ]] || exit 0
        [[ "$url" == https://* ]] || { log "OPS_HOST_HEARTBEAT_URL must be https://"; exit 2; }
        call_url "$url" ;;
    *)
        sed -n '4,13p' "$0" >&2
        exit 2 ;;
esac
