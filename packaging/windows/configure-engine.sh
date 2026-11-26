#!/bin/sh
# Provision the installer-owned Ubuntu Base distribution.
set -eu

export DEBIAN_FRONTEND=noninteractive
state=/var/lib/rdocker
install -d -m 0755 "$state"

apt() {
    apt-get -o Acquire::Retries=2 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 "$@"
}

if [ ! -f "$state/engine-configured" ]; then
    # Defer service startup until WSL restarts with systemd as PID 1.
    policy=/usr/sbin/policy-rc.d
    if [ ! -e "$policy" ]; then
        printf '#!/bin/sh\nexit 101\n' > "$policy"
        chmod 0755 "$policy"
        trap 'rm -f -- "$policy"' EXIT
    fi

    apt update
    apt -y --no-install-recommends install ca-certificates dbus iproute2 libpam-systemd \
        systemd systemd-sysv uidmap slirp4netns
    install -D -m 0644 docker.asc /etc/apt/keyrings/rdocker-docker.asc
    cat > /etc/apt/sources.list.d/rdocker-docker.sources <<'EOF'
Types: deb
URIs: https://download.docker.com/linux/ubuntu
Suites: noble
Components: stable
Architectures: amd64
Signed-By: /etc/apt/keyrings/rdocker-docker.asc
EOF
    apt update
    apt -y --no-install-recommends install docker-ce docker-ce-cli containerd.io docker-ce-rootless-extras \
        docker-buildx-plugin docker-compose-plugin
    apt clean

    if ! id rdocker >/dev/null 2>&1; then
        useradd --create-home --shell /bin/bash rdocker
    fi
    systemctl disable docker.service docker.socket containerd.service
    cat > /etc/wsl.conf <<'EOF'
[boot]
systemd=true

[user]
default=rdocker

[interop]
enabled=false
appendWindowsPath=false
EOF
    touch "$state/engine-configured"
fi

units=/home/rdocker/.config/systemd/user
install -d -o rdocker -g rdocker -m 0755 /home/rdocker/.config /home/rdocker/.config/systemd \
    "$units" "$units/default.target.wants"
install -o rdocker -g rdocker -m 0644 rdocker-engine.service "$units/rdocker-engine.service"
ln -sfn ../rdocker-engine.service "$units/default.target.wants/rdocker-engine.service"
install -m 0644 rdocker-engine.conf /etc/tmpfiles.d/rdocker-engine.conf
systemd-tmpfiles --create /etc/tmpfiles.d/rdocker-engine.conf
install -D -m 0755 rdocker-linux /usr/local/libexec/rdocker.new
mv -f /usr/local/libexec/rdocker.new /usr/local/libexec/rdocker
install -m 0755 managed-client.sh /usr/local/bin/rdocker.new
mv -f /usr/local/bin/rdocker.new /usr/local/bin/rdocker
