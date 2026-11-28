#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
client=${2:-target/debug/rdocker}
work=$(mktemp -d)
pid=''
export RDOCKER_HOST="unix://$work/engine.sock"
export RDOCKER_DOCKER_CLI="$work/no-docker-cli"
export RDOCKER_TEST_IMAGE=${RDOCKER_TEST_IMAGE:-alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a}

compose() {
    timeout 90 "$client" compose -f "$work/compose.yaml" -p "$@"
}

cleanup() {
    if [ -n "$pid" ]; then
        compose native-first down >/dev/null 2>&1 || true
        compose native-peer down >/dev/null 2>&1 || true
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

printf '%s\n' bind-mount-ready > "$work/message.txt"
printf '%s\n' secret-fixture > "$work/secret.txt"
cat > "$work/compose.yaml" <<'YAML'
services:
  worker:
    image: ${RDOCKER_TEST_IMAGE:?}
    network_mode: none
    environment:
      MESSAGE: native-worker-ready
    volumes:
      - ./message.txt:/message.txt:ro
      - apk-config:/etc/apk:ro
    configs: [app-config]
    secrets:
      - source: app-secret
        target: mounted-secret
    command: [sh, -ec, 'trap "exit 0" TERM; test -s /etc/apk/repositories; cmp /message.txt /app-config; test "$$(cat /run/secrets/mounted-secret)" = secret-fixture; if touch /run/secrets/mounted-secret 2>/dev/null; then exit 1; fi; printf "%s %s\n" "$$MESSAGE" "$$(cat /message.txt)"; while :; do sleep 1; done']
volumes:
  apk-config:
configs:
  app-config:
    file: ./message.txt
secrets:
  app-secret:
    file: ./secret.txt
YAML

"$daemon" --socket "$work/engine.sock" --data-root "$work/state" &
pid=$!
attempts=0
until [ -S "$work/engine.sock" ]; do
    kill -0 "$pid"
    attempts=$((attempts + 1))
    test "$attempts" -lt 50
    sleep 0.1
done

"$client" version --format '{{json .Server}}' | grep -q '"Name":"rdocker"'
compose native-first up -d --build --wait &
first_up=$!
compose native-first up -d --no-build --wait &
second_up=$!
wait "$first_up"
wait "$second_up"
first=$(compose native-first ps --format json)
test "$first" != '[]'
test "$(compose native-first ps -q | wc -l)" -eq 1
compose native-first up -d --no-build --wait
test "$(compose native-first ps --format json)" = "$first"

compose native-peer up -d --no-build --wait
peer=$(compose native-peer ps --format json)
test "$peer" != '[]'
test "$peer" != "$first"

attempts=0
until compose native-first logs worker > "$work/logs" && grep -q 'native-worker-ready bind-mount-ready' "$work/logs"; do
    attempts=$((attempts + 1))
    if [ "$attempts" -ge 50 ]; then
        cat "$work/logs" >&2
        exit 1
    fi
    sleep 0.1
done
compose native-first stop worker
test "$(compose native-first ps --format json)" = '[]'
compose native-first start worker
test "$(compose native-first ps --format json)" = "$first"
compose native-first restart worker
test "$(compose native-first ps --format json)" = "$first"
original=$(compose native-first ps -q worker)
"$client" run -d --name rdocker-conflicting-name --network none "$RDOCKER_TEST_IMAGE" sleep 120 >/dev/null
sed -i '/^  worker:$/a\    container_name: rdocker-conflicting-name' "$work/compose.yaml"
if compose native-first up -d --wait >"$work/conflict-output" 2>&1; then
    printf 'Expected a container name conflict during recreate\n' >&2
    exit 1
fi
test "$(compose native-first ps -q worker)" = "$original"
test "$("$client" inspect --format '{{.Name}}' "$original")" = /native-first-worker-1
"$client" rm -f rdocker-conflicting-name >/dev/null
sed -i '/^    container_name: rdocker-conflicting-name$/d' "$work/compose.yaml"
compose native-first up -d --wait
test "$(compose native-first ps -q worker)" = "$original"
compose native-first down --volumes
test "$(compose native-first ps --all --format json)" = '[]'
test "$(compose native-peer ps --format json)" = "$peer"
compose native-peer down --volumes
test "$(compose native-peer ps --all --format json)" = '[]'
printf 'Native Compose lifecycle, idempotence and project isolation OK\n'
