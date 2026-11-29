#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Daniel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Install or remove the optional KDE Plasma desktop-icons integration for
# widdgyy. This is a per-user operation: it never uses sudo and never changes
# Plasma settings, restarts plasmashell/KWin, or loads the KWin script.

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
DATA_HOME="${XDG_DATA_HOME:-${HOME:-}/.local/share}"

WALLPAPER_ID="com.github.widdgyy.transparent"
KWIN_ID="widdgyy-stacking"

WALLPAPER_SRC="${ROOT_DIR}/packaging/plasma/wallpapers/${WALLPAPER_ID}"
KWIN_SRC="${ROOT_DIR}/packaging/kwin/${KWIN_ID}"
WALLPAPER_DEST="${DATA_HOME}/plasma/wallpapers/${WALLPAPER_ID}"
KWIN_DEST="${DATA_HOME}/kwin/scripts/${KWIN_ID}"

usage() {
    cat <<'EOF'
Usage:
  ./scripts/install-kde-icons-integration.sh install
  ./scripts/install-kde-icons-integration.sh uninstall
  ./scripts/install-kde-icons-integration.sh status
  ./scripts/install-kde-icons-integration.sh --help

Commands:
  install    Copy the transparent Plasma wallpaper and the KWin stacking
             script into the current user's data directory. Prints the
             remaining manual steps; does not perform them.
  uninstall  Remove only the two integration directories installed by this
             script. Plasma settings and running processes are left alone.
  status     Show whether the files are installed and whether the KWin
             script is enabled in kwinrc.

This script is for Plasma 6.8+ on Wayland. It must run as the desktop user,
not as root. It never restarts plasmashell or KWin and never runs sudo.
EOF
}

fail() {
    printf 'error: %s\n' "$*" >&2
    exit 1
}

require_desktop_user() {
    if [[ "${EUID}" -eq 0 ]]; then
        fail "run this script as your desktop user, not as root (it installs per-user files)"
    fi
    if [[ -z "${HOME:-}" ]]; then
        fail "HOME is not set; cannot determine the per-user data directory"
    fi
    if [[ "${DATA_HOME}" != /* ]]; then
        fail "XDG_DATA_HOME must be an absolute path (got: ${DATA_HOME})"
    fi
}

check_sources() {
    [[ -f "${WALLPAPER_SRC}/metadata.json" ]] \
        || fail "missing wallpaper metadata: ${WALLPAPER_SRC}/metadata.json"
    [[ -f "${WALLPAPER_SRC}/contents/ui/main.qml" ]] \
        || fail "missing wallpaper QML: ${WALLPAPER_SRC}/contents/ui/main.qml"
    [[ -f "${KWIN_SRC}/metadata.json" ]] \
        || fail "missing KWin script metadata: ${KWIN_SRC}/metadata.json"
    [[ -f "${KWIN_SRC}/contents/code/main.js" ]] \
        || fail "missing KWin script: ${KWIN_SRC}/contents/code/main.js"
}

install_tree() {
    local source="$1"
    local destination="$2"
    local label="$3"

    [[ -d "${source}" ]] || fail "source package not found: ${source}"

    # Reinstall cleanly so stale files from an older version cannot remain.
    install -d -- "$(dirname -- "${destination}")"
    rm -rf -- "${destination}"
    cp -R -- "${source}" "${destination}"

    # These packages contain data only; keep them world-readable but not
    # executable, regardless of the checkout's umask.
    find "${destination}" -type d -exec chmod 0755 {} +
    find "${destination}" -type f -exec chmod 0644 {} +

    printf 'Installed %s: %s\n' "${label}" "${destination}"
}

remove_tree() {
    local destination="$1"
    local label="$2"

    case "${destination}" in
        "${DATA_HOME}/plasma/wallpapers/${WALLPAPER_ID}" | \
        "${DATA_HOME}/kwin/scripts/${KWIN_ID}")
            ;;
        *)
            fail "refusing to remove unexpected path: ${destination}"
            ;;
    esac

    if [[ -d "${destination}" ]]; then
        rm -rf -- "${destination}"
        printf 'Removed %s: %s\n' "${label}" "${destination}"
    else
        printf 'Not installed (%s): %s\n' "${label}" "${destination}"
    fi
}

print_manual_steps() {
    cat <<EOF
Per-user files are installed. This script did not change Plasma settings,
did not restart plasmashell or KWin, and did not load the KWin script.

Manual steps (perform these yourself):

  1. Select the transparent wallpaper on every screen and in every Activity:
       right-click the desktop -> "Configure Desktop and Wallpaper..."
       -> Wallpaper type: "Widdgyy Transparent"
     In System Settings the same choice is under
     "Appearance & Style" -> "Wallpaper" (choose each screen first).
     Repeat this for every screen and Activity that should use the
     integration.

  2. Restart plasmashell exactly once:
       systemctl --user restart plasma-plasmashell.service
     Why: the Plasma desktop is an already-created Qt/layer-shell window with
     an opaque black clear colour. The wallpaper's transparency binding can
     only take effect when that window is recreated with an alpha-capable
     surface; a running plasmashell cannot convert the existing one. This is
     a one-time step after installing or updating the wallpaper plugin. The
     wallpaper selection and the KWin script setting persist across it.

  3. Enable the KWin script:
       System Settings -> Window Management -> KWin Scripts
       -> enable "Widdgyy Desktop Stacking" -> Apply.
     It takes effect immediately and reapplies itself when windows or
     plasmashell are restarted. It does not need a KWin restart.

  4. Start widdgyy with Layer::Background and the "widdgyy" namespace:
       widdgyy --layer background --namespace widdgyy
     This branch's Phase 0 CLI provides those options (verify with
     "widdgyy --help"). The default KDE mode (Bottom layer, "desktop"
     namespace) is NOT compatible with this integration: it sits above the
     Plasma desktop window and covers the icons. The transparent wallpaper
     alone would leave a black desktop behind the icons.

Rollback:
  1. Select a normal wallpaper on every screen and Activity.
  2. Disable "Widdgyy Desktop Stacking" in System Settings -> KWin Scripts.
  3. Run: ${SCRIPT_DIR}/install-kde-icons-integration.sh uninstall
  4. Restart plasmashell once and restart widdgyy (or log out and back in).
     Disabling a KWin script does not remove constraints it already created;
     KWin drops them when either window closes. Restarting plasmashell
     destroys the desktop windows, and restarting widdgyy destroys its layer
     surface, which clears the remaining constraints.
EOF
}

print_uninstall_steps() {
    cat <<EOF
Remaining manual cleanup (not performed by this script):

  1. If any screen or Activity still uses "Widdgyy Transparent", select a
     normal wallpaper there. Removing the plugin while it is selected makes
     Plasma fall back after its desktop window is recreated.
  2. Disable "Widdgyy Desktop Stacking" in
     System Settings -> Window Management -> KWin Scripts.
  3. Restart plasmashell once so the transparent desktop window is replaced:
       systemctl --user restart plasma-plasmashell.service
  4. Restart widdgyy (or log out and back in) so KWin drops any stacking
     constraints that still reference the running layer surface. Then start
     widdgyy normally, without the Background-layer override, to return to
     the default KDE mode.
EOF
}

show_status() {
    if [[ -f "${WALLPAPER_DEST}/metadata.json" ]]; then
        printf 'Wallpaper plugin: installed (%s)\n' "${WALLPAPER_DEST}"
    else
        printf 'Wallpaper plugin: not installed (%s)\n' "${WALLPAPER_DEST}"
    fi

    if [[ -f "${KWIN_DEST}/contents/code/main.js" ]]; then
        printf 'KWin script:      installed (%s)\n' "${KWIN_DEST}"
    else
        printf 'KWin script:      not installed (%s)\n' "${KWIN_DEST}"
    fi

    if command -v kreadconfig6 >/dev/null 2>&1; then
        local enabled
        enabled="$(kreadconfig6 --file kwinrc --group Plugins \
            --key "${KWIN_ID}Enabled" 2>/dev/null || true)"
        case "${enabled}" in
            true) printf 'KWin enabled:     yes (kwinrc)\n' ;;
            false) printf 'KWin enabled:     no (kwinrc)\n' ;;
            *) printf 'KWin enabled:     unknown (not set in kwinrc)\n' ;;
        esac
    else
        printf 'KWin enabled:     unknown (kreadconfig6 not found)\n'
    fi
}

case "${1:-}" in
    install)
        require_desktop_user
        check_sources
        install_tree "${WALLPAPER_SRC}" "${WALLPAPER_DEST}" "wallpaper plugin"
        install_tree "${KWIN_SRC}" "${KWIN_DEST}" "KWin script"
        printf '\n'
        print_manual_steps
        ;;
    uninstall)
        require_desktop_user
        remove_tree "${WALLPAPER_DEST}" "wallpaper plugin"
        remove_tree "${KWIN_DEST}" "KWin script"
        printf '\n'
        print_uninstall_steps
        ;;
    status)
        show_status
        ;;
    -h | --help | help)
        usage
        ;;
    "")
        usage
        exit 2
        ;;
    *)
        fail "unknown command: ${1} (use --help)"
        ;;
esac
