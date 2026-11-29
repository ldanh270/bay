#!/usr/bin/env sh
set -eu

daemon=${1:-target/debug/bayd}
client=${2:-target/debug/bay}
directory=$(mktemp -d)
pid=''
export BAY_HOST="unix://$directory/engine.sock"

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
test "$("$client" version --format '{{.Server.Platform.Name}}')" = bay
test "$("$client" info --format '{{.OSType}}')" = linux
engine_id=$("$client" info --format '{{.ID}}')
test -n "$engine_id"
if [ -n "${BAY_TEST_IMAGE:-}" ]; then
    "$client" pull "$BAY_TEST_IMAGE"
    test "$("$client" image inspect "$BAY_TEST_IMAGE" --format '{{.Os}}')" = linux
fi
stop
start
test "$engine_id" = "$("$client" info --format '{{.ID}}')"
if [ -n "${BAY_TEST_IMAGE:-}" ]; then
    test "$("$client" image inspect "$BAY_TEST_IMAGE" --format '{{.Os}}')" = linux
    "$client" image ls --all --digests --format '{{.Digest}}' | grep -F -- "${BAY_TEST_IMAGE#*@}"
    "$client" tag "$BAY_TEST_IMAGE" bay-fixture:verify
    test "$("$client" image inspect bay-fixture:verify --format '{{.Id}}')" = \
        "$("$client" image inspect "$BAY_TEST_IMAGE" --format '{{.Id}}')"
    if [ "${BAY_TEST_EXPORT:-0}" = 1 ]; then
        "$client" tag "$BAY_TEST_IMAGE" bay-fixture:second
        "$client" tag "$BAY_TEST_IMAGE" bay-alias:unused
        "$client" save -o "$directory/repository.tar" bay-fixture
        "$client" save bay-fixture:verify bay-fixture:verify > "$directory/tag.tar"
        config_id=$("$client" image inspect bay-fixture:verify --format '{{.Id}}')
        python3 - "$directory" "$config_id" <<'PY'
import hashlib
import json
import pathlib
import sys
import tarfile

directory = pathlib.Path(sys.argv[1])
for name, tags in (
    ("repository.tar", ["bay-fixture:second", "bay-fixture:verify"]),
    ("tag.tar", ["bay-fixture:verify"]),
):
    with tarfile.open(directory / name) as archive:
        (image,) = json.load(archive.extractfile("manifest.json"))
        assert image["RepoTags"] == tags, image["RepoTags"]
        config_bytes = archive.extractfile(image["Config"]).read()
        assert "sha256:" + hashlib.sha256(config_bytes).hexdigest() == sys.argv[2]
        assert len(image["Layers"]) == len(json.loads(config_bytes)["rootfs"]["diff_ids"])
        assert all(archive.getmember(layer).size > 0 for layer in image["Layers"])
        paths = archive.getnames()
        assert len(paths) == len(set(paths)), paths
PY
        if "$client" save bay-fixture:verify bay-fixture:missing > "$directory/missing.tar"; then
            printf 'Image save succeeded with an unknown tag\n' >&2
            exit 1
        fi
        test ! -s "$directory/missing.tar"
        printf 'Image save preserved the config ID, repository tags and layer references\n'
    fi
    "$client" rmi bay-fixture:verify
    "$client" image inspect "$BAY_TEST_IMAGE" --format '{{.Id}}' >/dev/null
fi
stop
printf 'Unix socket, API negotiation and persistent engine ID OK\n'
