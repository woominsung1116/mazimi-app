#!/bin/bash
# Sourced by deploy.sh and restore.sh, after the settings: adds to COMPOSE the
# files this host needs besides compose.yml. Whoever starts services without
# them recreates the containers without those networks.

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
