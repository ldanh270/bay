#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
client=${2:-target/debug/rdocker}
fixture=$(cd -- "$(dirname -- "$0")/compose" && pwd)
work=$(mktemp -d)
pid=''
export RDOCKER_HOST="unix://$work/engine.sock"
export RDOCKER_DOCKER_CLI="$work/missing-docker"
export RDOCKER_FIXTURE_GREETING=native-stack-ready

project() {
    timeout 90 "$client" compose --file "$fixture/compose.yaml" --project-name native-stack "$@"
}

build_project() {
    timeout 90 "$client" compose --file "$fixture/build.yaml" --project-name native-build "$@"
}

cleanup() {
    if [ -n "$pid" ]; then
        project down -t 1 --volumes >/dev/null 2>&1 || true
        build_project down -t 1 >/dev/null 2>&1 || true
        if [ -f "$work/attached.yaml" ]; then
            timeout 15 "$client" compose -p native-attached -f "$work/attached.yaml" down -t 1 >/dev/null 2>&1 || true
        fi
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

"$daemon" --socket "$work/engine.sock" --data-root "$work/state" &
pid=$!
attempts=0
until [ -S "$work/engine.sock" ]; do
    kill -0 "$pid"
    attempts=$((attempts + 1))
    test "$attempts" -lt 50
    sleep 0.1
done

project up -d --wait --wait-timeout 20
test "$(project ps -q | wc -l)" -eq 2
project ps --format json | grep -q '"Health":"healthy"'
test "$(project exec -T probe wget -qO- http://server:8080/)" = bridge-ready
project logs probe | grep -q native-stack-ready
project down -t 1 --volumes
test -z "$(project ps -aq)"

build_project up -d --build --wait --wait-timeout 20
test "$(build_project exec -T artifact cat /proof)" = rdocker-built
build_project logs artifact | grep -q native-stack-ready
build_project down -t 1
test -z "$(build_project ps -aq)"
printf '%s\n' 'Native Compose bridge, health, volume, exec and Dockerfile workflow OK'

unset RDOCKER_FIXTURE_GREETING
python3 "$fixture/../smoke.py" --client "$client" --level build

cat > "$work/attached.yaml" <<'YAML'
services:
  sample:
    image: alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a
    network_mode: none
    command: [sh, -c, 'echo attached-result; exit 7']
YAML
status=0
output=$(timeout 15 "$client" compose -p native-attached -f "$work/attached.yaml" up --exit-code-from sample) || status=$?
test "$status" -eq 7
test "$output" = attached-result
printf '%s\n' 'Native Compose attached output and exit code OK'
