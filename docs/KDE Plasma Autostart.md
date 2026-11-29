# KDE Plasma Autostart

Status: draft · 2026-11-28 · applies to KDE Plasma 6.8+ on Wayland.

Widdgyy runs as a `wlr-layer-shell` background surface. On Plasma, KWin derives
the window type from the layer namespace: with the default KDE namespace
(`desktop`) the surface becomes a Desktop window in the Below layer, under
normal windows and above the wallpaper. For that classification to be stable,
widdgyy must map its surface **after** plasmashell has created the desktop and
panel. Starting earlier can place the surface above normal windows, hide it
behind the wallpaper, or make it disappear when plasmashell restarts.

Two launch paths are provided; use one, not both:

| Path | File | Enable with |
| --- | --- | --- |
| KDE autostart (recommended) | `packaging/kde/widdgyy.desktop` | XDG autostart, phase 2 |
| systemd user unit (optional) | `packaging/systemd/widdgyy.service` | `systemctl --user` |

The AUR package does not install either one by default. Autostart stays an
explicit, per-user, opt-in step so that headless/Hyprland installs are not
affected.

## Prerequisites

- Plasma 6.8+ running a Wayland session (`XDG_SESSION_TYPE=wayland`).
- `widdgyy` installed. `scripts/install-local-cli.sh` puts it in
  `~/.local/bin`; `/usr/bin/widdgyy` comes from the package.
  The installer resolves the absolute path and writes it into the entry,
  because the Plasma session `PATH` usually does not include `~/.local/bin`.
- A build that includes the single-instance guard (Phase 0, flock on
  `$XDG_RUNTIME_DIR/widdgyy.lock`) — see the warning below.

## Install: KDE autostart (recommended)

```bash
./scripts/install-kde-autostart.sh install
```

This copies the desktop entry to `${XDG_CONFIG_HOME:-$HOME/.config}/autostart/widdgyy.desktop`
and resolves the binary to an absolute path. The entry contains:

```ini
Exec=/home/<user>/.local/bin/widdgyy
NoDisplay=true
OnlyShowIn=KDE;
X-KDE-autostart-after=panel
X-KDE-autostart-phase=2
```

`X-KDE-autostart-after=panel` and phase 2 make KDE start widdgyy after the
desktop and panel are up. `OnlyShowIn=KDE` keeps the entry inert in other
desktops, and `NoDisplay=true` hides it from application menus.

The change takes effect at the next login. To start it immediately without
logging out, run `widdgyy` once (only if the single-instance guard is present).

Manual equivalent:

```bash
install -Dm644 packaging/kde/widdgyy.desktop \
  "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/widdgyy.desktop"
# then replace Exec=widdgyy with the absolute path:
sed -i "s|^Exec=widdgyy$|Exec=$(command -v widdgyy)|" \
  "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/widdgyy.desktop"
```

## Install: systemd user unit (optional)

For users who prefer systemd to own the process lifecycle:

```bash
./scripts/install-kde-autostart.sh install --systemd
systemctl --user daemon-reload
systemctl --user enable --now widdgyy.service
```

The script only installs `${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/widdgyy.service`
and prints the enable command; it never enables or starts the unit itself.

The unit orders itself correctly and restarts on crashes:

```ini
After=graphical-session.target plasma-plasmashell.service
Wants=plasma-plasmashell.service
PartOf=graphical-session.target
WantedBy=graphical-session.target
Environment=WIDDGY_PLATFORM=kde
ExecStart=/usr/bin/widdgyy
Restart=on-failure
RestartSec=2
```

For a local `~/.local/bin` install the installer rewrites `ExecStart` to the
resolved absolute path; `/usr/bin/widdgyy` is kept when the package provides
it.

`WIDDGY_PLATFORM=kde` is set because systemd user units do not inherit the full
Plasma session environment. If your binary predates that override, detection
from the session environment is used instead. Do not keep the XDG autostart
entry installed while the unit is enabled: both would launch widdgyy, and only
the single-instance guard prevents a duplicate surface.

## Verify

```bash
# Only when using the systemd unit:
systemctl --user status widdgyy.service

# Either path: exactly one process, with its arguments
pgrep -a widdgyy
```

Expected: one process. After login, widdgyy must render the wallpaper below
normal windows and above the Plasma wallpaper, stay visible with "Show Desktop"
(`Meta+D`), and leave right-click on the desktop working (Plasma menu).

Useful checks:

```bash
# Is the entry installed?
ls -l "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/widdgyy.desktop"

# Is this a KDE session (OnlyShowIn=KDE)?
echo "${XDG_CURRENT_DESKTOP:-}"

# Does the entry parse?
desktop-file-validate "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/widdgyy.desktop"
```

## Logs

Run manually with debug logging:

```bash
RUST_LOG=widdgyy=debug widdgyy
```

For the systemd unit, add a drop-in so the setting survives restarts:

```bash
systemctl --user edit widdgyy.service
# [Service]
# Environment=RUST_LOG=widdgyy=debug

systemctl --user restart widdgyy.service
journalctl --user -u widdgyy.service -b --no-pager
```

For the XDG autostart path, KDE captures the process output in the journal; if
it is not there, stop the instance and rerun the command above to reproduce at
login time.

## Stop, disable, uninstall

Stop the running instance:

```bash
pkill -x widdgyy
```

Disable the systemd unit (keeps the file):

```bash
systemctl --user disable --now widdgyy.service
```

Remove everything the script installed (autostart entry and unit file):

```bash
./scripts/install-kde-autostart.sh uninstall
```

If the unit was enabled, disable it first as shown above, then
`systemctl --user daemon-reload`. Changes take effect at the next login; the
current session keeps running until stopped.

## Recovery

- **Wallpaper gone after a plasmashell restart**: widdgyy in the Bottom layer
  normally survives because it is above the recreated desktop. If it does not,
  restart it (`widdgyy`, or `systemctl --user restart widdgyy.service`).
- **Plasma misbehaving after installing**: disable autostart with
  `./scripts/install-kde-autostart.sh uninstall`, then restart the shell with
  `systemctl --user restart plasma-plasmashell` (or log out and back in).
- **Nothing starts at login**: confirm `command -v widdgyy`, confirm the
  session is Plasma (`OnlyShowIn=KDE;`), and validate the desktop file with
  `desktop-file-validate`.
- **Unit is skipped as "condition failed"**: the unit requires
  `XDG_SESSION_TYPE=wayland` in the systemd user manager environment. Import it
  (`systemctl --user import-environment XDG_SESSION_TYPE`) or drop the
  `ConditionEnvironment` line with `systemctl --user edit widdgyy.service`.

## Warning: do not combine autostart with a manual launch without the guard

Autostart plus a manual `widdgyy` launch is only safe when the build has the
Phase 0 single-instance guard (flock on
`$XDG_RUNTIME_DIR/widdgyy.lock`); the second process must exit cleanly instead
of stacking a second layer surface. Older builds have no guard: two surfaces
render on top of each other, flicker, and duplicate GPU/video work. With such a
build, choose exactly one path — either the autostart entry/unit **or** manual
launches — and check after each launch:

```bash
pgrep -c -x widdgyy   # must print 1
```
