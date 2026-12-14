#!/usr/bin/env bash
# Removes the Lifeline service.  sudo ./uninstall.sh [--purge]
# --purge also deletes settings and logs in /var/lib/lifeline.
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Please run with sudo:  sudo ./uninstall.sh" >&2
  exit 1
fi
systemctl disable --now lifeline 2>/dev/null || true
rm -f /etc/systemd/system/lifeline.service /usr/local/bin/lifeline
systemctl daemon-reload
if [ "${1:-}" = "--purge" ]; then
  rm -rf /var/lib/lifeline
  echo "Lifeline removed, including its settings and logs."
else
  echo "Lifeline removed. Settings and logs are kept in /var/lib/lifeline (use --purge to delete them)."
fi
