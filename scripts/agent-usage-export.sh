#!/bin/bash
# Agent runs since a time, read on the production host for device-test
# review, one JSON object per line: the masked goal, route,
# plan, cards and the first 300 chars of the reply. Usage:
#   agent-usage-export.sh SINCE_ISO [count]
set -euo pipefail
SINCE=$1; MODE=${2:-rows}
# A fresh salt per export: a user number is the same within one export and
# matches no other export or the account id (privacy policy 제9조).
SALT=$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')
URL=$(grep '^DATABASE_URL=' /opt/mazimi/.env.production | cut -d= -f2-)
if [ "$MODE" = count ]; then
  Q="SELECT count(*) AS runs, count(DISTINCT user_id) AS users FROM assistant_runs WHERE created_at >= '$SINCE'"
else
  Q="SELECT json_build_object(
    'at', r.created_at, 'user', left(md5('$SALT' || r.user_id::text), 8),
    'has_program', r.context_program_id IS NOT NULL, 'selected', cardinality(r.selected_program_ids),
    'goal', (SELECT content FROM assistant_messages m WHERE m.run_id = r.id AND m.role = 'user' LIMIT 1),
    'route', r.planner, 'goal_kind', r.goal_kind, 'model', r.model, 'prompt', r.prompt_version,
    'status', r.status, 'error', r.error_code, 'latency_ms', r.latency_ms, 'plan', r.plan,
    'cards', (SELECT coalesce(json_agg(json_build_object('tool', c.tool_name, 'status', c.status)), '[]')
              FROM assistant_confirmations c WHERE c.run_id = r.id),
    'reply', (SELECT left(content, 300) FROM assistant_messages m WHERE m.run_id = r.id AND m.role = 'assistant'
              ORDER BY created_at DESC LIMIT 1))
  FROM assistant_runs r WHERE r.created_at >= '$SINCE' ORDER BY r.created_at"
fi
sudo docker run --rm -e "URL=$URL" postgres:16-alpine sh -c 'psql "$URL" -At -v ON_ERROR_STOP=1 -c "$0"' "$Q"
