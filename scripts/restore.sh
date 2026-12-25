#!/bin/bash
# =============================================================================
# Mazimi — Verified PostgreSQL Restore
# Usage: ./scripts/restore.sh backups/wello_YYYYMMDD_HHMMSS.sql.gz
#
# This is intentionally interactive because it replaces the configured target
# database. Automation must opt in with RESTORE_CONFIRM=RESTORE.
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/.env.production"
COMPOSE="docker compose --env-file $ENV_FILE -f $REPO_ROOT/compose.yml"
RESET_SQL="$REPO_ROOT/scripts/restore-reset.sql"
FINISH_SQL="$REPO_ROOT/scripts/restore-finish.sql"
BACKUP_FILE="${1:-}"

log() { printf '[restore] %s\n' "$*"; }
die() { printf '[restore:error] %s\n' "$*" >&2; exit 1; }

[[ -n "$BACKUP_FILE" ]] || die "Usage: $0 <backup.sql.gz>"
[[ -f "$BACKUP_FILE" ]] || die "Backup not found: $BACKUP_FILE"
[[ -f "$ENV_FILE" ]] || die ".env.production not found at $ENV_FILE"
[[ -f "$RESET_SQL" ]] || die "Restore reset SQL not found: $RESET_SQL"
[[ -f "$FINISH_SQL" ]] || die "Restore finish SQL not found: $FINISH_SQL"

set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

[[ -n "${DATABASE_URL:-}" ]] || die "DATABASE_URL is not configured"
# shellcheck source=scripts/compose-files.sh
source "$REPO_ROOT/scripts/compose-files.sh"
# shellcheck source=scripts/pg-client.sh
source "$REPO_ROOT/scripts/pg-client.sh"
command -v gzip >/dev/null 2>&1 || die "gzip is required"

log "Verifying gzip stream"
gzip -t "$BACKUP_FILE" || die "Backup gzip verification failed"

CHECKSUM_FILE="$BACKUP_FILE.sha256"
if [[ -f "$CHECKSUM_FILE" ]]; then
    BACKUP_DIR="$(cd "$(dirname "$BACKUP_FILE")" && pwd)"
    CHECKSUM_NAME="$(basename "$CHECKSUM_FILE")"
    if command -v sha256sum >/dev/null 2>&1; then
        (cd "$BACKUP_DIR" && sha256sum -c "$CHECKSUM_NAME") \
            || die "Backup checksum verification failed"
    elif command -v shasum >/dev/null 2>&1; then
        (cd "$BACKUP_DIR" && shasum -a 256 -c "$CHECKSUM_NAME") \
            || die "Backup checksum verification failed"
    else
        die "sha256sum or shasum is required to verify the checksum"
    fi
else
    die "Checksum file not found: $CHECKSUM_FILE"
fi

# Host, port and database name; no user, password or options.
TARGET="${PG_TARGET#*://}"
TARGET="${TARGET##*@}"
log "All application data in ${TARGET%%\?*} will be replaced by $(basename "$BACKUP_FILE")"
if [[ "${RESTORE_CONFIRM:-}" != "RESTORE" ]]; then
    read -r -p "Type RESTORE to continue: " confirmation
    [[ "$confirmation" == "RESTORE" ]] || die "Restore cancelled"
fi

# The watchdog leaves the services stopped while this file exists. A failed
# restore keeps it; the next restore or deploy that succeeds removes it.
RESTORE_MARK="$REPO_ROOT/backups/.restore-in-progress"
mkdir -p "$REPO_ROOT/backups"
touch "$RESTORE_MARK"
trap '[[ ! -e "$RESTORE_MARK" ]] || log "The restore did not finish. The services stay stopped and the watchdog leaves them alone. To start them on the data as it is: rm $RESTORE_MARK, then docker compose up -d"' EXIT

log "Stopping write-capable application services"
$COMPOSE stop api worker web >/dev/null 2>&1 || true

if [[ "${SKIP_PRE_RESTORE_BACKUP:-false}" != "true" ]]; then
    log "Creating pre-restore safety backup"
    # Status 3: the backup is good, only its off-host copy is missing.
    "$REPO_ROOT/scripts/backup.sh" "$REPO_ROOT/backups/pre-restore" || [[ $? -eq 3 ]]
else
    log "SKIP_PRE_RESTORE_BACKUP=true — no safety backup will be created"
fi

log "Applying the current application schema before restoring data"
$COMPOSE run --rm --no-deps api api-migrate

log "Replacing application data in one transaction"
if ! {
    # psql commits when its input ends, so input that breaks off must end in an
    # error: close a table's open data, then raise. The exit status fails too.
    { cat "$RESET_SQL" && gunzip -c "$BACKUP_FILE" && cat "$FINISH_SQL"; } || {
        printf '\n\\.\n;\nDO $$ BEGIN RAISE EXCEPTION %s; END $$;\n' "'the backup could not be read to its end'"
        false
    }
} | pg_client psql \
        --set=ON_ERROR_STOP=on \
        --single-transaction; then
    die "Restore failed. Application services remain stopped; inspect PostgreSQL before restarting them."
fi

rm -f "$RESTORE_MARK"
log "Starting application services"
$COMPOSE up -d api worker web
# Started if it does not run, never replaced: a new proxy would lose the
# networks that were connected by hand. deploy.sh takes care of those.
$COMPOSE up -d --no-deps --no-recreate caddy

log "Restore completed. Verify /api/ready and the admin operation queues before reopening traffic."
