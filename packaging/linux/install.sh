#!/usr/bin/env bash
# Installs Lifeline as a systemd service.
# Run it from the extracted release folder:   sudo ./install.sh
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Please run with sudo:  sudo ./install.sh" >&2
  exit 1
fi
here="$(cd "$(dirname "$0")" && pwd)"

if ! command -v nmcli >/dev/null 2>&1; then
  echo "warning: nmcli (NetworkManager) not found. Lifeline will monitor the" >&2
  echo "         connection but can't revive Wi-Fi without it." >&2
fi

install -m 0755 "$here/lifeline" /usr/local/bin/lifeline
install -m 0644 "$here/lifeline.service" /etc/systemd/system/lifeline.service
systemctl daemon-reload
systemctl enable lifeline >/dev/null
systemctl restart lifeline

sleep 3
/usr/local/bin/lifeline status || true

cat <<MSG

Lifeline is installed and starts at boot.

  Status      lifeline status
  Logs        journalctl -u lifeline -f
  Settings    /var/lib/lifeline/config.toml (reloads automatically)
  Dashboard   http://127.0.0.1:7878
              from your laptop:  ssh -L 7878:127.0.0.1:7878 $(hostname)
              or over Tailscale: sudo tailscale serve --bg 7878
  Uninstall   sudo ./uninstall.sh
MSG
