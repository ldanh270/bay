#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
fixture=$(CDPATH= cd -- "$(dirname -- "$0")/compose" && pwd)
work=$(mktemp -d)
socket=$work/engine.sock
pid=''
loopback_pid=''

cleanup() {
    if [ -n "$loopback_pid" ]; then
        kill -TERM "$loopback_pid" 2>/dev/null || true
        wait "$loopback_pid" || true
    fi
    if [ -n "$pid" ]; then
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

api() {
    curl --silent --show-error --fail-with-body --max-time 90 --unix-socket "$socket" "$@"
}

build() {
    python3 -c 'import json, sys; print(json.dumps({
        "context": sys.argv[1],
        "dockerfile": sys.argv[1] + "/Dockerfile",
        "network": sys.argv[3],
        "tag": sys.argv[2]
    }))' "${1:-$fixture}" "${2:-native-build-fixture:latest}" "${3:-none}" |
        api --header 'content-type: application/json' --data-binary @- http://localhost/rdocker/v1/build
}

"$daemon" --socket "$socket" --data-root "$work/state" &
pid=$!
attempts=0
until [ -S "$socket" ]; do
    kill -0 "$pid"
    attempts=$((attempts + 1))
    test "$attempts" -lt 50
    sleep 0.1
done

first=$(build)
test "$(build)" = "$first"
api http://localhost/images/native-build-fixture:latest/json |
    python3 -c 'import json, sys; payload = json.load(sys.stdin); assert payload["Config"]["Cmd"] == ["cat", "/proof"]'

container=$(api --header 'content-type: application/json' --data '{"Image":"native-build-fixture:latest","HostConfig":{"NetworkMode":"none"}}' http://localhost/containers/create |
    python3 -c 'import json, sys; print(json.load(sys.stdin)["Id"])')
api --request POST "http://localhost/containers/$container/start"
api --request POST "http://localhost/containers/$container/wait" |
    python3 -c 'import json, sys; assert json.load(sys.stdin)["StatusCode"] == 0'
api "http://localhost/containers/$container/logs?stdout=1" | grep -a -q rdocker-built
api --request DELETE "http://localhost/containers/$container"
printf 'Native multi-stage Dockerfile build, warm cache and Youki execution OK\n'

if [ "${RDOCKER_TEST_BUILD_MOUNTS:-0}" = 1 ]; then
    mkdir "$work/context"
    printf 'mounted-src\n' > "$work/context/input"
    sed -n 's/ AS generator$//p' "$fixture/Dockerfile" > "$work/context/Dockerfile"
    cat >> "$work/context/Dockerfile" <<'DOCKERFILE'
RUN --mount=type=bind,source=input,target=/mnt/input cat /mnt/input > /proof
RUN --mount=type=tmpfs,target=/mnt/transient echo temporary > /mnt/transient/hidden
RUN --mount=type=cache,target=/mnt/cache,sharing=locked echo cached > /mnt/cache/marker
RUN --mount=type=cache,target=/mnt/cache,sharing=locked cat /mnt/cache/marker >> /proof
RUN test ! -e /mnt/input && test ! -e /mnt/transient && test ! -e /mnt/cache
CMD ["cat", "/proof"]
DOCKERFILE
    build "$work/context" native-build-mounts:latest >/dev/null
    container=$(api --header 'content-type: application/json' --data '{"Image":"native-build-mounts:latest","HostConfig":{"NetworkMode":"none"}}' http://localhost/containers/create |
        python3 -c 'import json, sys; print(json.load(sys.stdin)["Id"])')
    api --request POST "http://localhost/containers/$container/start"
    api --request POST "http://localhost/containers/$container/wait" |
        python3 -c 'import json, sys; assert json.load(sys.stdin)["StatusCode"] == 0'
    logs=$(api "http://localhost/containers/$container/logs?stdout=1" | tr -d '\000')
    printf '%s\n' "$logs" | grep -q mounted-src
    printf '%s\n' "$logs" | grep -q cached
    api --request DELETE "http://localhost/containers/$container"
    printf 'Native build bind, tmpfs and locked cache mounts OK\n'
fi

if [ "${RDOCKER_TEST_BUILD_EGRESS:-0}" = 1 ]; then
    test -x "$RDOCKER_SLIRP4NETNS"
    mkdir "$work/egress"
    python3 - "$work/loopback-port" <<'PY' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import sys

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b'host loopback\n')

    def log_message(self, *_):
        pass

with HTTPServer(('127.0.0.1', 0), Handler) as server:
    Path(sys.argv[1]).write_text(str(server.server_port))
    server.serve_forever()
PY
    loopback_pid=$!
    attempts=0
    until [ -s "$work/loopback-port" ]; do
        kill -0 "$loopback_pid"
        attempts=$((attempts + 1))
        test "$attempts" -lt 50
        sleep 0.1
    done
    loopback_port=$(cat "$work/loopback-port")
    curl --silent --show-error --fail "http://127.0.0.1:$loopback_port/" >/dev/null

    sed -n 's/ AS generator$//p' "$fixture/Dockerfile" > "$work/egress/Dockerfile"
    cat >> "$work/egress/Dockerfile" <<'DOCKERFILE'
RUN wget -T 10 -qO /network-proof https://example.com && test -s /network-proof
RUN --network=none test -z "$(ip route)" && ! wget -T 2 -qO /dev/null https://example.com
RUN --network=none test ! -e /etc/resolv.conf
DOCKERFILE
    printf 'RUN ! wget -T 2 -qO /dev/null http://10.0.2.2:%s/\n' "$loopback_port" >> "$work/egress/Dockerfile"
    build "$work/egress" native-build-egress:latest default >/dev/null
    sed -n 's/ AS generator$//p' "$fixture/Dockerfile" > "$work/egress/Dockerfile"
    printf '%s\n' 'RUN --network=default test -z "$(ip route)"' >> "$work/egress/Dockerfile"
    build "$work/egress" native-build-isolated:latest none >/dev/null
    printf 'Native build HTTPS, host-loopback blocking and explicit network isolation OK\n'
fi
