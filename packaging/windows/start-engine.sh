#!/bin/sh
# Start the managed engine under the rootless user's lingering systemd manager.
set -eu

uid=$(id -u bay)
runtime=/run/bay
user_systemctl() {
    runuser --user bay -- env XDG_RUNTIME_DIR="$runtime" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus" systemctl --user "$@"
}

loginctl enable-linger bay
systemctl start "user@$uid.service"
if ! user_systemctl daemon-reload || ! user_systemctl start bay.service ||
    ! runuser --user bay -- /usr/local/bin/bay info --format '{{.ServerVersion}}'; then
    journalctl --no-pager -n 30 _SYSTEMD_USER_UNIT=bay.service >&2
    exit 1
fi
