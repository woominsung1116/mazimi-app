#!/bin/bash
# =============================================================================
# Mazimi — One-Command Production Deployment
# Usage: ./scripts/deploy.sh
# Prerequisites: Docker, Docker Compose v2, domain DNS A record pointing to VPS
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/.env.production"
ENV_EXAMPLE="$REPO_ROOT/.env.production.example"
COMPOSE="docker compose --env-file $ENV_FILE -f $REPO_ROOT/compose.yml"

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
CYAN='\033[0;36m'
BOLD='\033[1m'
NC='\033[0m'

log()  { echo -e "${CYAN}[deploy]${NC} $*"; }
ok()   { echo -e "${GREEN}[ok]${NC} $*"; }
warn() { echo -e "${YELLOW}[warn]${NC} $*"; }
die()  { echo -e "${RED}[error]${NC} $*" >&2; exit 1; }

# -----------------------------------------------------------------------------
# 1. Check prerequisites
# -----------------------------------------------------------------------------
log "Checking prerequisites..."

command -v docker >/dev/null 2>&1 || die "Docker is not installed. See https://docs.docker.com/engine/install/"
docker compose version >/dev/null 2>&1 || die "Docker Compose v2 plugin not found. Run: apt install docker-compose-plugin"
command -v openssl >/dev/null 2>&1 || die "openssl is required for secret generation."

DOCKER_VERSION=$(docker version --format '{{.Server.Version}}' 2>/dev/null || echo "unknown")
ok "Docker $DOCKER_VERSION detected"

# -----------------------------------------------------------------------------
# 2. Copy .env.production.example → .env.production (if not exists)
# -----------------------------------------------------------------------------
if [[ ! -f "$ENV_FILE" ]]; then
    log "Creating .env.production from example..."
    cp "$ENV_EXAMPLE" "$ENV_FILE"
    warn ".env.production created. Please review and fill in real values before continuing."
    warn "  Edit: $ENV_FILE"
    echo ""
    read -rp "Press Enter after you have configured .env.production (Ctrl+C to abort): "
fi

ok ".env.production found"

# Source env file for validation
set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

# -----------------------------------------------------------------------------
# 3. Generate secrets if placeholders remain
# -----------------------------------------------------------------------------
log "Checking secrets..."

_replace_secret() {
    local key="$1"
    local length="${2:-48}"
    local encoding="${3:-base64}"
    local current
    current=$(grep "^${key}=" "$ENV_FILE" | cut -d'=' -f2- | tr -d '"' || true)
    if [[ -z "$current" || "$current" == *"CHANGE_ME"* ]]; then
        local secret
        case "$encoding" in
            base64) secret=$(openssl rand -base64 "$length" | tr -d '\n') ;;
            hex) secret=$(openssl rand -hex "$length") ;;
            *) die "Unsupported secret encoding: $encoding" ;;
        esac
        if grep -q "^${key}=" "$ENV_FILE"; then
            # Use | as delimiter to avoid issues with / in base64.
            sed -i.bak "s|^${key}=.*|${key}=${secret}|" "$ENV_FILE"
        else
            printf '\n%s=%s\n' "$key" "$secret" >> "$ENV_FILE"
        fi
        ok "Generated ${key}"
    else
        ok "${key} already set"
    fi
}

_replace_secret "JWT_SECRET" 48
# URI-safe hex avoids accidental parsing errors in DATABASE_URL.
_replace_secret "DB_PASSWORD" 32 hex
_replace_secret "OFFICIAL_PAGE_MCP_TOKEN" 48 hex

# Remove sed backup files
rm -f "$ENV_FILE.bak"
chmod 600 "$ENV_FILE"

# Re-source after secret generation
set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

# A host using the internal planner must keep its private API network on
# every rebuild. External planner URLs and hosts without the profile keep
# their existing Compose configuration.
if [[ "${ASSISTANT_AGENT_PLANNER_ENABLED:-false}" == true
      && "${ASSISTANT_AGENT_PLANNER_URL:-}" == "http://planner:11434"
      && -n "${PLANNER_OLLAMA_IMAGE:-}" ]]; then
    COMPOSE="$COMPOSE -f $REPO_ROOT/infra/docker/compose.planner.yml"
    log "Keeping the API on the internal planner network"
fi

if [[ "${MAZIMI_TEAM_SITE:-}" == "https://mazimi-qa.tail874359.ts.net" ]]; then
    COMPOSE="$COMPOSE -f $REPO_ROOT/infra/docker/compose.team.yml"
    log "Keeping the web service connected to the team test board"
fi

DATABASE_MODE="${DATABASE_MODE:-auto}"
case "$DATABASE_MODE" in
    auto)
        if [[ "$DATABASE_URL" == *"@db:"* ]]; then
            DATABASE_MODE="local"
        else
            DATABASE_MODE="external"
        fi
        ;;
    local|external) ;;
    *) die "DATABASE_MODE must be one of: auto, local, external" ;;
esac

if [[ "$DATABASE_MODE" == "local" ]]; then
    if [[ -z "${DB_PASSWORD:-}" || "$DB_PASSWORD" == *"CHANGE_ME"* ]]; then
        die "DB_PASSWORD is required when DATABASE_MODE=local"
    fi
    # Keep the generated compose password and SQLx DSN in lock-step. The
    # example intentionally contains a placeholder so a first deployment can
    # be completed without hand-copying a generated secret.
    LOCAL_DATABASE_URL="postgres://wello:${DB_PASSWORD}@db:5432/wello"
    if grep -q '^DATABASE_URL=' "$ENV_FILE"; then
        sed -i.bak "s|^DATABASE_URL=.*|DATABASE_URL=${LOCAL_DATABASE_URL}|" "$ENV_FILE"
    else
        printf '\nDATABASE_URL=%s\n' "$LOCAL_DATABASE_URL" >> "$ENV_FILE"
    fi
    rm -f "$ENV_FILE.bak"
    DATABASE_URL="$LOCAL_DATABASE_URL"
    ok "Database mode: local compose PostgreSQL"
else
    ok "Database mode: external PostgreSQL"
fi

# Validate required non-empty variables after local DATABASE_URL synthesis.
REQUIRED_VARS=(DOMAIN DATABASE_URL JWT_SECRET)
for var in "${REQUIRED_VARS[@]}"; do
    val="${!var:-}"
    if [[ -z "$val" || "$val" == *"CHANGE_ME"* ]]; then
        die "Required variable ${var} is not set or still has placeholder value. Edit $ENV_FILE"
    fi
done

ok "All required secrets validated"

if [[ ! "$DOMAIN" =~ ^[A-Za-z0-9]([A-Za-z0-9.-]*[A-Za-z0-9])?$ ]]; then
    die "DOMAIN must be a bare hostname without a scheme, path, port, or trailing slash"
fi

# Long-running SQLx services require the Supabase direct or session-pooler
# connection. The transaction pooler does not support prepared statements.
if [[ "$DATABASE_URL" == *".pooler.supabase.com:6543/"* ]]; then
    die "DATABASE_URL uses Supabase transaction pooling (port 6543). Use the direct or session pooler on port 5432."
fi

# -----------------------------------------------------------------------------
# 3b. Host timers; host disk: clean, refuse a low-disk build
# -----------------------------------------------------------------------------
log "Installing the host timers (backup, watchdog, cleanup, forms, application watch)..."
bash "$REPO_ROOT/scripts/install-timers.sh" || warn "Host timers were NOT installed: without them there is no daily backup and no watchdog"

# A host build adds roughly 3 GB; a full disk took the API down once. The
# cleanup only removes old rollback tags and stale build cache (never volumes
# or images in use). DEPLOY_MIN_FREE_GB (default 20) is the floor.
log "Cleaning old rollback image tags and stale build cache..."
bash "$REPO_ROOT/scripts/host-cleanup.sh" --apply || warn "Host cleanup reported an error; continuing to the disk check"
MIN_FREE_GB="${DEPLOY_MIN_FREE_GB:-20}"
[[ "$MIN_FREE_GB" =~ ^[0-9]+$ ]] || die "DEPLOY_MIN_FREE_GB must be a whole number of GB"
FREE_KB=$(df -Pk / | awk 'NR==2 {print $4}')
if (( FREE_KB < MIN_FREE_GB * 1048576 )); then
    die "Only $((FREE_KB / 1048576)) GB free after cleanup (minimum ${MIN_FREE_GB} GB). Free space before building."
fi
ok "$((FREE_KB / 1048576)) GB free (minimum ${MIN_FREE_GB} GB)"

# -----------------------------------------------------------------------------
# 4. Pull/build Docker images
# -----------------------------------------------------------------------------
# Keep the images that run now under a tag; put_back returns to them. They work
# on the migrated database: /ready asks only for the migrations an image knows.
APP_SERVICES=(api worker web)
ROLLBACK_TAG="rollback-$(date -u +%Y%m%d%H%M%S)"
for service in "${APP_SERVICES[@]}"; do
    running=$($COMPOSE ps -q "$service" 2>/dev/null) || running=""
    image=""
    [[ -z "$running" ]] || image=$(docker inspect --format '{{.Image}}' "$running") || image=""
    if [[ -z "$image" ]] || ! docker tag "$image" "mazimi-$service:$ROLLBACK_TAG"; then
        warn "${service} is not running or its image could not be tagged; a failed deploy will have no way back"
        ROLLBACK_TAG=""
        break
    fi
done

log "Building Docker images (this may take a few minutes on first run)..."
$COMPOSE build --parallel

ok "Images built"

# -----------------------------------------------------------------------------
# 5. Start infrastructure and run migrations
# -----------------------------------------------------------------------------
if [[ "$DATABASE_MODE" == "local" ]]; then
    log "Starting local database..."
    $COMPOSE up -d db

    log "Waiting for local database to be healthy..."
    WAIT=0
    MAX_WAIT=60
    until $COMPOSE exec -T db pg_isready -U wello -q; do
        WAIT=$((WAIT + 2))
        if [[ $WAIT -ge $MAX_WAIT ]]; then
            $COMPOSE logs --tail=20 db || true
            die "Database did not become healthy within ${MAX_WAIT}s. Check logs: $COMPOSE logs db"
        fi
        sleep 2
    done
    ok "Local database is ready"
else
    log "Using external database; local PostgreSQL will not be started"
fi

# Counts migration files the database has not applied. Prints nothing and
# fails when the ledger cannot be read (a fresh database, or no connection) or
# no migration file is found, so the caller backs up rather than guessing.
# DATABASE_URL goes in through the environment, not the command line, so the
# password does not show in the host's process list.
pending_migration_count() {
    local applied file version count=0
    local files=("$REPO_ROOT"/infra/migrations/*.sql)
    [[ -f "${files[0]}" ]] || return 1
    applied=$($COMPOSE run --rm -T --no-deps -e DATABASE_URL db-tools sh -c \
        'exec psql --dbname="$DATABASE_URL" -X -A -t -c "SELECT version FROM _sqlx_migrations WHERE success"') \
        || return 1
    for file in "${files[@]}"; do
        version=$(basename "$file")
        version=${version%%_*}
        grep -qx "$version" <<<"$applied" || count=$((count + 1))
    done
    echo "$count"
}

# True when a checksummed backup newer than the given number of hours exists,
# so a silently failing daily timer cannot leave a deploy with no restore point.
recent_backup_exists() {
    local max_age_minutes=$(($1 * 60)) backup
    while IFS= read -r backup; do
        [[ -s "$backup.sha256" ]] && return 0
    done < <(find "${BACKUP_DIR:-$REPO_ROOT/backups}" -maxdepth 1 -type f \
        -name 'wello_*.sql.gz' -mmin "-$max_age_minutes" 2>/dev/null)
    return 1
}

if [[ "${PRE_DEPLOY_BACKUP:-true}" == "true" ]]; then
    # Every backup is a full read of the hosted database, billed as egress.
    # A migration gets its own backup right before it. A deploy without one
    # relies on the daily backup, as long as that backup is recent: code can
    # still change rows, and up to that backup's age of changes is the accepted
    # cost of not reading the whole database on every deploy.
    MAX_AGE_HOURS="${PRE_DEPLOY_BACKUP_MAX_AGE_HOURS:-26}"
    [[ "$MAX_AGE_HOURS" =~ ^[1-9][0-9]*$ ]] || die "PRE_DEPLOY_BACKUP_MAX_AGE_HOURS must be a positive integer"
    if PENDING_MIGRATIONS=$(pending_migration_count) && [[ "$PENDING_MIGRATIONS" == "0" ]] \
        && recent_backup_exists "$MAX_AGE_HOURS"; then
        log "No pending migrations and a backup from the last ${MAX_AGE_HOURS}h exists; skipping the pre-deploy backup"
    else
        log "Creating a pre-deploy database backup (pending migrations: ${PENDING_MIGRATIONS:-unknown})..."
        BACKUP_STATUS=0
        "$REPO_ROOT/scripts/backup.sh" || BACKUP_STATUS=$?
        case "$BACKUP_STATUS" in
            0) ok "Pre-migration backup complete" ;;
            3) warn "Pre-migration backup complete on this host; its off-host copy FAILED (see above)" ;;
            *) die "The pre-migration backup failed" ;;
        esac
    fi
else
    warn "PRE_DEPLOY_BACKUP=false — skipping the pre-migration backup"
fi

log "Running SQLx migrations..."
$COMPOSE run --rm --no-deps api api-migrate
ok "Migrations applied"

# Copies of scripts/agent-usage-export.sh once kept in home directories read
# assistant_runs directly, past AI 비서 학습 동의. The checkout's script (the
# API image's consent-filtered, masked export) is the only one.
for stale in "${HOME:-/root}/agent-usage-export.sh" /root/agent-usage-export.sh /home/*/agent-usage-export.sh; do
    [[ -f "$stale" || -L "$stale" ]] || continue
    if rm -f -- "$stale"; then
        warn "Removed $stale; run $REPO_ROOT/scripts/agent-usage-export.sh instead"
    else
        warn "Could not remove $stale (it bypasses the training consent); remove it by hand"
    fi
done

# -----------------------------------------------------------------------------
# 6. Start all services
# -----------------------------------------------------------------------------
log "Starting all services..."
SERVICES=(api worker web caddy)
if [[ "$DATABASE_MODE" == "local" ]]; then
    SERVICES=(db "${SERVICES[@]}")
fi
rm -f "$REPO_ROOT/backups/.restore-in-progress"
STARTED=true
$COMPOSE up -d "${SERVICES[@]}" || STARTED=false

# -----------------------------------------------------------------------------
# 7. Health check
# -----------------------------------------------------------------------------
log "Running health checks (up to 90s)..."

_wait_healthy() {
    local service="$1"
    local max="${2:-90}"
    local waited=0
    local health=""
    local container_id=""
    container_id=$($COMPOSE ps -q "$service")
    if [[ -z "$container_id" ]]; then
        warn "No container found for ${service}"
        return 1
    fi
    until [[ "$health" == "healthy" ]]; do
        health=$(docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' "$container_id" 2>/dev/null || true)
        if [[ "$health" == "exited" || "$health" == "dead" ]]; then
            warn "${service} stopped before becoming healthy"
            return 1
        fi
        waited=$((waited + 3))
        if [[ $waited -ge $max ]]; then
            warn "Health check timed out for ${service}. Run: $COMPOSE logs ${service}"
            return 1
        fi
        sleep 3
    done
    ok "${service} is healthy"
}

# Ends the deploy, with the previous images running again when there are any.
put_back() {
    [[ -n "$ROLLBACK_TAG" ]] || die "$1. There is no previous version to put back"
    warn "$1. Putting the previous version back (${ROLLBACK_TAG})"
    for service in "${APP_SERVICES[@]}"; do
        docker tag "mazimi-$service:$ROLLBACK_TAG" "mazimi-$service:latest" || die "$1. mazimi-$service:$ROLLBACK_TAG could not be put back"
    done
    $COMPOSE up -d --no-build --no-deps "${APP_SERVICES[@]}" caddy || die "$1. The previous version did not start"
    for service in "${APP_SERVICES[@]}"; do
        _wait_healthy "$service" 120 || die "$1. The previous version is back, but its ${service} is not healthy either"
    done
    die "$1. The previous version runs again. The database keeps the new migrations, so do not deploy an older commit: fix and deploy forward"
}

for service in "${APP_SERVICES[@]}"; do
    if ! _wait_healthy "$service" 120; then
        $COMPOSE logs --tail=100 "$service" || true
        put_back "Deployment aborted because ${service} is not healthy"
    fi
done
[[ "$STARTED" == true ]] || put_back "Deployment aborted because docker compose could not start every service"
ok "All services started"

# Caddy exposes 80/443; check HTTP redirect
if curl -sf --max-time 5 "http://${DOMAIN}/" -o /dev/null -w "%{http_code}" 2>/dev/null | grep -qE "^(200|301|302)$"; then
    ok "Caddy is routing traffic"
else
    warn "Could not reach http://${DOMAIN}/ — DNS may not have propagated yet"
fi

# -----------------------------------------------------------------------------
# 8. Print success message
# -----------------------------------------------------------------------------
echo ""
echo -e "${BOLD}${GREEN}============================================================${NC}"
echo -e "${BOLD}${GREEN}  Mazimi deployed successfully!${NC}"
echo -e "${BOLD}${GREEN}============================================================${NC}"
echo ""
echo -e "  Web app  : ${CYAN}https://${DOMAIN}${NC}"
echo -e "  API      : ${CYAN}https://${DOMAIN}/api${NC}"
echo -e "  Health   : ${CYAN}https://${DOMAIN}/api/health${NC}"
echo ""
echo -e "  Useful commands:"
echo -e "    make logs     — tail all service logs"
echo -e "    make status   — check container health"
echo -e "    make backup   — backup the database"
echo -e "    make restart  — rolling restart"
echo ""
echo -e "  SSL certificate is provisioned automatically by Caddy."
echo -e "  First HTTPS request may take 10-30s while Let's Encrypt issues the cert."
echo ""
