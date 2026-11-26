#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
client=${2:-target/debug/rdocker}
directory=$(mktemp -d)
pid=''
export RDOCKER_HOST="unix://$directory/engine.sock"

cleanup() {
    if [ -n "$pid" ]; then
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$directory"
}
trap cleanup EXIT

start() {
    "$daemon" --socket "$directory/engine.sock" --data-root "$directory/state" &
    pid=$!
    attempts=0
    until [ -S "$directory/engine.sock" ]; do
        kill -0 "$pid"
        attempts=$((attempts + 1))
        test "$attempts" -lt 50
        sleep 0.1
    done
    test "$(stat -c '%a' "$directory/engine.sock")" = 600
}

stop() {
    kill -TERM "$pid"
    wait "$pid"
    pid=''
    test ! -e "$directory/engine.sock"
}

start
test "$("$client" version --format '{{.Server.Platform.Name}}')" = rdocker
test "$("$client" info --format '{{.OSType}}')" = linux
engine_id=$("$client" info --format '{{.ID}}')
test -n "$engine_id"
if [ -n "${RDOCKER_TEST_IMAGE:-}" ]; then
    "$client" pull "$RDOCKER_TEST_IMAGE"
    test "$("$client" image inspect "$RDOCKER_TEST_IMAGE" --format '{{.Os}}')" = linux
fi
stop
start
test "$engine_id" = "$("$client" info --format '{{.ID}}')"
if [ -n "${RDOCKER_TEST_IMAGE:-}" ]; then
    test "$("$client" image inspect "$RDOCKER_TEST_IMAGE" --format '{{.Os}}')" = linux
    "$client" image ls --all --digests --format '{{.Digest}}' | grep -F -- "${RDOCKER_TEST_IMAGE#*@}"
    "$client" tag "$RDOCKER_TEST_IMAGE" rdocker-fixture:verify
    test "$("$client" image inspect rdocker-fixture:verify --format '{{.Id}}')" = \
        "$("$client" image inspect "$RDOCKER_TEST_IMAGE" --format '{{.Id}}')"
    "$client" rmi rdocker-fixture:verify
    "$client" image inspect "$RDOCKER_TEST_IMAGE" --format '{{.Id}}' >/dev/null
fi
stop
printf 'Unix socket, API negotiation and persistent engine ID OK\n'
