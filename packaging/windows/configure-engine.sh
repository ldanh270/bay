#!/bin/sh
# Provision the installer-owned Ubuntu Base distribution.
set -eu

export DEBIAN_FRONTEND=noninteractive
state=/var/lib/bay
install -d -m 0755 "$state"
configured="$state/dependencies-configured"

apt() {
    apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 "$@"
}

# Defer service startup until WSL restarts with systemd as PID 1.
policy=/usr/sbin/policy-rc.d
setup_policy='#!/bin/sh
# Managed by bay native setup.
exit 101'
if [ ! -f "$configured" ] && [ ! -e "$policy" ]; then
    printf '%s\n' "$setup_policy" > "$policy"
fi
# An interrupted setup can leave this file behind for the next run.
if [ -f "$policy" ] && [ "$(cat "$policy")" = "$setup_policy" ]; then
    trap 'rm -f -- "$policy"' EXIT
    chmod 0755 "$policy"
fi

if [ ! -f "$configured" ]; then
    apt update
    apt -y --no-install-recommends install ca-certificates dbus-user-session iproute2 \
        iptables libpam-systemd slirp4netns systemd systemd-sysv uidmap util-linux
    apt clean

    if ! id bay >/dev/null 2>&1; then
        useradd --create-home --shell /bin/bash bay
    fi
    cat > /etc/wsl.conf <<'EOF'
[boot]
systemd=true

[user]
default=bay

[interop]
enabled=false
appendWindowsPath=false
EOF
    touch "$configured"
fi

uid=$(id -u bay)
install -D -m 0644 bay-runtime.conf \
    "/etc/systemd/system/user-runtime-dir@$uid.service.d/bay.conf"
install -D -m 0644 bay-user.conf \
    "/etc/systemd/system/user@$uid.service.d/bay.conf"
units=/home/bay/.config/systemd/user
install -d -o bay -g bay -m 0755 /home/bay/.config /home/bay/.config/systemd \
    "$units" "$units/default.target.wants" "$units/dbus.socket.d"
install -o bay -g bay -m 0644 bay.service "$units/bay.service"
install -o bay -g bay -m 0644 bay-dbus.conf "$units/dbus.socket.d/bay.conf"
ln -sfn ../bay.service "$units/default.target.wants/bay.service"

install_executable() {
    if [ -x "$2" ] && cmp -s "$1" "$2"; then
        return
    fi
    install -D -m 0755 "$1" "$2.new"
    mv -f -- "$2.new" "$2"
}

install_executable youki /usr/local/libexec/youki
install -D -m 0644 youki-LICENSE /usr/local/share/doc/youki/LICENSE
install_executable bayd-linux /usr/local/libexec/bayd
install_executable bay-linux /usr/local/libexec/bay
install_executable managed-client.sh /usr/local/bin/bay
