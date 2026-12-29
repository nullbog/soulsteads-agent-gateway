#!/usr/bin/env bash
# Verify Compose readiness and both UI modes without external workload traffic.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
image=${1:-localhost/soulsteads-agent-gateway:poc}
docker image inspect "$image" >/dev/null
project="gateway-ui-smoke-$(openssl rand -hex 6)"
overlay=$(mktemp)
export GATEWAY_IMAGE="$image"
export GATEWAY_ADMIN_KEY="$(openssl rand -hex 32)"
compose=(docker compose --project-name "$project" -f compose.yaml -f "$overlay")
cleanup() {
  local result=$?
  trap - EXIT
  "${compose[@]}" down --remove-orphans >/dev/null 2>&1 || result=1
  rm -f "$overlay"
  exit "$result"
}
trap cleanup EXIT
check() {
  local enabled=$1 expected=$2
  printf 'services:\n  gateway:\n    environment:\n      SOULSTEADS_WEB_UI: "%s"\n' "$enabled" > "$overlay"
  "${compose[@]}" up --no-build --force-recreate --detach --wait --wait-timeout 60 gateway >/dev/null
  "${compose[@]}" exec -T gateway sh -ec '
    test "$(id -u)" = 65534
    test "$(curl -sS --max-time 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:8081/console)" = "$1"
    test "$(curl -sS --max-time 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:8081/console/app.js)" = "$1"
    test "$(curl -sS --max-time 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:8081/v1/console/inventory)" = 401
    printf "Authorization: Bearer %s\n" "$GATEWAY_ADMIN_KEY" | curl -fsS --max-time 5 -H @- http://127.0.0.1:8081/v1/console/inventory >/dev/null
  ' gateway-check "$expected"
}
check true 200
check false 404
printf 'Compose health, non-root execution and both UI modes passed.\n'
