#!/bin/sh
# Every five minutes (mazimi-watchdog.timer): restart a service that is stopped
# or unhealthy, tell somebody about it, and tell the outside heartbeat service
# (OPS_HOST_HEARTBEAT_URL) that this host is well. A host or service that is not
# well sends nothing, and the outside service raises the alarm.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
marks="${STATE_DIRECTORY:-/var/lib/mazimi-watchdog}"
mkdir -p "$marks"
notify() { /bin/bash "$here/ops-notify.sh" "$@" || echo "ops-notify $1 failed" >&2; }

# restore.sh keeps the services stopped while it replaces the data.
if [ -e "$here/../backups/.restore-in-progress" ]; then
  echo "a restore is in progress or has failed; services are left as they are"
  exit 0
fi

well=true
# Recovery is scoped to this Compose project; existing Oracle workloads are untouched.
for service in api worker web caddy; do
  # Without one-off containers (docker compose run), which carry the service's name.
  ids=$(docker ps -aq --filter label=com.docker.compose.project=mazimi --filter label=com.docker.compose.service="$service" --filter label=com.docker.compose.oneoff=False)
  [ -n "$ids" ] || { echo "$service has no container"; well=false; }
  for id in $ids; do
    state=$(docker inspect --format '{{.State.Status}} {{if .State.Health}}{{.State.Health.Status}}{{end}}' "$id")
    told=
    case "$state" in
      "running healthy"|"running ")
        # Quiet for an hour: over. Sooner, a flapping service would mail each time.
        if [ -n "$(find "$marks/$service" -mmin +60 2>/dev/null)" ]; then
          rm -f "$marks/$service"
          notify close "restart-$service"
        fi
        continue ;;
      *unhealthy*|exited*|dead*)
        if docker restart "$id" >/dev/null; then
          told="$service 서비스가 멈췄거나 응답하지 않아 자동으로 다시 시작했습니다."
        else
          told="$service 서비스가 멈췄고 자동으로 다시 시작하지 못했습니다."
        fi ;;
      restarting*) told="$service 서비스가 켜지지 못하고 계속 다시 시작하고 있습니다." ;;
    esac
    well=false
    [ -n "$told" ] || continue
    echo "$service was '$state'"
    touch "$marks/$service"
    notify open "restart-$service" error "$told"
  done
done

if [ "$well" = true ]; then notify ping; fi
