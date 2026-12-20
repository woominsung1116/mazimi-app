#!/bin/sh
set -eu
umask 077
mkdir -p "$CODEX_HOME"
cp /srv/config.toml "$CODEX_HOME/config.toml"
exec "$@"
