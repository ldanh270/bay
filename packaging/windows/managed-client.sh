#!/bin/sh
# A fresh WSL session can reach the client before systemd starts the socket.
set -eu

socket=/run/rdocker-engine/docker.sock
export RDOCKER_HOST=${RDOCKER_HOST:-unix://$socket}
if [ "$RDOCKER_HOST" = "unix://$socket" ]; then
    deadline=$(($(date +%s) + 20))
    until [ -S "$socket" ] && timeout 2 /usr/bin/docker --host "$RDOCKER_HOST" \
        version --format '{{.Server.Version}}' >/dev/null 2>&1; do
        if [ "$(date +%s)" -ge "$deadline" ]; then
            printf 'The managed Docker Engine did not respond on %s.\n' "$socket" >&2
            exit 1
        fi
        sleep 0.5
    done
fi

exec /usr/local/libexec/rdocker "$@"
