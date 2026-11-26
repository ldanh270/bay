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
    if [ "${RDOCKER_TEST_EXPORT:-0}" = 1 ]; then
        "$client" tag "$RDOCKER_TEST_IMAGE" rdocker-fixture:second
        "$client" tag "$RDOCKER_TEST_IMAGE" rdocker-alias:unused
        "$client" save -o "$directory/repository.tar" rdocker-fixture
        "$client" save rdocker-fixture:verify rdocker-fixture:verify > "$directory/tag.tar"
        config_id=$("$client" image inspect rdocker-fixture:verify --format '{{.Id}}')
        python3 - "$directory" "$config_id" <<'PY'
import hashlib
import json
import pathlib
import sys
import tarfile

directory = pathlib.Path(sys.argv[1])
for name, tags in (
    ("repository.tar", ["rdocker-fixture:second", "rdocker-fixture:verify"]),
    ("tag.tar", ["rdocker-fixture:verify"]),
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
        if "$client" save rdocker-fixture:verify rdocker-fixture:missing > "$directory/missing.tar"; then
            printf 'Image save succeeded with an unknown tag\n' >&2
            exit 1
        fi
        test ! -s "$directory/missing.tar"
        printf 'Image save preserved the config ID, repository tags and layer references\n'
    fi
    "$client" rmi rdocker-fixture:verify
    "$client" image inspect "$RDOCKER_TEST_IMAGE" --format '{{.Id}}' >/dev/null
fi
stop
printf 'Unix socket, API negotiation and persistent engine ID OK\n'
