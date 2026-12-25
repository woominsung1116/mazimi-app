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
die()  { FAILED="$*"; echo -e "${RED}[error]${NC} $*" >&2; exit 1; }

# -----------------------------------------------------------------------------
# 1. Check prerequisites
# -----------------------------------------------------------------------------
log "Checking prerequisites..."

command -v docker >/dev/null 2>&1 || die "Docker is not installed. See https://docs.docker.com/engine/install/"
docker compose version >/dev/null 2>&1 || die "Docker Compose v2 plugin not found. Run: apt install docker-compose-plugin"
command -v openssl >/dev/null 2>&1 || die "openssl is required for secret generation."

command -v curl >/dev/null 2>&1 || die "curl is required to check the proxy."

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

# Other projects on this host once added their sites to this file by hand. A
# deploy, or the next pull, must not be what removes them.
EDITED=$(git -c safe.directory="$REPO_ROOT" -C "$REPO_ROOT" status --porcelain -- infra/caddy/Caddyfile 2>/dev/null) || EDITED=""
[[ -z "$EDITED" ]] || die "infra/caddy/Caddyfile was edited on this host. Nothing was changed. Move the added sites to infra/caddy/host/ first (docs/oracle-runbook.md, section 4); do not discard the edit"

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

# shellcheck source=scripts/compose-files.sh
source "$REPO_ROOT/scripts/compose-files.sh"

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

# shellcheck source=scripts/pg-client.sh
source "$REPO_ROOT/scripts/pg-client.sh"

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
APP_SERVICES=(api worker web)
CANDIDATE="$COMPOSE -f $REPO_ROOT/infra/docker/compose.candidate.yml"
ROLLBACK_TAG="rollback-$(date -u +%Y%m%d%H%M%S)"
PREVIOUS=" "          # the services with an image to go back to
SWITCHED=false        # true while the new version is started but not proven
PROXY_KEEP=--no-recreate # until the deploy itself replaces the proxy
FAILED=""

# The containers of a service, stopped ones too, without one-off containers
# (docker compose run), which carry the service's name.
containers() {
    docker ps -aq --filter label=com.docker.compose.project=mazimi \
        --filter label=com.docker.compose.oneoff=False --filter "label=com.docker.compose.service=$1"
}

# Compose replaces a container by a twin named <id>_mazimi-<service>-1, which
# gets the right name once the old one is gone. An `up` that was interrupted
# leaves both, and the next one fails on the name. The twin never ran.
remove_twins() {
    local service id ids
    for service in "$@"; do
        ids=$(containers "$service") || continue
        [[ "$ids" == *$'\n'* ]] || continue
        for id in $ids; do
            [[ "$(docker inspect --format '{{.Name}}' "$id" 2>/dev/null)" != *_mazimi-"$service"-1 ]] || docker rm -f "$id" >/dev/null
        done
    done
}

# `up` in the background: an interrupted compose (5.3) can hang for good, and
# bash runs its traps only once a command in the foreground has ended.
UP_PID=""
start() {
    local status=0
    $COMPOSE up -d "$@" </dev/null &
    UP_PID=$!
    wait "$UP_PID" || status=$?
    UP_PID=""
    return "$status"
}
# Killed, not asked: what it leaves half done, put_back clears up.
stop_start() {
    [[ -n "$UP_PID" ]] || return 0
    # Compose is a child of the docker command.
    kill -KILL $(pgrep -P "$UP_PID") "$UP_PID" 2>/dev/null
    wait "$UP_PID" 2>/dev/null
    sleep 1 # Docker may still answer its last request
}

# The image to go back to: the one that runs and is healthy; else the last one
# that was (`last-good`); else, before the first `last-good`, that of a stopped
# container. Never `latest`, and never one that runs but is not healthy: their
# migrations or the images themselves may not work.
previous_image() {
    local service="$1" ids id state good stopped=""
    ids=$(containers "$service") || return 2
    for id in $ids; do
        state=$(docker inspect --format '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{end}}' "$id") || continue
        case "$state" in
            "running healthy") docker inspect --format '{{.Image}}' "$id"; return ;;
            exited*) stopped="$id" ;;
        esac
    done
    good=$(docker image inspect --format '{{.Id}}' "mazimi-$service:last-good" 2>/dev/null) && { echo "$good"; return; }
    [[ -z "$stopped" ]] || { docker inspect --format '{{.Image}}' "$stopped"; return; }
    [[ -z "$ids" ]] || return 1
}

for service in "${APP_SERVICES[@]}"; do
    status=0
    image=$(previous_image "$service") || status=$?
    [[ $status -ne 2 ]] || die "The containers of ${service} could not be listed"
    if [[ -n "$image" ]]; then
        docker tag "$image" "mazimi-$service:$ROLLBACK_TAG" && docker tag "$image" "mazimi-$service:last-good" \
            || die "The present ${service} image could not be tagged"
        PREVIOUS+="$service "
    elif [[ $status -eq 0 ]]; then
        log "${service} has no container yet: a first deploy"
    elif [[ "$service" == worker || "${DEPLOY_WITHOUT_ROLLBACK:-false}" == true ]]; then
        warn "${service} has no version that is known to work; a failed deploy cannot go back for it"
    else
        die "${service} runs but is not healthy, and no earlier version is known to work, so a failed deploy could not go back. To deploy anyway: DEPLOY_WITHOUT_ROLLBACK=true ./scripts/deploy.sh"
    fi
done

DEPLOY_MARK="$REPO_ROOT/backups/.deploy-running" # the watchdog waits meanwhile
mkdir -p "$REPO_ROOT/backups"

# Every way out leads here. Until the switch nothing that runs has changed.
# After it, a deploy that did not succeed puts the previous version back,
# whether a check failed, a command failed, or somebody pressed Ctrl+C or lost
# the connection.
on_exit() {
    local status=$?
    trap '' INT TERM HUP PIPE
    trap - EXIT
    set +e
    # The terminal may be gone.
    { echo; } 2>/dev/null || exec >>"$REPO_ROOT/backups/deploy-rollback.log" 2>&1
    [[ "$SWITCHED" != true ]] || status=1
    stop_start
    # Docker obeys Ctrl+C even where this script ignores it. A second Ctrl+C
    # would stop the rollback halfway, with no service running. So the rest runs
    # as a background job, in a process group the terminal does not signal.
    trap '' TTIN TTOU
    set -m
    {
        [[ "$SWITCHED" != true ]] || put_back "${FAILED:-The deploy was interrupted}"
        for service in "${APP_SERVICES[@]}"; do
            docker image rm "mazimi-$service:candidate" >/dev/null 2>&1
        done
        [[ "${NETWORKS_KEPT:-false}" != true ]] || rm -f "$NETWORKS_FILE"
        rm -f "$DEPLOY_MARK"
    } </dev/null &
    wait $!
    exit "$status"
}
trap on_exit EXIT
trap 'exit 130' INT TERM HUP PIPE

# Before the build: the proxy would refuse this file only at its next start.
log "Checking the proxy configuration..."
$COMPOSE run --rm -T --no-deps caddy caddy validate --config /etc/caddy/Caddyfile \
    || die "infra/caddy/Caddyfile or a file in infra/caddy/host/ is not valid. Nothing was changed"

# Every site the proxy serves now must be in the new configuration too, those
# of other projects included.
site_names() { { grep -o '"host":\[[^]]*\]' || true; } | cut -d: -f2- | tr -d '[]"' | tr ',' '\n' | sort -u; }
if SERVED=$($COMPOSE exec -T caddy wget -qO- http://127.0.0.1:2019/config/ 2>/dev/null); then
    CONFIGURED=$($COMPOSE run --rm -T --no-deps caddy caddy adapt --config /etc/caddy/Caddyfile) \
        || die "The proxy configuration could not be read. Nothing was changed"
    LOST=$(comm -23 <(site_names <<<"$SERVED") <(site_names <<<"$CONFIGURED") | tr '\n' ' ')
    if [[ -n "$LOST" && "${DEPLOY_DROP_SITES:-false}" != true ]]; then
        die "The proxy serves sites that the new configuration does not have: ${LOST}. Nothing was changed. Put them in infra/caddy/host/ (docs/oracle-runbook.md, section 4). If they are meant to go: DEPLOY_DROP_SITES=true ./scripts/deploy.sh"
    fi
else
    warn "The proxy does not run, so its present sites could not be compared with the new configuration"
fi

# A new container joins only the networks its compose files name. The proxy also
# has one that was connected by hand (tools/team-qa/deploy.md). Web gets the same
# one from compose.team.yml, so after `up` it is there and nothing is done.
# Prints "<service> <network>" lines.
service_networks() {
    local service ids id
    for service in "${APP_SERVICES[@]}" caddy; do
        ids=$(containers "$service") || return 1
        for id in $ids; do
            docker inspect --format '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' "$id" \
                | sed -n "s/^\(..*\)/$service \1/p" || return 1
        done
    done
}
NETWORKS=$(service_networks) || die "The networks of the running services could not be read"
# On disk from the switch until every network is back: a deploy that is killed
# or cut off by a reboot leaves the list to the next one.
NETWORKS_FILE="$REPO_ROOT/backups/.service-networks"
[[ ! -f "$NETWORKS_FILE" ]] || NETWORKS=$(printf '%s\n' "$NETWORKS" | sort -u - "$NETWORKS_FILE")
NETWORKS_KEPT=false
keep_networks() {
    local service network id present
    NETWORKS_KEPT=false
    present=$(service_networks) || { warn "The networks of the services could not be checked"; return 0; }
    NETWORKS_KEPT=true
    while read -r service network; do
        [[ -n "$network" ]] && ! grep -qxF "$service $network" <<<"$present" || continue
        # The project's own networks are the compose files' business: one that is
        # missing now was switched off.
        [[ "$(docker network inspect --format '{{index .Labels "com.docker.compose.project"}}' "$network" 2>/dev/null)" != mazimi ]] || continue
        for id in $(containers "$service"); do
            if docker network connect "$network" "$id"; then
                log "${service} joined the network ${network} again. If it is meant to go: docker network disconnect ${network} ${id}"
            else
                NETWORKS_KEPT=false
                warn "${service} could not join the network ${network}; what is reached over it may not answer. The next deploy tries again. If it is meant to go, delete its line in ${NETWORKS_FILE}"
            fi
        done
    done <<<"$NETWORKS"
}

log "Building Docker images (this may take a few minutes on first run)..."
$CANDIDATE build --parallel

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
pending_migration_count() {
    local applied file version count=0
    local files=("$REPO_ROOT"/infra/migrations/*.sql)
    [[ -f "${files[0]}" ]] || return 1
    applied=$(pg_client psql -X -A -t -c "SELECT version FROM _sqlx_migrations WHERE success") || return 1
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
$CANDIDATE run --rm --no-deps api api-migrate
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
SERVICES=(api worker web)
if [[ "$DATABASE_MODE" == "local" ]]; then
    SERVICES=(db "${SERVICES[@]}")
fi
rm -f "$REPO_ROOT/backups/.restore-in-progress"

# Healthy: the container's own check says so.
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

# The proxy answers on this host (a redirect to https is an answer).
_wait_proxy() {
    local waited=0
    until curl -sf --max-time 5 -o /dev/null --resolve "${DOMAIN}:80:127.0.0.1" "http://${DOMAIN}/"; do
        waited=$((waited + 3))
        if [[ $waited -ge 60 ]]; then
            warn "The proxy (caddy) does not answer. Run: $COMPOSE logs caddy"
            return 1
        fi
        sleep 3
    done
    ok "The proxy answers"
}

# put_back <reason>: the previous images run again. A service without one
# keeps the new version, which fits the migrated database. The previous images
# fit it too: /ready asks only for the migrations an image knows.
put_back() {
    local service back="" sick=""
    if [[ "$PREVIOUS" != *" api "* || "$PREVIOUS" != *" web "* ]]; then
        echo -e "${RED}[error]${NC} $1. There is no previous version to put back" >&2
        keep_networks
        return
    fi
    warn "$1. Putting the previous version back (${ROLLBACK_TAG})"
    for service in "${APP_SERVICES[@]}"; do
        if [[ "$PREVIOUS" != *" $service "* ]]; then
            warn "${service} has no previous version and stays on the new one"
        elif docker tag "mazimi-$service:$ROLLBACK_TAG" "mazimi-$service:latest"; then
            back+=" $service"
        else
            sick+=" $service"
        fi
    done
    remove_twins "${APP_SERVICES[@]}" caddy
    # Recreated in any case: an interrupted `up` may have told Docker to stop a
    # container that still runs and has the right image, and it stops later.
    # shellcheck disable=SC2086 # a list of service names
    $COMPOSE up -d --no-build --no-deps --force-recreate $back || sick+=" (docker compose up failed)"
    # The proxy serves other projects too, so it is left alone if it was so far.
    $COMPOSE up -d --no-deps "$PROXY_KEEP" caddy || sick+=" caddy"
    keep_networks
    for service in $back; do
        _wait_healthy "$service" 120 || sick+=" $service"
    done
    _wait_proxy || sick+=" caddy"
    if [[ -n "$sick" ]]; then
        echo -e "${RED}[error]${NC} $1. The previous version was put back but is not healthy either:$sick" >&2
    else
        echo -e "${RED}[error]${NC} $1. The previous version runs again. The database keeps the new migrations, so do not deploy an older commit: fix and deploy forward" >&2
    fi
}

printf '%s\n' "$NETWORKS" >"$NETWORKS_FILE"
touch "$DEPLOY_MARK"
SWITCHED=true
for service in "${APP_SERVICES[@]}"; do
    docker tag "mazimi-$service:candidate" "mazimi-$service:latest" || die "The new ${service} image could not be tagged"
done
STARTED=true
remove_twins "${APP_SERVICES[@]}" caddy
start "${SERVICES[@]}" || STARTED=false
keep_networks

log "Running health checks (up to 120s for each service)..."
for service in "${APP_SERVICES[@]}"; do
    if ! _wait_healthy "$service" 120; then
        $COMPOSE logs --tail=100 "$service" || true
        die "Deployment aborted because ${service} is not healthy"
    fi
done
[[ "$STARTED" == true ]] || die "Deployment aborted because docker compose could not start every service"
# The proxy comes last and alone. In one `up` with the others, compose removes
# it first and starts it only when api and web are healthy, and every site on
# this host, those of other projects too, is away meanwhile.
PROXY_KEEP=--force-recreate
start --no-deps caddy || die "Deployment aborted because the proxy did not start"
keep_networks
_wait_proxy || die "Deployment aborted because the proxy does not answer"
# A changed Caddyfile does not recreate the container.
$COMPOSE exec -T caddy caddy reload --config /etc/caddy/Caddyfile || die "Deployment aborted because the proxy refused its configuration"
_wait_proxy || die "Deployment aborted because the proxy does not answer with its new configuration"
SWITCHED=false
for service in "${APP_SERVICES[@]}"; do
    docker tag "mazimi-$service:latest" "mazimi-$service:last-good" || warn "${service} could not be tagged as the last good version"
done
ok "All services started"

if curl -sf --max-time 10 "https://${DOMAIN}/api/ready" -o /dev/null; then
    ok "https://${DOMAIN} answers"
else
    warn "Could not reach https://${DOMAIN}/api/ready: the DNS entry or the certificate may not be ready yet"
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
