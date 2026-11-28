#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/rdockerd}
work=$(mktemp -d)
pid=
egress_server=
image=${RDOCKER_TEST_IMAGE:-alpine@sha256:be2656061b536c1883c4034790e21d0a09c5aaaf51968b89368a3c0371ea2c9a}

api() {
    curl --fail-with-body -sS --max-time 90 --unix-socket "$work/engine.sock" --header 'Content-Type: application/json' "$@"
}

create_container() {
    name=$1
    python3 - "$image" "$2" "$3" "${4:-}" "${5:-}" "${6:-tcp}" <<'PY' | api --data-binary @- "http://localhost/containers/create?name=$name"
import json
import sys

image, network, command, port, alias, protocol = sys.argv[1:]
config = {"Image": image, "Cmd": ["sh", "-ec", command], "HostConfig": {"NetworkMode": network}}
if port:
    config["HostConfig"]["PortBindings"] = {f"8080/{protocol}": [{"HostIp": "127.0.0.1", "HostPort": port}]}
if alias:
    config["NetworkingConfig"] = {"EndpointsConfig": {network: {"Aliases": [alias]}}}
print(json.dumps(config))
PY
}

udp_round_trip() {
    if ! python3 - "$port" <<'PY'
import socket
import sys

target = ("127.0.0.1", int(sys.argv[1]))
with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
    client.settimeout(0.25)
    for expected in (b"first\0datagram", b"second\xffdatagram"):
        for _ in range(24):
            client.sendto(expected, target)
            try:
                reply, sender = client.recvfrom(65535)
            except TimeoutError:
                continue
            assert sender == target, (sender, target)
            if reply == expected:
                break
        else:
            raise AssertionError(f"UDP echo missing for {expected!r}")
PY
    then
        api "http://localhost/containers/$1/logs?stdout=1&stderr=1" | strings >&2
        return 1
    fi
}

wait_success() {
    if ! api -X POST "http://localhost/containers/$1/wait" |
        python3 -c 'import json,sys; assert json.load(sys.stdin)["StatusCode"] == 0'; then
        api "http://localhost/containers/$1/logs?stdout=1&stderr=1" | strings >&2
        return 1
    fi
}

cleanup() {
    if [ -n "$pid" ]; then
        for container in unnetworked outgoing isolated reader udp-peer udp-echo conflicting web; do
            api -X DELETE "http://localhost/containers/$container?force=1" >/dev/null 2>&1 || true
        done
        for network in testing-main testing-peer; do
            api -X DELETE "http://localhost/networks/$network" >/dev/null 2>&1 || true
        done
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    if [ -n "$egress_server" ]; then
        kill "$egress_server" 2>/dev/null || true
        wait "$egress_server" 2>/dev/null || true
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT

"$daemon" --socket "$work/engine.sock" --data-root "$work/state" &
pid=$!
attempts=0
until [ -S "$work/engine.sock" ] && api http://localhost/_ping >/dev/null 2>&1; do
    kill -0 "$pid"
    attempts=$((attempts + 1))
    test "$attempts" -lt 200
    sleep 0.1
done

api -d '{"Name":"testing-main","Driver":"bridge","Labels":{"com.docker.compose.project":"testing"}}' http://localhost/networks/create
api -d '{"Name":"testing-peer"}' http://localhost/networks/create
api http://localhost/networks/testing-main | python3 -c 'import json,sys; assert json.load(sys.stdin)["Labels"]["com.docker.compose.project"] == "testing"'
api -X POST --get --data-urlencode "fromImage=$image" http://localhost/images/create
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')

web_command='while :; do printf "HTTP/1.0 200 OK\r\nContent-Length: 12\r\n\r\nbridge-ready" | busybox nc -l -p 8080 >/dev/null; done'
create_container web testing-main "$web_command" "$port" app
api -X POST http://localhost/containers/web/start
attempts=0
until [ "$(curl -fsS --max-time 1 "http://127.0.0.1:$port/" 2>/dev/null)" = bridge-ready ]; do
    attempts=$((attempts + 1))
    if [ "$attempts" -ge 50 ]; then
        api http://localhost/containers/web/json >&2
        api 'http://localhost/containers/web/logs?stdout=1&stderr=1' | strings >&2
        exit 1
    fi
    sleep 0.1
done
api http://localhost/containers/web/json | python3 -c 'import json,sys; n=json.load(sys.stdin)["NetworkSettings"]; assert n["Networks"]["testing-main"]["IPAddress"]; assert n["Ports"]["8080/tcp"][0]["HostIp"] == "127.0.0.1"'

udp_command='exec busybox nc -u -l -p 8080 -e /bin/cat'
create_container udp-echo testing-main "$udp_command" "$port" "" udp
api -X POST http://localhost/containers/udp-echo/start
udp_round_trip udp-echo
api http://localhost/containers/json | python3 -c 'import json,sys; c=next(c for c in json.load(sys.stdin) if "/udp-echo" in c["Names"]); assert c["Ports"][0]["Type"] == "udp"'
create_container udp-peer testing-peer "$udp_command" "$port" "" udp
if api -X POST http://localhost/containers/udp-peer/start; then
    printf 'Conflicting UDP port started unexpectedly\n' >&2
    exit 1
fi
api -X POST 'http://localhost/containers/udp-echo/stop?t=0'
api -X POST http://localhost/containers/udp-peer/start
udp_round_trip udp-peer
api -X POST 'http://localhost/containers/udp-peer/stop?t=0'
test "$(curl -fsS --retry 5 --retry-all-errors --retry-delay 1 --max-time 1 "http://127.0.0.1:$port/")" = bridge-ready

test "$(curl -sS --unix-socket "$work/engine.sock" -X DELETE -o /dev/null -w '%{http_code}' http://localhost/networks/testing-main)" = 409
create_container conflicting testing-peer 'exec sleep 60' "$port"
if api -X POST http://localhost/containers/conflicting/start; then
    printf 'Conflicting published port started unexpectedly\n' >&2
    exit 1
fi

create_container reader testing-main 'nslookup app; test "$(wget -qO- http://app:8080/)" = bridge-ready'
api -X POST http://localhost/containers/reader/start
wait_success reader

create_container isolated testing-peer '! nslookup app'
api -X POST http://localhost/containers/isolated/start
wait_success isolated

if [ -n "${RDOCKER_SLIRP4NETNS:-}" ]; then
    python3 - >"$work/egress-address" <<'PY' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
import socket

class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"egress-ready")

with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as route:
    route.connect(("192.0.2.1", 9))
    host = route.getsockname()[0]
server = HTTPServer((host, 0), Handler)
port = server.server_address[1]
loopback = HTTPServer(("127.0.0.1", port), Handler)
Thread(target=loopback.serve_forever, daemon=True).start()
print(f"{host} {port}", flush=True)
server.serve_forever()
PY
    egress_server=$!
    attempts=0
    until [ -s "$work/egress-address" ]; do
        kill -0 "$egress_server"
        attempts=$((attempts + 1))
        test "$attempts" -lt 50
        sleep 0.1
    done
    read -r egress_ip egress_port < "$work/egress-address"
    create_container outgoing testing-peer "test \"\$(wget -T 5 -qO- http://$egress_ip:$egress_port/)\" = egress-ready; if wget -T 2 -qO- http://10.0.2.2:$egress_port/ || timeout 5 nslookup example.org 10.0.2.3; then exit 1; fi; nslookup example.org"
    api -X POST http://localhost/containers/outgoing/start
    wait_success outgoing
    create_container unnetworked none "! wget -T 2 -qO- http://$egress_ip:$egress_port/"
    api -X POST http://localhost/containers/unnetworked/start
    wait_success unnetworked
fi

api -X POST 'http://localhost/containers/web/stop?t=0'
if curl -fsS --max-time 1 "http://127.0.0.1:$port/" >/dev/null 2>&1; then
    printf 'Stopped container continued serving its published port\n' >&2
    exit 1
fi
api -X POST http://localhost/containers/conflicting/start
api -X POST 'http://localhost/containers/conflicting/stop?t=0'
api -X POST http://localhost/containers/web/start
test "$(curl -fsS --retry 5 --retry-all-errors --retry-delay 1 --max-time 1 "http://127.0.0.1:$port/")" = bridge-ready
printf '\nRootless bridge, project DNS isolation and localhost TCP/UDP publication passed\n'
if [ -n "${RDOCKER_SLIRP4NETNS:-}" ]; then
    printf 'Opt-in outbound TCP and DNS with host loopback blocked passed\n'
fi
