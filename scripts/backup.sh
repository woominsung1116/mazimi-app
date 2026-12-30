#!/bin/bash
# =============================================================================
# Mazimi — PostgreSQL Backup Script
# Usage: ./scripts/backup.sh [backup_dir]
#
# Crontab example (daily at 03:00):
#   0 3 * * * /opt/mazimi/scripts/backup.sh >> /var/log/mazimi-backup.log 2>&1
#
# Optional copies off this host, each off until its setting is there:
#   BACKUP_UPLOAD_URL      the backup as it is, through a write-only Object Storage
#                          pre-authenticated request URL (ends in /o/)
#   OFFSITE_BACKUP_TARGET  the backup and the settings file, both encrypted for a
#                          public key whose private half is not on this host
# docs/oracle-runbook.md, section 5.
# Backups older than RETENTION_DAYS are automatically pruned.
#
# Exit status: 0 everything asked for was done; 3 the backup on this host is
# good but the off-host part is not; anything else, no backup was made.
# =============================================================================
set -euo pipefail
# Backups may contain personal application records.
umask 077

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/.env.production"
COMPOSE="docker compose --env-file $ENV_FILE -f $REPO_ROOT/compose.yml"

RED='\033[0;31m'
GREEN='\033[0;32m'
CYAN='\033[0;36m'
YELLOW='\033[1;33m'
NC='\033[0m'

log()  { echo -e "${CYAN}[backup $(date '+%H:%M:%S')]${NC} $*"; }
ok()   { echo -e "${GREEN}[ok]${NC} $*"; }
warn() { echo -e "${YELLOW}[warn]${NC} $*"; }
die()  { echo -e "${RED}[error]${NC} $*" >&2; exit 1; }

# Load production env
if [[ -f "$ENV_FILE" ]]; then
    set -a
    # shellcheck disable=SC1090
    source "$ENV_FILE"
    set +a
else
    die ".env.production not found at $ENV_FILE"
fi

# shellcheck source=scripts/pg-client.sh
source "$REPO_ROOT/scripts/pg-client.sh"

# Resolve settings after loading the file so scheduled runs honor it too.
BACKUP_DIR="${1:-${BACKUP_DIR:-$REPO_ROOT/backups}}"
RETENTION_DAYS="${BACKUP_RETENTION_DAYS:-7}"
[[ "$RETENTION_DAYS" =~ ^[1-9][0-9]*$ ]] || die "BACKUP_RETENTION_DAYS must be a positive integer"
TIMESTAMP=$(date +"%Y%m%d_%H%M%S")
BACKUP_FILE="$BACKUP_DIR/wello_${TIMESTAMP}.sql.gz"
PARTIAL_FILE="$BACKUP_FILE.partial"
CHECKSUM_FILE="$BACKUP_FILE.sha256"

mkdir -p "$BACKUP_DIR"
chmod 700 "$BACKUP_DIR"
SEALED_FILE="$BACKUP_FILE.age.partial"
cleanup_partial() { rm -f "$PARTIAL_FILE" "$SEALED_FILE"; }
trap cleanup_partial EXIT

log "Starting backup -> $BACKUP_FILE"

# Tables whose rows are not backed up. Every backup is stored for a week, here
# and off this host, so a table belongs here only when an empty copy after a
# restore loses nothing and breaks nothing:
#   _sqlx_migrations  owned by the deployed application version, never copied
#                     between environments.
#   ingestion_items   per-run crawl log; the worker's retention job already
#                     prunes it (RETENTION_ALLOWLIST, crates/worker/src/storage.rs).
#                     Its readers (a run's failed ids, youth_center freshness
#                     for condition reviews) only look at recent runs and
#                     work on an empty table.
# No other table references these, so a restore leaves them empty and valid.
# Never list a user table (accounts, profiles, applications, saves, alerts,
# documents) or source data the worker reads back: source_snapshots holds the
# provider payloads that apply-entry links and link resolution are built from.
EXCLUDED_TABLE_DATA=(_sqlx_migrations ingestion_items)
EXCLUDE_ARGS=()
for table in "${EXCLUDED_TABLE_DATA[@]}"; do
    EXCLUDE_ARGS+=("--exclude-table-data=public.$table")
done

# The versioned SQLx migrations are the schema source of truth. Back up only
# application data in `public`; dumping the whole Supabase database would also
# capture provider-managed schemas and extensions that cannot be restored to a
# standard PostgreSQL server.
pg_client pg_dump \
    --format=plain \
    --schema=public \
    --data-only \
    "${EXCLUDE_ARGS[@]}" \
    --no-owner \
    --no-acl \
    | gzip -9 > "$PARTIAL_FILE"

[[ -s "$PARTIAL_FILE" ]] || die "pg_dump produced an empty backup"
gzip -t "$PARTIAL_FILE" || die "backup compression verification failed"
mv "$PARTIAL_FILE" "$BACKUP_FILE"

if command -v sha256sum >/dev/null 2>&1; then
    (cd "$BACKUP_DIR" && sha256sum "$(basename "$BACKUP_FILE")") > "$CHECKSUM_FILE"
elif command -v shasum >/dev/null 2>&1; then
    (cd "$BACKUP_DIR" && shasum -a 256 "$(basename "$BACKUP_FILE")") > "$CHECKSUM_FILE"
else
    die "sha256sum or shasum is required to checksum backups"
fi

BACKUP_SIZE=$(du -sh "$BACKUP_FILE" | cut -f1)
ok "Backup written: $BACKUP_FILE ($BACKUP_SIZE)"

# -----------------------------------------------------------------------------
# Prune old backups. Before the upload, which may fail or be stopped: old copies
# go on time whatever becomes of it.
# -----------------------------------------------------------------------------
log "Pruning backups older than ${RETENTION_DAYS} days..."
PRUNED=0
while IFS= read -r old_file; do
    rm -f "$old_file"
    rm -f "$old_file.sha256"
    log "  Removed: $(basename "$old_file")"
    PRUNED=$((PRUNED + 1))
done < <(find "$BACKUP_DIR" -name "wello_*.sql.gz" -mmin "+$((RETENTION_DAYS * 1440))" 2>/dev/null || true)

if [[ $PRUNED -eq 0 ]]; then
    ok "No old backups to prune"
else
    ok "Pruned $PRUNED old backup(s)"
fi

# -----------------------------------------------------------------------------
# Optional: copies off this host
# -----------------------------------------------------------------------------
UPLOAD_URL="${BACKUP_UPLOAD_URL:-}"
UPLOAD_URL="${UPLOAD_URL%/}"
OFFSITE_TARGET="${OFFSITE_BACKUP_TARGET:-}"
OFFSITE_TARGET="${OFFSITE_TARGET%/}"
OFFSITE_KEY="${OFFSITE_BACKUP_AGE_RECIPIENT:-}"
OFFSITE_DAYS="${OFFSITE_BACKUP_RETENTION_DAYS:-7}"

# For all uploads together. mazimi-backup.service allows more than this on top of
# the dump, so a hanging upload ends here and is reported, not killed there.
OFFSITE_SECONDS=600

offsite_error() { echo -e "${RED}[error]${NC} off-host copy: $*" >&2; }

# Runs a command for as long as the uploads may still take.
in_time() {
    local left=$((OFFSITE_DEADLINE - SECONDS))
    ((left > 0)) || { offsite_error "the uploads took longer than $OFFSITE_SECONDS seconds"; return 1; }
    timeout "$left" "$@"
}

# Through the link, as it is: never the settings file, which holds secrets.
upload_plain() {
    local file
    [[ "$UPLOAD_URL" == https://* ]] || { offsite_error "BACKUP_UPLOAD_URL must start with https://"; return 1; }
    for file in "$BACKUP_FILE" "$CHECKSUM_FILE"; do
        # The URL is a credential, so it goes through stdin instead of argv.
        printf 'url = "%s/%s"\n' "$UPLOAD_URL" "$(basename "$file")" \
            | in_time curl --config - --fail --silent --show-error --retry 3 \
                --output /dev/null --upload-file "$file" \
            || { offsite_error "$(basename "$file") was not uploaded to Object Storage"; return 1; }
    done
}

# offsite_put <file> <name>: one upload, checked against what was sent. The
# target may be an upload link, which is a secret: curl reads it from stdin.
offsite_put() {
    local file="$1" name="$2" size sent
    if [[ "$OFFSITE_TARGET" == https://* ]]; then
        # The server refuses a body that does not match Content-MD5.
        printf 'url = "%s/%s"\nheader = "Content-MD5: %s"\n' "$OFFSITE_TARGET" "$name" \
            "$(openssl md5 -binary "$file" | openssl base64)" \
            | in_time curl --config - --fail --silent --show-error --retry 3 \
                --output /dev/null --upload-file "$file"
    else
        in_time rclone copyto "$file" "$OFFSITE_TARGET/$name" || return 1
        size=$(wc -c < "$file" | tr -d ' ')
        sent=$(in_time rclone lsf --format s "$OFFSITE_TARGET/$name") || return 1
        [[ "$sent" == "$size" ]]
    fi
}

offsite_put_sealed() {
    age -r "$OFFSITE_KEY" -o "$SEALED_FILE" "$1" || { offsite_error "encryption failed"; return 1; }
    offsite_put "$SEALED_FILE" "$2" || { offsite_error "$2 was not uploaded"; return 1; }
    rm -f "$SEALED_FILE"
}

# Called in a condition, where `set -e` does not apply: every step returns.
offsite_copy() {
    local tool=rclone
    if [[ -z "$OFFSITE_TARGET" ]]; then
        offsite_error "USE_S3 is replaced by OFFSITE_BACKUP_TARGET, which is not set"
        return 1
    fi
    case "$OFFSITE_TARGET" in
        https://*) tool=curl ;;
        *://*) offsite_error "an upload link must start with https://"; return 1 ;;
    esac
    # Without a remote name rclone writes to a folder of this machine.
    if [[ "$tool" == rclone && ! "$OFFSITE_TARGET" =~ ^[A-Za-z0-9_-]+:.+ ]]; then
        offsite_error "OFFSITE_BACKUP_TARGET must be an https:// upload link or <rclone remote>:<path>"
        return 1
    fi
    if [[ ! "$OFFSITE_KEY" =~ ^age1[0-9a-z]+$ ]]; then
        offsite_error "OFFSITE_BACKUP_AGE_RECIPIENT must be the public key (age1...); the private key must not be on this host"
        return 1
    fi
    if [[ ! "$OFFSITE_DAYS" =~ ^[1-7]$ ]]; then
        offsite_error "OFFSITE_BACKUP_RETENTION_DAYS must be 1 to 7; the privacy policy promises that no backup outlives 8 days"
        return 1
    fi
    command -v age >/dev/null 2>&1 || { offsite_error "age is not installed"; return 1; }
    command -v "$tool" >/dev/null 2>&1 || { offsite_error "$tool is not installed"; return 1; }

    # The settings hold secrets but no user data, and a new host needs them long
    # after the last backup is gone. So they have a folder of their own, outside
    # the 7-day rule: one file a month, replaced daily.
    offsite_put_sealed "$ENV_FILE" "settings/settings_$(date +%Y%m).env.age" || return 1
    offsite_put_sealed "$BACKUP_FILE" "$(basename "$BACKUP_FILE").age" || return 1
    # Of the plain file: restore.sh checks it after decryption.
    offsite_put "$CHECKSUM_FILE" "$(basename "$CHECKSUM_FILE")" \
        || { offsite_error "the checksum was not uploaded"; return 1; }

    # Only after a good copy, so the last good one is never the one removed.
    # An upload link cannot delete: there the storage's own rule must.
    if [[ "$tool" == rclone ]]; then
        in_time rclone delete "$OFFSITE_TARGET" --min-age "${OFFSITE_DAYS}d" --max-depth 1 \
            --include 'wello_*.sql.gz.age' --include 'wello_*.sql.gz.sha256' \
            || { offsite_error "copies older than $OFFSITE_DAYS days could not be deleted"; return 1; }
    fi
}

OFFSITE_STATE=off
OFFSITE_DEADLINE=$((SECONDS + OFFSITE_SECONDS))
if [[ -n "$UPLOAD_URL" ]]; then
    log "Uploading to Object Storage"
    if upload_plain; then
        OFFSITE_STATE=ok
        ok "Uploaded to Object Storage"
    else
        OFFSITE_STATE=failed
    fi
fi
if [[ -n "$OFFSITE_TARGET" || "${USE_S3:-false}" == "true" ]]; then
    log "Copying the backup and the settings off this host"
    if offsite_copy; then
        [[ "$OFFSITE_STATE" == failed ]] || OFFSITE_STATE=ok
        ok "Encrypted copies are off this host"
    else
        OFFSITE_STATE=failed
    fi
fi

# -----------------------------------------------------------------------------
# List current backups
# -----------------------------------------------------------------------------
log "Current backups in $BACKUP_DIR:"
CURRENT_COUNT=0
while IFS= read -r current_backup; do
    current_size=$(du -h "$current_backup" | cut -f1)
    log "  $current_backup ($current_size)"
    CURRENT_COUNT=$((CURRENT_COUNT + 1))
done < <(find "$BACKUP_DIR" -maxdepth 1 -type f -name 'wello_*.sql.gz' -print | sort)

if [[ $CURRENT_COUNT -eq 0 ]]; then
    log "  (none)"
fi

echo ""
echo "To restore from this backup with checksum verification and a pre-restore snapshot:"
echo "  ./scripts/restore.sh $BACKUP_FILE"
echo ""

# The daily summary and the "no recent backup" alarm read this. A backup is
# good without it, and a report that stays away raises that alarm.
"$REPO_ROOT/scripts/ops-notify.sh" backup "$OFFSITE_STATE" || warn "The backup could not be reported to the app"

if [[ "$OFFSITE_STATE" == failed ]]; then
    offsite_error "NOT complete (see above); the backup on this host is good"
    exit 3
fi
