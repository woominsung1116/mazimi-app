#!/bin/bash
# Consented assistant runs since a time, for review and retraining, one masked
# JSON object per line (the goal, route, plan, cards and the first 300 chars
# of the reply). Run on the production host from the checkout:
#   scripts/agent-usage-export.sh SINCE [count]
# SINCE is an RFC 3339 time or a date (00:00 KST). The work is the API
# image's agent-usage-export (crates/api/src/training_export.rs): it reads
# only assistant_training_runs (AI 비서 학습 동의 granted on the current
# text, runs from the grant on; migration 20261209900001), masks every text
# as the stored goal is masked, never prints a profile change's value, and
# salts the account number per export. `count` also reports all runs, as a
# number only. scripts/deploy.sh removes old home-directory copies of this
# script, which read assistant_runs directly.
set -euo pipefail
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[[ $# -ge 1 && $# -le 2 ]] || { echo "usage: $0 SINCE [count]" >&2; exit 2; }
# DATABASE_URL reaches the container from .env.production, not the command line.
exec sudo docker compose --env-file "$REPO_ROOT/.env.production" -f "$REPO_ROOT/compose.yml" \
  run --rm --no-deps -T api agent-usage-export "$@"
