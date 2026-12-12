#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
state="${STATE_DIRECTORY:-/var/lib/mazimi-application-watch}"
mkdir -p "$state"
exec 9>"$state/lock"
flock -n 9
tmp="$(mktemp "$state/inventory.XXXXXXXX")"
trap 'rm -f "$tmp"' EXIT
# Use the same db-tools service as deploy.sh. No secret in argv on the host.
docker compose --env-file .env.production -f compose.yml run --rm --no-deps -T -e DATABASE_URL \
  -e 'PGOPTIONS=-c default_transaction_read_only=on -c statement_timeout=65000 -c timezone=Asia/Seoul' \
  db-tools sh -c 'exec psql --dbname="$DATABASE_URL" -X -qAt -v ON_ERROR_STOP=1' \
  < scripts/ai/application_watch.sql > "$tmp"
python3 -B scripts/ai/application_watch.py "$state" < "$tmp"
