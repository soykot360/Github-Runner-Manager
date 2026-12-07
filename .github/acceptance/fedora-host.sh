#!/usr/bin/env bash
# Live acceptance on Fedora 45. GitHub has no Fedora machines, so a disposable
# Fedora container running systemd stands in for the host: the CLI RPM is
# installed with dnf and the same driver as on the other systems sets up and
# checks real runners from an unprivileged user with sudo.
# Usage: fedora-host.sh PACKAGE_DIR REPOSITORY PREFIX [SUITE]
# Reads GH_TOKEN and ACCEPTANCE_APP_ID, ACCEPTANCE_APP_KEY, ACCEPTANCE_INSTALLATION_ID.
set -euo pipefail

packages=$(realpath "$1") repository=$2 prefix=$3 suite=${4:-native}
root=$(cd "$(dirname "$0")/../.." && pwd)
host=ghrm-fedora-host

docker build -q -t "$host" - >/dev/null <<'IMAGE'
FROM fedora:45@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c
RUN dnf -y -q install systemd sudo python3 util-linux-script dbus-daemon gnome-keyring procps-ng openssh-server \
 && dnf clean all \
 && useradd -m manager \
 && echo 'manager ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/manager && chmod 440 /etc/sudoers.d/manager \
 && systemctl disable dbus-broker.service && systemctl enable dbus-daemon.service
# dbus-broker does not start in a container; Fedora's dbus-daemon is the supported alternative system bus.
CMD ["/usr/sbin/init"]
IMAGE
docker rm -f "$host" >/dev/null 2>&1 || true
# A private cgroup namespace gives systemd its own cgroup2 tree; bind-mounting
# the host's /sys/fs/cgroup over it makes systemd exit at once on Ubuntu 26.04.
docker run -d --name "$host" --privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock "$host" >/dev/null
trap 'docker rm -f "$host" >/dev/null 2>&1 || true' EXIT
docker exec "$host" timeout 120 bash -c 'until systemctl is-system-running --wait >/dev/null 2>&1; do
    [[ $(systemctl is-system-running 2>/dev/null) = degraded ]] && break; sleep 1; done' || {
    docker inspect -f 'container {{.State.Status}}, exit {{.State.ExitCode}}' "$host"
    docker logs "$host" 2>&1 | tail -40
    exit 1
}
docker exec "$host" busctl --system list >/dev/null

# systemd mounts a fresh /tmp, so the packages go elsewhere.
docker cp "$packages" "$host:/root/packages"
docker exec "$host" bash -c 'dnf -y -q install /root/packages/ghrunner-cli_*_fedora45_*.rpm && ghrunner version'
docker cp "$root/.github/scripts/acceptance.py" "$host:/opt/acceptance.py"
docker exec "$host" chmod 644 /opt/acceptance.py

docker exec -u manager -w /home/manager -e HOME=/home/manager \
    -e GH_TOKEN -e ACCEPTANCE_APP_ID -e ACCEPTANCE_APP_KEY -e ACCEPTANCE_INSTALLATION_ID "$host" \
    dbus-run-session -- bash -c '
        export XDG_DATA_HOME=$HOME/.local/share
        mkdir -p -m 700 "$XDG_DATA_HOME"
        printf %s acceptance-keyring | gnome-keyring-daemon --unlock --components=secrets >/dev/null
        python3 -I /opt/acceptance.py --cli /usr/bin/ghrunner --repo "$1" --prefix "$2" --evidence "$HOME/evidence" --suite "$3"' \
    _ "$repository" "$prefix" "$suite"
