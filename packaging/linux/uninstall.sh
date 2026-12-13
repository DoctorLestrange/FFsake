#!/usr/bin/env bash
set -euo pipefail

if [[ "${1:-}" == "--system" || "${EUID:-$(id -u)}" -eq 0 ]]; then
  BIN_DIR="/usr/local/bin"
  DATA_DIR="/usr/local/share"
else
  BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
fi

rm -f "${BIN_DIR}/ffsake" \
      "${BIN_DIR}/ffsake-runner" \
      "${DATA_DIR}/applications/ffsake.desktop" \
      "${DATA_DIR}/applications/ffsake-runner.desktop" \
      "${DATA_DIR}/icons/hicolor/scalable/apps/ffsake.svg" \
      "${DATA_DIR}/icons/hicolor/512x512/apps/ffsake.png"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${DATA_DIR}/applications" >/dev/null 2>&1 || true
fi

echo "Uninstalled FFsake from ${BIN_DIR}."
