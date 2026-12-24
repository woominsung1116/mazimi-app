#!/bin/sh
# Entry point of the local `db` service (compose.yml, compose.dev.yml).
# PostgreSQL does not open a volume made by another major version. Without this
# the container only restarts for ever; it says here what is wrong, and changes
# nothing in the volume.
set -eu
made_by=$(cat "$PGDATA/PG_VERSION" 2>/dev/null || true)
if [ -n "$made_by" ] && [ "$made_by" != "$PG_MAJOR" ]; then
  cat >&2 <<TEXT
This database volume was made by PostgreSQL $made_by; this image is PostgreSQL $PG_MAJOR.
Nothing was changed and the data is still there.
  - To go on as before:  LOCAL_POSTGRES_IMAGE=postgres:$made_by-alpine docker compose up -d db
  - To move the data to $PG_MAJOR: docs/deployment-guide.md, "로컬 DB를 PostgreSQL 17로 옮기기"
TEXT
  exit 1
fi
exec docker-entrypoint.sh "$@"
