#!/usr/bin/env bash
# nubit-hardware-agent installer — Linux & macOS
# Usage: curl -fsSL https://raw.githubusercontent.com/nubitio/nubit-hardware-agent/main/install.sh | bash
set -euo pipefail

REPO="nubitio/nubit-hardware-agent"
BINARY="nubit-hardware-agent"
INSTALL_DIR="/usr/local/bin"
CONFIG_DIR="${HOME}/.config/nubit-hardware-agent"
# Names earlier releases shipped under. Their services are stopped and their config is
# carried over; newest first.
LEGACY_NAMES="efact-hardware-agent efact-printer-agent"

info()  { printf '\033[0;34m[nubit-hardware-agent]\033[0m %s\n' "$*"; }
ok()    { printf '\033[0;32m[nubit-hardware-agent]\033[0m %s\n' "$*"; }
err()   { printf '\033[0;31m[nubit-hardware-agent]\033[0m %s\n' "$*" >&2; exit 1; }

need() { command -v "$1" &>/dev/null || err "Required tool not found: $1"; }
need curl
need tar

OS="$(uname -s)"
ARCH="$(uname -m)"

case "${OS}" in
  Linux)
    case "${ARCH}" in
      x86_64) ASSET="nubit-hardware-agent-linux-x86_64.tar.gz" ;;
      *)      err "Unsupported architecture: ${ARCH}" ;;
    esac
    ;;
  Darwin)
    case "${ARCH}" in
      x86_64)  ASSET="nubit-hardware-agent-macos-x86_64.tar.gz" ;;
      arm64)   ASSET="nubit-hardware-agent-macos-arm64.tar.gz" ;;
      *)       err "Unsupported architecture: ${ARCH}" ;;
    esac
    ;;
  *) err "Unsupported OS: ${OS}" ;;
esac

if [ "${OS}" = "Linux" ]; then
  if ! ldconfig -p 2>/dev/null | grep -q 'libayatana-appindicator3\|libappindicator3'; then
    info "libappindicator3 not found — attempting to install..."
    if command -v apt-get &>/dev/null; then
      sudo apt-get install -y libayatana-appindicator3-1 2>/dev/null \
        || sudo apt-get install -y libappindicator3-1
    elif command -v dnf &>/dev/null; then
      sudo dnf install -y libappindicator-gtk3
    elif command -v pacman &>/dev/null; then
      sudo pacman -S --noconfirm libappindicator-gtk3
    else
      err "Cannot install libappindicator3 automatically. Please install it manually and re-run this script."
    fi
    ok "libappindicator3 installed."
  fi
fi

info "Fetching latest release..."
# The tag comes from the redirect of the releases page, not from api.github.com: the API
# allows 60 anonymous requests an hour per IP, which a shared connection soon runs out of.
TAG="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/${REPO}/releases/latest" \
  | sed -n 's|.*/releases/tag/||p')"

if [ -n "${TAG}" ]; then
  info "Latest release: ${TAG}"
  DOWNLOAD_URL="https://github.com/${REPO}/releases/download/${TAG}/${ASSET}"
else
  TAG="(latest)"
  DOWNLOAD_URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
fi

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

info "Downloading ${ASSET}..."
curl -fsSL "${DOWNLOAD_URL}" -o "${TMP}/${ASSET}" \
  || err "Could not download ${DOWNLOAD_URL}"

# Check the archive against the checksums published with the release. Releases up to
# v0.5.3 have no checksum file.
if curl -fsSL "${DOWNLOAD_URL%/*}/SHA256SUMS" -o "${TMP}/SHA256SUMS" 2>/dev/null; then
  EXPECTED="$(awk -v f="${ASSET}" '$2 == f || $2 == "*" f { print $1 }' "${TMP}/SHA256SUMS")"
  if command -v sha256sum &>/dev/null; then
    ACTUAL="$(sha256sum "${TMP}/${ASSET}" | awk '{ print $1 }')"
  else
    ACTUAL="$(shasum -a 256 "${TMP}/${ASSET}" | awk '{ print $1 }')"
  fi
  if [ -z "${EXPECTED}" ] || [ "${EXPECTED}" != "${ACTUAL}" ]; then
    err "Checksum mismatch for ${ASSET}: the download is incomplete or was altered."
  fi
  ok "Checksum verified."
else
  info "This release has no checksum file; skipping verification."
fi

tar -xzf "${TMP}/${ASSET}" -C "${TMP}"

if [ -w "${INSTALL_DIR}" ]; then
  install -m 755 "${TMP}/${BINARY}" "${INSTALL_DIR}/${BINARY}"
else
  info "Installing to ${INSTALL_DIR} (sudo required)..."
  sudo install -m 755 "${TMP}/${BINARY}" "${INSTALL_DIR}/${BINARY}"
fi

mkdir -p "${CONFIG_DIR}"

if [ ! -f "${CONFIG_DIR}/config.toml" ]; then
  for legacy in ${LEGACY_NAMES}; do
    if [ -f "${HOME}/.config/${legacy}/config.toml" ]; then
      cp "${HOME}/.config/${legacy}/config.toml" "${CONFIG_DIR}/config.toml"
      info "Migrated config from ${HOME}/.config/${legacy}/config.toml"
      break
    fi
  done
  if [ ! -f "${CONFIG_DIR}/config.toml" ]; then
    cp "${TMP}/config.toml" "${CONFIG_DIR}/config.toml"
    info "Default config written to ${CONFIG_DIR}/config.toml"
  fi
fi

if [ -f "${TMP}/config.toml.example" ]; then
  cp "${TMP}/config.toml.example" "${CONFIG_DIR}/config.toml.example"
  ok "Reference config: ${CONFIG_DIR}/config.toml.example"
fi

setup_systemd() {
  SERVICE_FILE="${HOME}/.config/systemd/user/nubit-hardware-agent.service"
  mkdir -p "$(dirname "${SERVICE_FILE}")"
  cat > "${SERVICE_FILE}" <<EOF
[Unit]
Description=Nubit Hardware Agent
After=network.target

[Service]
ExecStart=${INSTALL_DIR}/${BINARY}
# The agent exits with an error code to be restarted ("Reiniciar agente"), and when the
# desktop is not ready for a tray icon yet. "Salir" exits cleanly and stays stopped.
Environment=NUBIT_HARDWARE_AGENT_SUPERVISED=1
Restart=on-failure
RestartSec=2

[Install]
WantedBy=default.target
EOF
  for legacy in ${LEGACY_NAMES}; do
    systemctl --user disable --now "${legacy}" 2>/dev/null || true
    rm -f "${HOME}/.config/systemd/user/${legacy}.service"
  done
  systemctl --user daemon-reload
  systemctl --user enable --now nubit-hardware-agent
  ok "systemd user service enabled and started."
}

setup_launchagent() {
  PLIST="${HOME}/Library/LaunchAgents/io.nubit.nubit-hardware-agent.plist"
  LABEL="io.nubit.nubit-hardware-agent"
  DOMAIN="gui/$(id -u)"
  cat > "${PLIST}" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>${INSTALL_DIR}/${BINARY}</string>
  </array>
  <key>EnvironmentVariables</key>
  <dict>
    <key>NUBIT_HARDWARE_AGENT_SUPERVISED</key>
    <string>1</string>
  </dict>
  <key>RunAtLoad</key>
  <true/>
  <!-- Restarted after a crash or "Reiniciar agente" (error exit code); "Salir" stays stopped. -->
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ThrottleInterval</key>
  <integer>2</integer>
  <key>ProcessType</key>
  <string>Background</string>
  <key>StandardOutPath</key>
  <string>${HOME}/Library/Logs/nubit-hardware-agent/agent.log</string>
  <key>StandardErrorPath</key>
  <string>${HOME}/Library/Logs/nubit-hardware-agent/agent.log</string>
</dict>
</plist>
EOF

  for legacy in ${LEGACY_NAMES}; do
    launchctl bootout "${DOMAIN}/io.nubit.${legacy}" &>/dev/null || true
    rm -f "${HOME}/Library/LaunchAgents/io.nubit.${legacy}.plist"
  done
  launchctl bootout "${DOMAIN}"/"${LABEL}" &>/dev/null || true
  # bootout returns before the old service is gone; registering too soon fails with
  # "Bootstrap failed: 5: Input/output error".
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    launchctl print "${DOMAIN}/${LABEL}" &>/dev/null || break
    sleep 0.5
  done
  launchctl bootstrap "${DOMAIN}" "${PLIST}" 2>/dev/null \
    || { sleep 2; launchctl bootstrap "${DOMAIN}" "${PLIST}"; }
  launchctl kickstart -k "${DOMAIN}"/"${LABEL}"
  ok "LaunchAgent registered and started (no Dock icon)."
}

if [ "${OS}" = "Linux" ] && command -v systemctl &>/dev/null; then
  setup_systemd
elif [ "${OS}" = "Darwin" ]; then
  setup_launchagent
fi

ok "nubit-hardware-agent ${TAG} installed successfully."
ok "Agent running on http://127.0.0.1:8765"
ok "Panel: tray icon → Abrir panel"
ok "Config: ${CONFIG_DIR}/config.toml"