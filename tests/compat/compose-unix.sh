#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/bayd}
client=${2:-target/debug/bay}
work=$(mktemp -d)
pid=''
export BAY_HOST="unix://$work/engine.sock"
export BAY_TEST_IMAGE=${BAY_TEST_IMAGE:-alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a}

compose() {
    timeout 40 "$client" compose --progress plain -f "$work/compose.yaml" -p "$@"
}

cleanup() {
    if [ -n "$pid" ]; then
        for id in $(timeout 8 "$client" ps -aq || true); do
            timeout 8 "$client" rm -f "$id" >/dev/null 2>&1 || true
        done
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

cat > "$work/compose.yaml" <<'YAML'
services:
  worker:
    image: ${BAY_TEST_IMAGE:?}
    network_mode: none
    command: [sh, -c, 'echo compose-worker-ready; exec sleep 300']
  sidecar:
    image: ${BAY_TEST_IMAGE:?}
    network_mode: none
    command: [sh, -c, 'echo compose-sidecar-ready; exec sleep 300']
YAML

"$client" compose version
"$daemon" --socket "$work/engine.sock" --data-root "$work/state" &
pid=$!
attempts=0
until [ -S "$work/engine.sock" ]; do
    kill -0 "$pid"
    attempts=$((attempts + 1))
    test "$attempts" -lt 50
    sleep 0.1
done

compose bay-main up -d --no-build --wait --wait-timeout 15
worker=$(compose bay-main ps -q worker)
sidecar=$(compose bay-main ps -q sidecar)
test -n "$worker"
test -n "$sidecar"
test "$worker" != "$sidecar"
compose bay-peer up -d --no-build worker
peer=$(compose bay-peer ps -q worker)
test -n "$peer"
test "$worker" != "$peer"

compose bay-main up -d --no-build
test "$(compose bay-main ps -q worker)" = "$worker"
test "$(compose bay-main ps -q sidecar)" = "$sidecar"
compose bay-main logs --no-color worker > "$work/logs"
grep -q compose-worker-ready "$work/logs"
if grep -q compose-sidecar-ready "$work/logs"; then
    printf 'Found sidecar output in worker logs\n' >&2
    exit 1
fi

compose bay-main stop -t 0 worker
test -z "$(compose bay-main ps -q worker)"
test "$(compose bay-main ps -q sidecar)" = "$sidecar"
compose bay-main start worker
test "$(compose bay-main ps -q worker)" = "$worker"
compose bay-main restart -t 0 worker
test "$(compose bay-main ps -q worker)" = "$worker"
compose bay-main up -d --no-build --no-deps --force-recreate --timeout 0 worker
replacement=$(compose bay-main ps -q worker)
test -n "$replacement"
test "$replacement" != "$worker"
test "$("$client" inspect --format '{{.Name}}' "$replacement")" = /bay-main-worker-1
test "$(compose bay-main ps -q sidecar)" = "$sidecar"
compose bay-main down -t 0
test -z "$(compose bay-main ps -aq)"
test "$(compose bay-peer ps -q worker)" = "$peer"
compose bay-peer down -t 0
test -z "$("$client" ps -aq)"
printf 'Compose lifecycle, service selection, and project isolation OK\n'
