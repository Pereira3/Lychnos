#!/usr/bin/env bash
# "docker compose" wrapper: always uses app/docker and the per-PC settings in data/.env.
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT/app/docker" || exit 1
set -a; [ -f "$ROOT/data/.env" ] && . "$ROOT/data/.env"; set +a
exec docker compose "$@"
