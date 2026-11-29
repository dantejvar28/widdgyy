#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Daniel
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Read-only diagnostics for widdgyy on KDE Plasma 6 / Wayland.
#
# The only writes are a temporary KWin script and its directory, both removed
# on exit. Nothing in the Plasma configuration, kwinrc or autostart is touched.

set -euo pipefail

SCRIPT_NAME="kde-diagnose"
MARKER="WIDDGY-DIAG"
RUN_ID="widdgyy-diagnose-$$"
TMP_DIR=""
QDBUS=""
SCRIPT_LOADED=false

usage() {
  cat <<'EOF'
Usage:
  ./scripts/kde-diagnose.sh [--no-kwin-script]
  ./scripts/kde-diagnose.sh --help

Read-only checks for widdgyy on KDE Plasma 6.8+ / Wayland:

  - session variables (XDG_CURRENT_DESKTOP, XDG_SESSION_DESKTOP,
    KDE_FULL_SESSION, XDG_SESSION_TYPE, WAYLAND_DISPLAY, XDG_RUNTIME_DIR);
  - plasmashell and kwin_wayland versions;
  - wayland-info presence of zwlr_layer_shell_v1,
    wp_fractional_scale_manager_v1 and wp_viewporter;
  - kscreen-doctor -o output/scale summary (falls back to a message);
  - widdgyy process count and cmdline, plus the instance lock file;
  - optional KWin scripting dump of resourceClass, layer, windowType and
    desktopWindow for widdgyy (temporary script, unloaded on exit).

Options:
  --no-kwin-script  skip the temporary KWin script and journal lookup.
  --help            show this text.

Exit status:
  0  KDE Wayland session and all three protocol globals are present.
  1  not a KDE Wayland session, a protocol is missing, or the protocols
     could not be verified (for example wayland-info is not installed).

This script never uses sudo and must run as the desktop user.
EOF
}

say() {
  printf '%s\n' "$*"
}

section() {
  printf '\n== %s ==\n' "$*"
}

have() {
  command -v "$1" >/dev/null 2>&1
}

lowercase() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
}

cleanup() {
  if [[ "${SCRIPT_LOADED}" == true && -n "${QDBUS}" ]]; then
    "${QDBUS}" org.kde.KWin /Scripting \
      org.kde.kwin.Scripting.unloadScript "${RUN_ID}" >/dev/null 2>&1 || true
  fi
  if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
    rm -rf -- "${TMP_DIR}"
  fi
}

trap cleanup EXIT

PROBLEMS=()
WARNINGS=()

problem() {
  PROBLEMS+=("$*")
}

warning() {
  WARNINGS+=("$*")
}

SKIP_KWIN=false
for argument in "$@"; do
  case "${argument}" in
    -h|--help|help)
      usage
      exit 0
      ;;
    --no-kwin-script)
      SKIP_KWIN=true
      ;;
    *)
      printf 'error: unknown option: %s (try --help)\n' "${argument}" >&2
      exit 1
      ;;
  esac
done

if [[ "${EUID}" -eq 0 ]]; then
  printf 'error: run this script as your desktop user, not root (no sudo needed)\n' >&2
  exit 1
fi

say "widdgyy KDE Plasma diagnostics ($(date '+%Y-%m-%d %H:%M:%S'))"

# ---------------------------------------------------------------- session ---

section "Session"
for variable in \
  XDG_CURRENT_DESKTOP \
  XDG_SESSION_DESKTOP \
  KDE_FULL_SESSION \
  XDG_SESSION_TYPE \
  WAYLAND_DISPLAY \
  XDG_RUNTIME_DIR
do
  printf '  %-20s %s\n' "${variable}" "${!variable:-<unset>}"
done

desktop="${XDG_CURRENT_DESKTOP:-}:${XDG_SESSION_DESKTOP:-}"
if [[ -n "${KDE_FULL_SESSION:-}" ]] \
  || [[ "$(lowercase "${desktop}")" == *kde* ]] \
  || [[ "$(lowercase "${desktop}")" == *plasma* ]]
then
  say "  detected: KDE Plasma session"
else
  say "  detected: not KDE (no KDE marker in the session variables)"
  problem "not a KDE Plasma session; KDE mode will not be selected automatically"
fi

if [[ -z "${WAYLAND_DISPLAY:-}" ]]; then
  problem "WAYLAND_DISPLAY is unset; this does not look like a Wayland session"
fi
if [[ -n "${XDG_SESSION_TYPE:-}" && "${XDG_SESSION_TYPE}" != "wayland" ]]; then
  problem "XDG_SESSION_TYPE=${XDG_SESSION_TYPE}; widdgyy requires Wayland"
fi

# --------------------------------------------------------------- versions ---

section "Plasma / KWin versions"
for program in plasmashell kwin_wayland; do
  if have "${program}"; then
    version_line="$("${program}" --version 2>/dev/null | head -n 1 || true)"
    printf '  %-14s %s\n' "${program}" "${version_line:-<no version output>}"
  else
    printf '  %-14s not found in PATH\n' "${program}"
    warning "${program} not found in PATH; is this a Plasma install?"
  fi
done

if have kscreen-doctor; then
  say "  kscreen-doctor  available"
else
  say "  kscreen-doctor  not found (install 'kscreen' for the output summary)"
fi

# ------------------------------------------------------------- wayland-info --

section "Protocol globals (wayland-info)"
if have wayland-info; then
  if wayland_info="$(wayland-info 2>/dev/null)"; then
    missing_any=false
    for interface in \
      zwlr_layer_shell_v1 \
      wp_fractional_scale_manager_v1 \
      wp_viewporter
    do
      line="$(printf '%s\n' "${wayland_info}" | grep -F "interface: '${interface}'" | head -n 1 || true)"
      if [[ -n "${line}" ]]; then
        version="$(printf '%s\n' "${line}" | sed -n 's/.*version: *\([0-9][0-9]*\).*/\1/p')"
        printf '  %-34s present (version %s)\n' "${interface}" "${version:-?}"
      else
        printf '  %-34s MISSING\n' "${interface}"
        missing_any=true
      fi
    done
    if [[ "${missing_any}" == true ]]; then
      problem "one or more required protocol globals are missing (see above)"
    fi
  else
    say "  wayland-info failed; is WAYLAND_DISPLAY valid?"
    problem "could not query Wayland globals with wayland-info"
  fi
else
  say "  wayland-info not found; install 'wayland-utils' to verify the globals"
  problem "wayland-info is not installed, so layer-shell/fractional-scale/viewporter cannot be verified"
fi

# ------------------------------------------------------------ kscreen-doctor --

section "Outputs (kscreen-doctor -o)"
if have kscreen-doctor; then
  if raw_outputs="$(kscreen-doctor -o 2>&1)"; then
    clean_outputs="$(printf '%s\n' "${raw_outputs}" | sed 's/\x1b\[[0-9;]*m//g')"
    printf '%s\n' "${clean_outputs}" \
      | grep -E '^Output:|^[[:space:]]+(enabled|disabled|Geometry:|Scale:|Rotation:)' \
      || say "  (no parseable output; run 'kscreen-doctor -o' manually)"
    enabled_count="$(printf '%s\n' "${clean_outputs}" | grep -cE '^[[:space:]]*enabled$' || true)"
    say "  enabled outputs: ${enabled_count}"
    if [[ "${enabled_count}" -gt 1 ]]; then
      say "  note: this build renders a single layer surface (output = None);"
      say "        multi-output is Phase 2 in docs/KDE Plasma Support Plan.md"
    fi
  else
    say "  kscreen-doctor failed; run it manually for details"
  fi
else
  say "  unavailable; install 'kscreen' or read the scale in System Settings -> Display & Monitor"
fi

# ------------------------------------------------------- process and lock ----

section "widdgyy process"
process_count=0
if have pgrep; then
  process_count="$(pgrep -x widdgyy 2>/dev/null | wc -l | tr -d ' ' || true)"
fi
case "${process_count}" in
  0)
    say "  no widdgyy process is running"
    ;;
  1)
    say "  one widdgyy process is running:"
    pgrep -a -x widdgyy 2>/dev/null | sed 's/^/    /' || true
    ;;
  *)
    say "  ${process_count} widdgyy processes are running:"
    pgrep -a -x widdgyy 2>/dev/null | sed 's/^/    /' || true
    problem "${process_count} widdgyy processes; the single-instance guard should allow only one"
    ;;
esac

section "Instance lock"
lock_path="${XDG_RUNTIME_DIR:-}/widdgyy.lock"
if [[ -z "${XDG_RUNTIME_DIR:-}" ]]; then
  say "  XDG_RUNTIME_DIR is unset; cannot locate the lock file"
elif [[ ! -e "${lock_path}" ]]; then
  say "  ${lock_path} does not exist (no GUI instance has run in this session)"
else
  say "  ${lock_path} exists"
  if have flock; then
    if flock -n "${lock_path}" true 2>/dev/null; then
      say "  lock is free (the file is left behind after a clean exit)"
    else
      say "  lock is held by a running instance"
    fi
  fi
fi

# --------------------------------------------------------- KWin window dump --

section "KWin window dump"
if [[ "${SKIP_KWIN}" == true ]]; then
  say "  skipped (--no-kwin-script)"
else
  if have qdbus6; then
    QDBUS="qdbus6"
  elif have qdbus; then
    QDBUS="qdbus"
  else
    say "  qdbus6 not found; skipping (window state can be inspected in 'wm console')"
  fi

  scripting_ok=false
  if [[ -n "${QDBUS}" ]]; then
    if "${QDBUS}" org.kde.KWin /Scripting 2>/dev/null | grep -q 'loadScript'; then
      scripting_ok=true
    else
      say "  org.kde.KWin /Scripting is not available; skipping the window dump"
    fi
  fi

  if [[ "${scripting_ok}" == true ]]; then
    if ! have journalctl; then
      say "  journalctl not found; skipping the journal lookup"
    else
      TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/widdgyy-kde-diagnose.XXXXXX")"
      cat > "${TMP_DIR}/widdgyy-diagnose.js" <<'JSEOF'
var marker = "WIDDGY-DIAG";

function typeName(value) {
    var names = {
        0: "Normal", 1: "Desktop", 2: "Dock", 3: "Toolbar", 4: "Menu",
        5: "Utility", 6: "Splash", 7: "Dialog", 8: "DropdownMenu",
        9: "PopupMenu", 10: "Tooltip", 11: "Notification",
        12: "CriticalNotification", 13: "OnScreenDisplay", 14: "ComboBox",
        15: "DNDIcon"
    };
    return names[value] || ("type" + value);
}

function isWiddgyy(window) {
    var cls = String(window.resourceClass || "").toLowerCase();
    var name = String(window.resourceName || "").toLowerCase();
    return cls.indexOf("widdgyy") !== -1 || name.indexOf("widdgyy") !== -1;
}

var windows = (typeof workspace.windowList === "function")
    ? workspace.windowList()
    : workspace.clientList();
var found = 0;
for (var i = 0; i < windows.length; i++) {
    var window = windows[i];
    if (!isWiddgyy(window)) {
        continue;
    }
    found += 1;
    console.log(marker + "|class=" + window.resourceClass
        + "|name=" + window.resourceName
        + "|layer=" + window.layer
        + "|windowType=" + window.windowType + " (" + typeName(window.windowType) + ")"
        + "|desktopWindow=" + window.desktopWindow
        + "|caption=" + window.caption);
}
if (found === 0) {
    console.log(marker + "|no widdgyy window found");
}
JSEOF

      since="$(date '+%Y-%m-%d %H:%M:%S')"
      if "${QDBUS}" org.kde.KWin /Scripting \
        org.kde.kwin.Scripting.loadScript \
        "${TMP_DIR}/widdgyy-diagnose.js" "${RUN_ID}" >/dev/null 2>&1
      then
        SCRIPT_LOADED=true
        "${QDBUS}" org.kde.KWin /Scripting \
          org.kde.kwin.Scripting.start >/dev/null 2>&1 || true
        sleep 1
        dump_lines="$(
          journalctl --user -b --since "${since}" --no-pager 2>/dev/null \
            | grep -F "${MARKER}|" \
            | sed "s/.*${MARKER}|//" \
            || true
        )"
        if [[ -n "${dump_lines}" ]]; then
          printf '%s\n' "${dump_lines}" | sed 's/^/  /'
        else
          say "  no dump line reached the user journal; inspect 'wm console' instead"
        fi
      else
        say "  could not load the temporary KWin script; skipping the window dump"
      fi
    fi
  fi
fi

say "  (KWin layers: 0=Desktop, 1=Below, 2=Normal, 3=Above;"
say "   expected normal KDE mode: widdgyy layer=1, windowType=Desktop)"

# ----------------------------------------------------------------- summary ---

section "Summary"
if [[ "${#WARNINGS[@]}" -gt 0 ]]; then
  for item in "${WARNINGS[@]}"; do
    say "  WARN: ${item}"
  done
fi

if [[ "${#PROBLEMS[@]}" -eq 0 ]]; then
  say "  OK: KDE Wayland session with layer-shell, fractional-scale and viewporter."
  say "  Multi-output build: one layer surface per output, created at startup and on hotplug."
  exit 0
fi

for item in "${PROBLEMS[@]}"; do
  say "  FAIL: ${item}"
done
say "  See docs/KDE Plasma.md (Troubleshooting) for next steps."
exit 1
