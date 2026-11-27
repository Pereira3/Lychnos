#!/usr/bin/env bash
# Runs as root inside the dedicated "local-ai" WSL distro. Called by setup.ps1.
#   setup-wsl.sh init              -> enable systemd (distro must be restarted afterwards)
#   setup-wsl.sh install <cpu|nvidia> -> install Docker Engine (+ NVIDIA toolkit) and pull images
# Everything installed here lives inside the distro and disappears when it is unregistered.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$ROOT"
dc() { bash "$ROOT/app/scripts/dc.sh" "$@"; }

phase="${1:-}"
mode="${2:-cpu}"
log() { echo "  -> $*"; }

case "$phase" in
  init)
    cat > /etc/wsl.conf <<'EOF'
[boot]
systemd=true

[user]
default=root
EOF
    log "systemd enabled"
    ;;

  install)
    if [ "$(ps -p 1 -o comm=)" != "systemd" ]; then
      echo "ERROR: systemd is not running in the distro." >&2
      exit 1
    fi
    export DEBIAN_FRONTEND=noninteractive

    log "Updating package lists"
    apt-get update -qq
    apt-get install -y -qq ca-certificates curl gnupg >/dev/null

    if ! command -v docker >/dev/null 2>&1; then
      log "Installing Docker Engine"
      install -m 0755 -d /etc/apt/keyrings
      curl -fsSL https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc
      chmod a+r /etc/apt/keyrings/docker.asc
      echo "deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu $(. /etc/os-release && echo "$VERSION_CODENAME") stable" \
        > /etc/apt/sources.list.d/docker.list
      apt-get update -qq
      apt-get install -y -qq docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin >/dev/null
    else
      log "Docker already installed"
    fi
    systemctl enable --now docker >/dev/null 2>&1

    if [ "$mode" = "nvidia" ]; then
      if [ ! -e /usr/lib/wsl/lib/nvidia-smi ]; then
        echo "ERROR: NVIDIA GPU not visible inside WSL. Update the NVIDIA driver on Windows and run Setup again." >&2
        exit 1
      fi
      if ! command -v nvidia-ctk >/dev/null 2>&1; then
        log "Installing NVIDIA Container Toolkit"
        curl -fsSL https://nvidia.github.io/libnvidia-container/gpgkey \
          | gpg --batch --yes --dearmor -o /usr/share/keyrings/nvidia-container-toolkit-keyring.gpg
        curl -fsSL https://nvidia.github.io/libnvidia-container/stable/deb/nvidia-container-toolkit.list \
          | sed 's#deb https://#deb [signed-by=/usr/share/keyrings/nvidia-container-toolkit-keyring.gpg] https://#g' \
          > /etc/apt/sources.list.d/nvidia-container-toolkit.list
        apt-get update -qq
        apt-get install -y -qq nvidia-container-toolkit >/dev/null
      fi
      nvidia-ctk runtime configure --runtime=docker >/dev/null
      systemctl restart docker
      log "GPU: $(/usr/lib/wsl/lib/nvidia-smi --query-gpu=name --format=csv,noheader | head -n1)"
    fi

    log "Downloading container images (several GB the first time)"
    dc pull
    log "Done"
    ;;

  *)
    echo "usage: $0 init | install <cpu|nvidia>" >&2
    exit 2
    ;;
esac
