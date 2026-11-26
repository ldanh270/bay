#!/bin/sh
# Keep the rootless runtime directory independent of WSL login sessions.
set -eu

uid=$(id -u rdocker)
loginctl enable-linger rdocker
systemctl start "user@$uid.service"
if ! runuser --user rdocker -- /usr/local/bin/rdocker info --format '{{.ServerVersion}}'; then
    journalctl --no-pager -n 30 _SYSTEMD_USER_UNIT=rdocker-engine.service
    exit 1
fi
