#!/bin/sh
# Start the managed engine under the rootless user's lingering systemd manager.
set -eu

uid=$(id -u rdocker)
runtime=/run/rdocker-native
user_systemctl() {
    runuser --user rdocker -- env XDG_RUNTIME_DIR="$runtime" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus" systemctl --user "$@"
}

loginctl enable-linger rdocker
systemctl start "user@$uid.service"
if ! user_systemctl daemon-reload || ! user_systemctl start rdocker-native.service ||
    ! runuser --user rdocker -- /usr/local/bin/rdocker info --format '{{.ServerVersion}}'; then
    journalctl --no-pager -n 30 _SYSTEMD_USER_UNIT=rdocker-native.service >&2
    exit 1
fi
