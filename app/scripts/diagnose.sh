#!/usr/bin/env bash
# Collects diagnostics into data/diagnose.txt (runs inside the distro).
out=data/diagnose.txt
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$ROOT"
dc() { bash "$ROOT/app/scripts/dc.sh" "$@"; }
{
  echo "=== date";            date
  echo; echo "=== .env";       cat data/.env
  echo; echo "=== models.ini"; cat data/models.ini
  echo; echo "=== memory";     free -h
  echo; echo "=== disk";       df -h / | tail -n 1
  echo; echo "=== containers"; dc ps -a
  echo; echo "=== container stats"; docker stats --no-stream --format 'table {{.Name}}\t{{.CPUPerc}}\t{{.MemUsage}}'
  echo; echo "=== model cache"; dc exec -T llama sh -c 'ls -la /models; du -sh /models' 2>&1
  echo; echo "=== llama /models"; curl -s -m 10 http://localhost:8081/models; echo
  echo; echo "=== test request (60s max)"
  model=$(sed -n 's/^\[\([^*][^]]*\)\]$/\1/p' data/models.ini | head -n 1)
  echo "model: $model"
  curl -s -m 60 http://localhost:8081/v1/chat/completions -H 'Content-Type: application/json' \
    -d "{\"model\":\"$model\",\"messages\":[{\"role\":\"user\",\"content\":\"Say hi\"}],\"max_tokens\":20}"
  echo " (curl exit: $?)"
  echo; echo "=== internet from WSL"
  for u in https://huggingface.co https://cdn-lfs.huggingface.co https://ghcr.io; do
    printf '%s -> ' "$u"; curl -s -o /dev/null -m 15 -w '%{http_code}\n' "$u" || echo "FAILED"
  done
  echo; echo "=== llama logs (last 200)"; dc logs --no-color --tail 200 llama
  echo; echo "=== webui logs (last 60)";  dc logs --no-color --tail 60 webui
} > "$out" 2>&1
echo "Saved $out"
