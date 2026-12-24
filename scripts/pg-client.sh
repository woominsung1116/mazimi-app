#!/bin/bash
# Sourced by deploy.sh, backup.sh and restore.sh, after the settings. Runs a
# PostgreSQL client in the db-tools container against DATABASE_URL. The password
# goes in through the environment: arguments show in the host's process list.

# postgres://user:password@host:port/name?options, in two parts.
if [[ "$DATABASE_URL" =~ ^([a-z]+://[^:/@]+):([^/]*)@(.*)$ ]]; then
    PG_TARGET="${BASH_REMATCH[1]}@${BASH_REMATCH[3]}"
    PG_SECRET="${BASH_REMATCH[2]//\\/\\\\}"
    printf -v PG_SECRET '%b' "${PG_SECRET//%/\\x}" # %40 is @
else
    PG_TARGET="$DATABASE_URL"
    PG_SECRET=""
fi

# pg_client <psql|pg_dump> [argument...]
pg_client() {
    local tool="$1"
    shift
    if [[ -n "$PG_SECRET" ]]; then
        PGPASSWORD="$PG_SECRET" $COMPOSE run --rm -T --no-deps -e PGPASSWORD db-tools "$tool" --dbname="$PG_TARGET" "$@"
    else
        $COMPOSE run --rm -T --no-deps db-tools "$tool" --dbname="$PG_TARGET" "$@"
    fi
}
