#!/bin/sh
# Provision the installer-owned Ubuntu Base distribution.
set -eu

export DEBIAN_FRONTEND=noninteractive
state=/var/lib/rdocker-native
install -d -m 0755 "$state"
configured="$state/dependencies-configured"

apt() {
    apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 "$@"
}

# Defer service startup until WSL restarts with systemd as PID 1.
policy=/usr/sbin/policy-rc.d
setup_policy='#!/bin/sh
# Managed by rdocker native setup.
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

    if ! id rdocker >/dev/null 2>&1; then
        useradd --create-home --shell /bin/bash rdocker
    fi
    cat > /etc/wsl.conf <<'EOF'
[boot]
systemd=true

[user]
default=rdocker

[interop]
enabled=false
appendWindowsPath=false
EOF
    touch "$configured"
fi

uid=$(id -u rdocker)
install -D -m 0644 rdocker-native-runtime.conf \
    "/etc/systemd/system/user-runtime-dir@$uid.service.d/rdocker-native.conf"
install -D -m 0644 rdocker-native-user.conf \
    "/etc/systemd/system/user@$uid.service.d/rdocker-native.conf"
units=/home/rdocker/.config/systemd/user
install -d -o rdocker -g rdocker -m 0755 /home/rdocker/.config /home/rdocker/.config/systemd \
    "$units" "$units/default.target.wants" "$units/dbus.socket.d"
install -o rdocker -g rdocker -m 0644 rdocker-native.service "$units/rdocker-native.service"
install -o rdocker -g rdocker -m 0644 rdocker-native-dbus.conf "$units/dbus.socket.d/rdocker-native.conf"
ln -sfn ../rdocker-native.service "$units/default.target.wants/rdocker-native.service"

install_executable() {
    if [ -x "$2" ] && cmp -s "$1" "$2"; then
        return
    fi
    install -D -m 0755 "$1" "$2.new"
    mv -f -- "$2.new" "$2"
}

install_executable youki /usr/local/libexec/youki
install -D -m 0644 youki-LICENSE /usr/local/share/doc/youki/LICENSE
install_executable rdockerd-linux /usr/local/libexec/rdockerd
install_executable rdocker-linux /usr/local/libexec/rdocker
install_executable managed-client.sh /usr/local/bin/rdocker
