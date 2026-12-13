#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

if [[ "${1:-}" == "--system" || "${EUID:-$(id -u)}" -eq 0 ]]; then
  BIN_DIR="/usr/local/bin"
  DATA_DIR="/usr/local/share"
else
  BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
fi

BIN_PATH="${BIN_DIR}/ffsake"
RUNNER_BIN_PATH="${BIN_DIR}/ffsake-runner"
APP_DIR="${DATA_DIR}/applications"
ICON_SVG_DIR="${DATA_DIR}/icons/hicolor/scalable/apps"
ICON_PNG_DIR="${DATA_DIR}/icons/hicolor/512x512/apps"

mkdir -p "${BIN_DIR}" "${APP_DIR}" "${ICON_SVG_DIR}" "${ICON_PNG_DIR}"

install -m 0755 "${SCRIPT_DIR}/FFsake" "${BIN_PATH}"
install -m 0755 "${SCRIPT_DIR}/ffsake-runner" "${RUNNER_BIN_PATH}"
install -m 0644 "${SCRIPT_DIR}/assets/ffsake.svg" "${ICON_SVG_DIR}/ffsake.svg"
install -m 0644 "${SCRIPT_DIR}/assets/ffsake.png" "${ICON_PNG_DIR}/ffsake.png"

sed "s|^Exec=.*|Exec=${BIN_PATH} %F|" "${SCRIPT_DIR}/ffsake.desktop" > "${APP_DIR}/ffsake.desktop"
sed "s|^Exec=.*|Exec=${RUNNER_BIN_PATH}|" "${SCRIPT_DIR}/ffsake-runner.desktop" > "${APP_DIR}/ffsake-runner.desktop"
chmod 0644 "${APP_DIR}/ffsake.desktop" "${APP_DIR}/ffsake-runner.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${DATA_DIR}/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed FFsake to ${BIN_PATH} and FFsake Runner to ${RUNNER_BIN_PATH}"
if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
  echo "Note: add ${BIN_DIR} to your PATH to launch 'ffsake' from the terminal."
fi
