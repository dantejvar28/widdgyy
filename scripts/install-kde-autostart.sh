#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"

DESKTOP_SRC="${ROOT_DIR}/packaging/kde/widdgyy.desktop"
UNIT_SRC="${ROOT_DIR}/packaging/systemd/widdgyy.service"

CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
AUTOSTART_DIR="${CONFIG_HOME}/autostart"
AUTOSTART_FILE="${AUTOSTART_DIR}/widdgyy.desktop"
UNIT_DIR="${CONFIG_HOME}/systemd/user"
UNIT_FILE="${UNIT_DIR}/widdgyy.service"

usage() {
  cat <<'EOF'
Usage:
  ./scripts/install-kde-autostart.sh install [--systemd]
  ./scripts/install-kde-autostart.sh uninstall
  ./scripts/install-kde-autostart.sh --help

Modes:
  install    Install the KDE autostart entry for the current user
             (~/.config/autostart/widdgyy.desktop, or $XDG_CONFIG_HOME).
  install --systemd
             Install the optional systemd user unit instead of relying on the
             KDE autostart entry (~/.config/systemd/user/widdgyy.service).
             The unit is NOT enabled; the script prints the enable command.
  uninstall  Remove the autostart entry and, if present, the systemd user unit.

Notes:
  - Per-user only: this script refuses to run as root and never calls sudo.
  - Changes take effect at the next login. Do not enable the systemd unit and
    keep the .desktop entry installed at the same time.
  - The installer resolves the absolute path of widdgyy and writes it into
    Exec/ExecStart, because the Plasma session PATH usually omits ~/.local/bin.
EOF
}

die() {
  echo "Error: $*" >&2
  exit 1
}

require_user() {
  if [[ "${EUID}" -eq 0 ]]; then
    die "do not run this script as root; it installs into the user's config directory."
  fi
}

require_source() {
  local file="$1"
  [[ -f "${file}" ]] || die "missing packaging file: ${file}"
}

resolve_binary() {
  command -v widdgyy 2>/dev/null || true
}

warn_if_binary_missing() {
  if [[ -z "$(resolve_binary)" ]]; then
    echo "Warning: 'widdgyy' is not in PATH right now." >&2
    echo "         Install it first (./scripts/install-local-cli.sh), then rerun this" >&2
    echo "         script so the absolute path can be written into the entry." >&2
  fi
}

install_autostart() {
  require_source "${DESKTOP_SRC}"
  require_user
  warn_if_binary_missing

  if [[ -f "${AUTOSTART_FILE}" ]] && ! cmp -s "${DESKTOP_SRC}" "${AUTOSTART_FILE}"; then
    echo "Replacing existing autostart entry: ${AUTOSTART_FILE}"
  fi

  install -Dm644 "${DESKTOP_SRC}" "${AUTOSTART_FILE}"

  local binary
  binary="$(resolve_binary)"
  if [[ -n "${binary}" ]]; then
    # The Plasma session PATH usually omits ~/.local/bin, so Exec=widdgyy
    # would fail at login. Store the absolute path resolved here instead.
    local escaped="${binary//&/\\&}"
    sed -i "s|^Exec=widdgyy\$|Exec=${escaped}|" "${AUTOSTART_FILE}"
  fi

  echo "Installed: ${AUTOSTART_FILE}"
  echo "Widdgyy will start automatically after the Plasma desktop and panel at the next login."
  echo
  echo "Verify after logging in:"
  echo "  pgrep -a widdgyy"
  echo "Start it now without logging out:"
  echo "  widdgyy"
}

install_systemd_unit() {
  require_source "${UNIT_SRC}"
  require_user
  warn_if_binary_missing

  install -Dm644 "${UNIT_SRC}" "${UNIT_FILE}"

  if [[ ! -x /usr/bin/widdgyy ]]; then
    local binary
    binary="$(resolve_binary)"
    if [[ -n "${binary}" ]]; then
      # Local installs live in ~/.local/bin; systemd would not find them by
      # name, so rewrite ExecStart with the absolute path.
      local escaped="${binary//&/\\&}"
      sed -i "s|^ExecStart=/usr/bin/widdgyy\$|ExecStart=${escaped}|" "${UNIT_FILE}"
      echo "Adjusted ExecStart to ${binary}."
    else
      echo "Warning: /usr/bin/widdgyy does not exist and 'widdgyy' is not in PATH." >&2
      echo "         The unit's ExecStart will fail; install the package or edit ${UNIT_FILE}." >&2
    fi
  fi

  echo "Installed: ${UNIT_FILE}"
  echo "The unit was NOT enabled. To enable it:"
  echo "  systemctl --user daemon-reload"
  echo "  systemctl --user enable --now widdgyy.service"
  echo
  echo "Verify:"
  echo "  systemctl --user status widdgyy.service"
  echo "  pgrep -a widdgyy"
}

uninstall() {
  require_user

  local removed_any=false

  if [[ -f "${AUTOSTART_FILE}" ]]; then
    rm -f "${AUTOSTART_FILE}"
    echo "Removed: ${AUTOSTART_FILE}"
    removed_any=true
  fi

  if [[ -f "${UNIT_FILE}" ]]; then
    rm -f "${UNIT_FILE}"
    echo "Removed: ${UNIT_FILE}"
    echo "If the unit is enabled, disable and stop it before logging out:"
    echo "  systemctl --user disable --now widdgyy.service"
    echo "  systemctl --user daemon-reload"
    removed_any=true
  fi

  if [[ "${removed_any}" == false ]]; then
    echo "Nothing to remove: no autostart entry or systemd user unit installed."
    return
  fi

  echo "Stop a running instance with: pkill -x widdgyy"
  echo "Changes take effect at the next login."
}

main() {
  local mode="${1:-}"
  [[ $# -gt 0 ]] && shift

  case "${mode}" in
    -h|--help|help)
      usage
      ;;
    install)
      local use_systemd=false
      while [[ $# -gt 0 ]]; do
        case "$1" in
          --systemd) use_systemd=true ;;
          *) die "unknown install option: $1 (try --help)" ;;
        esac
        shift
      done
      if [[ "${use_systemd}" == true ]]; then
        install_systemd_unit
      else
        install_autostart
      fi
      ;;
    uninstall)
      if [[ $# -gt 0 ]]; then
        die "uninstall takes no options (try --help)"
      fi
      uninstall
      ;;
    "")
      usage
      exit 1
      ;;
    *)
      die "unknown mode: ${mode} (try --help)"
      ;;
  esac
}

main "$@"
