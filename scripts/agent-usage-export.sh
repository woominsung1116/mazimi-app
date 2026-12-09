#!/bin/bash
# AI 비서 학습 자료: consented assistant runs, masked, used only to retrain
# the assistant's model. Run by the operator on the laptop where training
# runs, from any mazimi checkout, never as root:
#   scripts/agent-usage-export.sh SINCE        new file in the training folder
#   scripts/agent-usage-export.sh SINCE count  numbers only, on stdout
#   scripts/agent-usage-export.sh prune        apply the deletion rule
#   scripts/agent-usage-export.sh train-prep   prune, then print the folder
# SINCE is an RFC 3339 time or a date (00:00 KST).
#
# Training reads only the folder train-prep prints, and only when train-prep
# exits 0: on any failure it exits non-zero and prints nothing on stdout.
# Export and train-prep refuse to run unless FileVault is on (fdesetup), so
# the files are encrypted at rest.
#
# The work is the API image's agent-usage-export on the production host,
# reached over ssh:
#   MAZIMI_HOST      ssh destination, default the alias mazimi-prod
#   MAZIMI_HOST_DIR  the host's deploy checkout holding compose.yml and
#                    .env.production, default /opt/mazimi
# It reads only
# assistant_training_runs (AI 비서 학습 동의 granted on the current text,
# runs from the grant on; migration 20261209900001), masks every text as the
# stored goal is masked, never prints a profile change's value, and salts the
# account number per export (crates/api/src/training_export.rs). The output
# streams back over ssh: the host keeps no file.
#
# Files (개인정보처리방침 제9조; owner: 운영자):
# - Only in ~/.mazimi/training-data, one fixed folder outside every checkout
#   (so no repository, worktree or image holds them), excluded from Time
#   Machine (tmutil addexclusion). The home folder itself is not synced by
#   iCloud Drive; do not move this folder into Desktop or Documents when
#   those are synced. One agent-usage-<UTC time>.jsonl per export, its salt
#   beside it in .salt (needed to remove a member's lines). Folders 0700,
#   files 0600. Nothing else stays there: prune deletes any other file (a
#   .tmp left by a crash, a lone .jsonl or .salt).
# - prune deletes a file 12 months after its export, from the time in its
#   name and without the host, then removes from the rest the lines of
#   members who withdrew the consent or deleted their account or the
#   conversation (the host's keep, which checks the 12 months again). It runs before every export and in train-prep, so no file is
#   used before it. scripts/launchd/kr.mazimi.training-prune.plist can also
#   run it daily (optional, not relied on); its stderr goes to
#   ~/.mazimi/logs/training-prune.log (file names and errors only), outside
#   the training folder. Every prune creates that folder (0700) and cuts the
#   log to its last 200 lines once it passes 256 KiB. A failure exits
#   non-zero, says so on stderr and raises a macOS notification. Files are
#   not copied anywhere.
set -euo pipefail
DIR="$HOME/.mazimi/training-data"
LOGS="$HOME/.mazimi/logs"
LOG="$LOGS/training-prune.log"
HOST="${MAZIMI_HOST:-mazimi-prod}"
HOST_DIR="${MAZIMI_HOST_DIR:-/opt/mazimi}"
STAMP='^agent-usage-([0-9]{4})([0-9]{2})([0-9]{2})T([0-9]{2})([0-9]{2})([0-9]{2})Z$'
# First stdout line of the host's `keep` (crates/api/src/bin/agent_usage_export.rs).
KEEP=mazimi-training-keep
EXPIRED=mazimi-training-expired
umask 077

notify() {
    [[ "${MAZIMI_TRAINING_NOTIFY:-1}" == 1 ]] && command -v osascript >/dev/null 2>&1 || return 0
    osascript -e "display notification \"$1\" with title \"마지미 학습 자료\"" >/dev/null 2>&1 || true
}

REPORTED=0
fail() {
    echo "agent-usage-export: $*" >&2
    notify "실패했어요. 학습에 쓰기 전에 다시 실행하세요."
    REPORTED=1
    exit 1
}

# Files made as root would be left behind by the operator's next prune.
[[ $EUID -ne 0 ]] || fail "run as the operator, not root"

# The folder is readable only on an encrypted disk. Tests set
# MAZIMI_TRAINING_SKIP_FILEVAULT_CHECK=1; nothing else does.
require_filevault() {
    [[ "${MAZIMI_TRAINING_SKIP_FILEVAULT_CHECK:-0}" == 1 ]] && return 0
    [[ "$(fdesetup status 2>/dev/null)" == "FileVault is On."* ]] ||
        fail "FileVault is not on (fdesetup status); turn it on before exporting or training"
}

# A file 12 months past the time in its name (training_export::expired:
# exported < now - 12 months).
expired() {
    [[ "$1" =~ $STAMP ]] || return 1
    local due="$((BASH_REMATCH[1] + 1))${BASH_REMATCH[2]}${BASH_REMATCH[3]}${BASH_REMATCH[4]}${BASH_REMATCH[5]}${BASH_REMATCH[6]}"
    [[ "$due" < "$(date -u +%Y%m%d%H%M%S)" ]]
}

# The API image on the host; DATABASE_URL reaches the container from the
# host's .env.production, the salt goes on stdin.
run() {
    local args="" arg
    for arg in "$@"; do args+=" $(printf '%q' "$arg")"; done
    ssh -o BatchMode=yes -- "$HOST" \
        "cd $(printf '%q' "$HOST_DIR") && sudo -n docker compose --env-file .env.production -f compose.yml run --rm --no-deps -T api agent-usage-export$args"
}

# One export or prune at a time: the lock is held on fd 9 until exit.
lock() {
    mkdir -p "$DIR" "$LOGS"
    chmod 0700 "$HOME/.mazimi" "$DIR" "$LOGS"
    # The daily prune's log, capped in place (launchd appends to it).
    if [[ -f "$LOG" && $(wc -c < "$LOG") -gt 262144 ]]; then
        local last
        last="$(tail -n 200 "$LOG")"
        printf '%s\n' "$last" > "$LOG"
    fi
    # Out of Time Machine; tmutil is slow, so only when not yet marked.
    if command -v tmutil >/dev/null 2>&1 &&
        ! xattr -p com.apple.metadata:com_apple_backup_excludeItem "$DIR" >/dev/null 2>&1; then
        tmutil addexclusion "$DIR" >/dev/null 2>&1 || true
    fi
    exec 9>>"$DIR/.lock"
    perl -MFcntl=:flock -e 'open(my $f, ">&=", 9) or exit 2; flock($f, LOCK_EX | LOCK_NB) or exit 1' \
        || fail "another export or prune is running"
}

# Unfinished files go on any exit; an unexpected failure is reported too.
TMP=()
cleanup() {
    local status=$?
    [[ ${#TMP[@]} -eq 0 ]] || rm -f -- "${TMP[@]}"
    if [[ $status -ne 0 && $status -ne 2 && $REPORTED -eq 0 ]]; then
        echo "agent-usage-export: FAILED (exit $status)" >&2
        notify "실패했어요. 학습에 쓰기 전에 다시 실행하세요."
    fi
}
trap cleanup EXIT

prune() {
    local failed=0 entry name file at marker
    lock
    # Allowlist: a stamped .jsonl with its salt and the lock. Everything else
    # goes.
    for entry in "$DIR"/* "$DIR"/.[!.]* "$DIR"/..?*; do
        [[ -e "$entry" || -L "$entry" ]] || continue
        name="${entry##*/}"
        case "$name" in
            .lock) continue ;;
        esac
        if [[ -f "$entry" && ! -L "$entry" ]] && {
            [[ "$name" == *.jsonl && "${name%.jsonl}" =~ $STAMP && -s "${entry%.jsonl}.salt" ]] ||
            [[ "$name" == *.salt && "${name%.salt}" =~ $STAMP && -f "${entry%.salt}.jsonl" ]]; }; then
            continue
        fi
        rm -rf -- "$entry"
        echo "deleted $name: not an export with its salt" >&2
    done
    for file in "$DIR"/agent-usage-*.jsonl; do
        [[ -e "$file" ]] || continue
        if expired "$(basename "$file" .jsonl)"; then
            rm -f -- "$file" "${file%.jsonl}.salt"
            echo "deleted ${file##*/}: 12 months after its export" >&2
        fi
    done
    for file in "$DIR"/agent-usage-*.jsonl; do
        [[ -e "$file" ]] || continue
        [[ "$(basename "$file" .jsonl)" =~ $STAMP ]]
        at="${BASH_REMATCH[1]}-${BASH_REMATCH[2]}-${BASH_REMATCH[3]}T${BASH_REMATCH[4]}:${BASH_REMATCH[5]}:${BASH_REMATCH[6]}Z"
        TMP+=("$file.tmp")
        marker=""
        if cat "${file%.jsonl}.salt" "$file" | run keep "$at" > "$file.tmp"; then
            marker="$(head -n 1 "$file.tmp")"
        fi
        case "$marker" in
            "$KEEP")
                tail -n +2 "$file.tmp" > "$file.tmp.kept"
                TMP+=("$file.tmp.kept")
                chmod 0600 "$file.tmp.kept"
                mv -f -- "$file.tmp.kept" "$file" ;;
            "$EXPIRED")
                rm -f -- "$file" "${file%.jsonl}.salt"
                echo "deleted ${file##*/}: 12 months after its export" >&2 ;;
            *)
                echo "agent-usage-export: could not prune ${file##*/}; it is unchanged" >&2
                failed=1 ;;
        esac
        rm -f -- "$file.tmp"
    done
    [[ $failed -eq 0 ]] || fail "prune incomplete; training must not use $DIR until a prune succeeds"
}

case "${1:-}|${2:-}|$#" in
    prune\|\|1) prune ;;
    train-prep\|\|1) require_filevault; prune; echo "$DIR" ;;
    *\|count\|2) run "$1" count < /dev/null ;;
    *\|\|1)
        require_filevault
        prune
        stamp="$(date -u +%Y%m%dT%H%M%SZ)"
        file="$DIR/agent-usage-$stamp.jsonl"
        TMP+=("$file.tmp" "$file.salt.tmp")
        salt="$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')"
        printf '%s\n' "$salt" > "$file.salt.tmp"
        printf '%s\n' "$salt" | run "$1" > "$file.tmp" || fail "export failed; nothing was kept"
        mv -f -- "$file.salt.tmp" "${file%.jsonl}.salt"
        mv -f -- "$file.tmp" "$file"
        echo "$file ($(wc -l < "$file" | tr -d " ") lines)" ;;
    *) echo "usage: $0 SINCE [count] | prune | train-prep" >&2; exit 2 ;;
esac
