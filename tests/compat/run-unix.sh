#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
client=${2:-target/debug/rdocker}
image=${RDOCKER_TEST_IMAGE:?set an OCI image reference pinned by digest}
directory=$(mktemp -d)
pid=''
active_id=''
export RDOCKER_HOST="unix://$directory/engine.sock"

cleanup() {
    if [ -n "$pid" ]; then
        if [ -n "$active_id" ]; then
            timeout 8 "$client" rm -f "$active_id" >/dev/null 2>&1 || true
        fi
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$directory"
}
trap cleanup EXIT

check_removed() {
    test -z "$("$client" ps -a --format '{{.Names}}')"
    test -z "$(ls -A "$directory/state/containers")"
    if [ -n "$(ls -A "$directory/state/oci")" ]; then
        printf 'Runtime left OCI state after auto-removal\n' >&2
        return 1
    fi
}

start_daemon() {
    "$daemon" --socket "$directory/engine.sock" --data-root "$directory/state" &
    pid=$!
    attempts=0
    until [ -S "$directory/engine.sock" ]; do
        kill -0 "$pid"
        attempts=$((attempts + 1))
        test "$attempts" -lt 50
        sleep 0.1
    done
}

start_daemon

"$client" pull "$image"
status=0
timeout 25 "$client" run --name probe-run --rm --pull=never --network=none --read-only \
    --cap-drop=ALL "$image" sh -c 'printf "pid=%s\n" "$$"; printf "diagnostic\n" >&2; exit 7' \
    > "$directory/stdout" 2> "$directory/stderr" || status=$?
if [ "${RDOCKER_TEST_START_FAILURE:-0}" = 1 ]; then
    cat "$directory/stderr" >&2
    test "$status" = 125
    grep -E 'OCI runtime did not start|unable to start container monitor|No such file' "$directory/stderr" >/dev/null
    check_removed
    printf 'Runtime startup failure reached Docker CLI and auto-removal completed\n'
    exit 0
fi
if [ "$status" != 7 ]; then
    cat "$directory/stderr" >&2
    printf 'Expected exit code 7, got %s\n' "$status" >&2
    exit 1
fi
test "$(cat "$directory/stdout")" = 'pid=1'
test "$(cat "$directory/stderr")" = 'diagnostic'
check_removed
printf 'Run wait, stdout, stderr, and auto-removal OK\n'

if [ "${RDOCKER_TEST_BIND:-0}" = 1 ]; then
    mkdir "$directory/bind"
    printf 'bind ready\n' > "$directory/bind/proof"
    actual=$(timeout 25 "$client" run --rm --pull=never --network=none --cap-drop=ALL \
        --mount "type=bind,src=$directory/bind,dst=/fixture,readonly" \
        "$image" sh -c 'cat /fixture/proof; ! touch /fixture/blocked 2>/dev/null')
    test "$actual" = 'bind ready'
    test ! -e "$directory/bind/blocked"
    timeout 25 "$client" run --rm --pull=never --network=none --cap-drop=ALL \
        -v "$directory/bind:/fixture" "$image" sh -c 'printf "written\n" > /fixture/proof'
    test "$(cat "$directory/bind/proof")" = written
    active_id=$(timeout 25 "$client" create --pull=never --network=none --cap-drop=ALL \
        --mount "type=bind,src=$directory/bind,dst=/fixture,readonly" "$image" true)
    test "$("$client" inspect "$active_id" --format '{{ (index .Mounts 0).Destination }}:{{ (index .Mounts 0).RW }}')" = '/fixture:false'
    "$client" rm "$active_id" >/dev/null
    active_id=''
    check_removed
    printf 'Rootless read-only and writable bind mounts OK\n'
fi

if [ "${RDOCKER_TEST_VOLUME:-0}" = 1 ]; then
    "$client" volume create --label com.docker.compose.project=fixture fixture-data >/dev/null
    volume='type=volume,src=fixture-data,dst=/data,volume-nocopy'
    timeout 25 "$client" run --rm --pull=never --network=none --cap-drop=ALL \
        --mount "$volume" "$image" sh -c 'printf "persisted\n" > /data/proof'
    actual=$(timeout 25 "$client" run --rm --pull=never --network=none --cap-drop=ALL \
        --mount "$volume,readonly" "$image" cat /data/proof)
    test "$actual" = persisted
    test "$("$client" volume inspect fixture-data --format '{{index .Labels "com.docker.compose.project"}}')" = fixture
    check_removed
    printf 'Named volume preserved data across container recreation\n'
fi

if [ "${RDOCKER_TEST_STOP:-0}" = 1 ]; then
    check_stop() {
        expected=$1
        shift
        stop_timeout=$1
        stop_signal=$2
        shift 2
        active_id=$(timeout 25 "$client" run -d --name probe-stop --pull=never --network=none \
            --read-only --cap-drop=ALL --stop-timeout="$stop_timeout" --stop-signal="$stop_signal" \
            "$image" sh -c 'trap "exit 42" USR1; trap "" TERM; echo ready; while :; do sleep 0.1; done' rdocker-stop)
        attempts=0
        until "$client" logs "$active_id" | grep -qx ready; do
            attempts=$((attempts + 1))
            test "$attempts" -lt 50
            sleep 0.1
        done
        if ! timeout 5 "$client" stop "$@" "$active_id" >/dev/null; then
            printf 'Stop timed out or failed (configured timeout %s, signal %s)\n' "$stop_timeout" "$stop_signal" >&2
            return 1
        fi
        actual=$(timeout 5 "$client" wait "$active_id")
        if [ "$actual" != "$expected" ]; then
            printf 'Expected stopped exit code %s, got %s\n' "$expected" "$actual" >&2
            return 1
        fi
        "$client" rm "$active_id" >/dev/null
        active_id=''
    }
    check_stop 42 2 SIGUSR1
    check_stop 137 0 SIGTERM
    check_stop 137 -1 SIGTERM --timeout=0
    printf 'Stop honored the configured signal, persisted timeout, and CLI override\n'
fi

if [ "${RDOCKER_TEST_CONTAINER_RESTART:-0}" = 1 ]; then
    wait_for_boots() {
        expected_boots=$1
        attempts=0
        until [ "$("$client" logs "$active_id" | grep -c '^boot$' || true)" = "$expected_boots" ]; do
            attempts=$((attempts + 1))
            test "$attempts" -lt 50
            sleep 0.1
        done
    }
    active_id=$(timeout 25 "$client" run -d --name probe-container-restart --pull=never --network=none \
        --cap-drop=ALL --stop-timeout=2 --stop-signal=SIGTERM "$image" sh -c '
        [ ! -e /root/rdocker-restart ] || echo preserved
        touch /root/rdocker-restart
        trap "echo stopped; exit 42" USR1
        trap "" TERM
        echo boot
        while :; do sleep 0.1; done' rdocker-container-restart)
    wait_for_boots 1
    timeout 10 "$client" restart --signal=SIGUSR1 --timeout=2 probe-container-restart >/dev/null
    wait_for_boots 2
    test "$("$client" inspect "$active_id" --format '{{.State.Running}}')" = true
    "$client" logs "$active_id" > "$directory/stdout"
    grep -qx stopped "$directory/stdout"
    grep -qx preserved "$directory/stdout"
    timeout 10 "$client" restart --timeout=0 "$active_id" >/dev/null
    wait_for_boots 3
    timeout 10 "$client" stop --timeout=0 "$active_id" >/dev/null
    timeout 10 "$client" restart "$active_id" >/dev/null
    wait_for_boots 4
    timeout 10 "$client" stop --timeout=0 "$active_id" >/dev/null
    timeout 10 "$client" start "$active_id" >/dev/null
    wait_for_boots 5
    timeout 10 "$client" rm -f "$active_id" >/dev/null
    active_id=''
    check_removed
    printf 'Container restart preserved identity, filesystem and logs, and honored signal and timeout overrides\n'
fi

if [ "${RDOCKER_TEST_RESTART:-0}" = 1 ]; then
    active_id=$(timeout 25 "$client" run -d --name probe-restart --pull=never --network=none --read-only \
        --cap-drop=ALL "$image" sh -c 'sleep 4; printf "pid=%s\n" "$$"; printf "diagnostic\n" >&2; exit 7' rdocker-hold)
    test "$("$client" inspect "$active_id" --format '{{.State.Running}}')" = true
    if [ "${RDOCKER_TEST_EXEC:-0}" = 1 ]; then
        exec_status=0
        timeout 15 "$client" exec "$active_id" sh -c 'printf "exec-stdout\n"; printf "exec-stderr\n" >&2; exit 13' rdocker-exec \
            > "$directory/exec-stdout" 2> "$directory/exec-stderr" || exec_status=$?
        if [ "$exec_status" != 13 ]; then
            cat "$directory/exec-stderr" >&2
            printf 'Expected exec exit code 13, got %s\n' "$exec_status" >&2
            exit 1
        fi
        test "$(cat "$directory/exec-stdout")" = 'exec-stdout'
        test "$(cat "$directory/exec-stderr")" = 'exec-stderr'
        printf 'Non-interactive exec stdout, stderr, and exit code OK\n'
    fi
    kill -TERM "$pid"
    wait "$pid"
    pid=''
    start_daemon
    test "$(timeout 25 "$client" wait "$active_id")" = 7
    "$client" logs "$active_id" > "$directory/stdout" 2> "$directory/stderr"
    test "$(cat "$directory/stdout")" = 'pid=1'
    test "$(cat "$directory/stderr")" = 'diagnostic'
    "$client" rm "$active_id" >/dev/null
    active_id=''
    test -z "$("$client" ps -a --format '{{.Names}}')"
    printf 'Detached wait and logs survived Engine restart\n'
fi

if [ "${RDOCKER_TEST_FIXTURE_FAILURE:-0}" = 1 ]; then
    status=0
    timeout 25 "$client" run --rm --name probe-fail --pull=never --network=none "$image" \
        sh -c 'exit 77' rdocker-start-fail > "$directory/stdout" 2> "$directory/stderr" || status=$?
    test "$status" = 125
    grep -F 'fixture refused startup' "$directory/stderr" >/dev/null
    check_removed
    printf 'Fixture startup failure reached Docker CLI and auto-removal completed\n'
fi
