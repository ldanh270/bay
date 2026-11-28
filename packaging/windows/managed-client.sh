#!/bin/sh
# A fresh WSL session can reach the client before systemd starts the socket.
set -eu

socket=/run/rdocker-native/rdocker.sock
export RDOCKER_HOST=${RDOCKER_HOST:-unix://$socket}
if [ "$RDOCKER_HOST" = "unix://$socket" ]; then
    deadline=$(($(date +%s) + 20))
    until [ -S "$socket" ]; do
        if [ "$(date +%s)" -ge "$deadline" ]; then
            printf 'The managed rdocker engine did not create its socket at %s.\n' "$socket" >&2
            exit 1
        fi
        sleep 0.5
    done
fi

exec /usr/local/libexec/rdocker "$@"
