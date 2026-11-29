# KDE Plasma

Status: draft · 2026-11-28 · applies to KDE Plasma 6.8+ on Wayland.

Widdgyy has a dedicated KDE mode: instead of the wlroots background layer it
uses a `Layer::Bottom` surface with the `"desktop"` namespace, so KWin places
the wallpaper above Plasma's desktop window and below normal windows. This
guide covers install, behavior, scaling, autostart, the optional icons
integration and troubleshooting.

> **Single output in this build.** Widdgyy currently creates one layer surface
> with `output = None`; the compositor decides which output it lands on. On a
> multi-monitor desk the other outputs keep their normal Plasma wallpaper.
> Multi-output and hotplug are Phase 2/3 of the
> [KDE Plasma Support Plan](KDE%20Plasma%20Support%20Plan.md) and are **not**
> part of this build. See [Current limitations](#current-limitations).

## Requirements

- KDE Plasma 6.8 or newer (KWin 6.8+), Wayland session
  (`XDG_SESSION_TYPE=wayland`). Plasma 5.27 is not covered; see
  [Current limitations](#current-limitations).
- `zwlr_layer_shell_v1` — without it widdgyy exits with
  "wlr-layer-shell is not available on this compositor". GNOME/Mutter does not
  provide it.
- `wp_fractional_scale_manager_v1` and `wp_viewporter` for crisp 125%/150%
  output. Missing protocols are not fatal: widdgyy falls back to a 1:1 buffer,
  but text at a fractional scale will look soft.
- Rust 1.89+ to build from source, plus GStreamer and a Vulkan/OpenGL driver.
  See the [README requirements](../README.md#requirements).

KWin 6.8.3 advertises layer-shell v5, fractional-scale v1 and viewporter v1.

## Install

Build and install the local binary (no root):

```bash
cargo build --release
./scripts/install-local-cli.sh        # installs ~/.local/bin/widdgyy
```

Or build the Arch package through the local installer
(`/usr/bin/widdgyy`, assets in `/usr/share/widdgyy`):

```bash
./scripts/install-local-cli.sh package --noconfirm
```

The AUR package `widdgyy-git` provides the same binary. Autostart is **not**
installed by any package; enable it explicitly (see
[Autostart](#autostart)).

## Run

```bash
widdgyy
# or a specific scene
widdgyy --config ~/my-scene/config.py
```

Configuration is read from `~/.config/widdgyy/config.py`, falling back to
`~/.config/widdgyy/config.jsonc`; `styles.css` lives next to it. The path is
based on `$HOME` and does not follow `XDG_CONFIG_HOME`.

Only one GUI instance can run per user session. A second launch exits with
"another widdgyy instance is already running" instead of stacking a surface.
`--check-css`, `--dump-layout` and `--migrate-config` do not take the lock.

## KDE mode behavior

Detection is automatic: `WIDDGY_PLATFORM` wins when set, otherwise
`KDE_FULL_SESSION`, then a `kde` marker in `XDG_CURRENT_DESKTOP` or
`XDG_SESSION_DESKTOP` selects KDE. Everything else uses the wlroots path.

| Property | KDE default | wlroots default |
| --- | --- | --- |
| `--layer` | `bottom` | `background` |
| `--namespace` | `desktop` | `widdgyy` |

Why `Bottom` + `"desktop"`:

- KWin maps the Background layer to the same layer as plasmashell's desktop
  window, so a Background surface can be hidden by the opaque Plasma
  wallpaper.
- The Bottom layer (`BelowLayer` in KWin) sits above the Plasma desktop window
  and below normal application windows. `Meta+D` ("Show Desktop") therefore
  leaves widdgyy visible.
- The `"desktop"` namespace makes KWin classify the surface as a desktop-type
  window instead of a normal one, which keeps that stacking stable across
  workspace switches.
- The surface keeps an empty input region, so right-click and desktop input
  pass through to Plasma. The Plasma panel is in the Above layer and stays on
  top of widdgyy.

### Desktop icons caveat

Plasma draws the wallpaper and desktop icons in the same desktop window. The
KDE default puts widdgyy **above** that window, so visible desktop icons or
FolderView widgets are covered by the wallpaper. Putting widdgyy below it
instead hides the wallpaper behind Plasma's opaque background. The default KDE
mode is therefore intended for desktops without visible icons.

Keeping icons visible requires the optional transparent-wallpaper + KWin
stacking integration described in [KDE Plasma Icons](KDE%20Plasma%20Icons.md).
It is a separate Phase 5A setup, not the default mode.

## Fractional scaling

KWin configures layer surfaces in **logical** coordinates. At 125% on a
1920x1080 output the surface is 1536x864 logical while the raster is
1920x1080 physical.

Widdgyy binds `wp_fractional_scale_v1` and `wp_viewporter` when available and
keeps CSS/layout in logical pixels. On every configure it:

1. reads the preferred scale (protocol value 120 = 1.0);
2. allocates the buffer in physical pixels
   (`round(logical * scale)`, e.g. 1536x864 -> 1920x1080);
3. sets the viewport destination back to the logical size, so KWin samples the
   larger buffer 1:1 instead of upscaling a small one.

Without viewporter the buffer must match the surface, so widdgyy keeps a 1:1
buffer and falls back to the integer output scale; text at 125% is then soft.

Check what was negotiated:

```bash
RUST_LOG=widdgyy=debug widdgyy
```

At startup:

```text
INFO  widdgyy::platform::wayland > platform Kde: layer bottom, namespace "desktop", instance lock /run/user/1000/widdgyy.lock
```

On a configure you should see one line per size/scale change:

```text
DEBUG widdgyy::platform::wayland > layer configure: logical 1536x864, scale 1.250, physical 1920x1080
```

If `scale` is `1.000` and `physical` equals the logical size at 125%, the
fractional-scale or viewporter global is missing. `wayland-info` and
[`scripts/kde-diagnose.sh`](../scripts/kde-diagnose.sh) report both globals.

## Layer and namespace overrides

`--layer background|bottom` and `--namespace NAME` override the session
defaults:

```bash
# force KDE detection when the session variables are not inherited
WIDDGY_PLATFORM=kde widdgyy

# explicit layer/namespace (advanced setups)
widdgyy --layer bottom --namespace desktop
widdgyy --layer background --namespace widdgyy
```

`WIDDGY_PLATFORM` accepts `kde`/`plasma` and `wlroots`/`hyprland`/`sway`;
unknown values log a warning and fall back to detection. It is mainly needed
for systemd user units, which may not inherit the Plasma session environment.
The flags always win over both detection paths.

### Icons mode uses different values

The transparent-wallpaper integration requires the **Background** layer and the
`"widdgyy"` namespace, not the KDE default:

```bash
widdgyy --layer background --namespace widdgyy
```

Do not use these values in the normal KDE mode: a Background surface sits in
the same layer as the Plasma desktop window and can be hidden behind the
wallpaper. See [KDE Plasma Icons](KDE%20Plasma%20Icons.md) for the whole setup
and rollback.

## Autostart

Use the provided installer, which starts widdgyy after the Plasma desktop and
panel:

```bash
./scripts/install-kde-autostart.sh install
```

An optional systemd user unit is available with `install --systemd`; use one
path or the other, not both. Full instructions, verification commands and
recovery steps are in [KDE Plasma Autostart](KDE%20Plasma%20Autostart.md).

Layer ordering depends on mapping the surface **after** plasmashell created
its desktop window, which is what `X-KDE-autostart-after=panel` and
`X-KDE-autostart-phase=2` provide. A manual `widdgyy` launch is safe with the
single-instance guard.

## Desktop icons and plasmoids

If icons, FolderView widgets or desktop interaction must stay visible, install
the optional integration:

```bash
./scripts/install-kde-icons-integration.sh install
```

Then select **Widdgyy Transparent** as the wallpaper per screen, enable
**Widdgyy Desktop Stacking** in KWin Scripts, and run widdgyy with
`--layer background --namespace widdgyy`.

> **One-time plasmashell restart.** The integration's transparent wallpaper
> plugin only takes effect after plasmashell is restarted once
> (`systemctl --user restart plasma-plasmashell.service`), because the existing
> desktop window was created opaque. Select the wallpaper on every screen
> before restarting, so one restart is enough. Details, verification and
> rollback: [KDE Plasma Icons](KDE%20Plasma%20Icons.md).

The plugin has no fallback wallpaper: if widdgyy stops, the desktop is black
behind its icons.

## Diagnostics

```bash
./scripts/kde-diagnose.sh
```

The script is read-only. It prints session variables, Plasma/KWin versions,
the three layer-shell/scaling globals, `kscreen-doctor -o` outputs and scales,
the running widdgyy process and lock state, and optionally a temporary KWin
script dump of widdgyy's `resourceClass`, `layer`, `windowType` and
`desktopWindow`. It exits 0 when the session and protocols look usable and 1
when layer-shell, fractional scale or viewporter is missing. Use
`--help` for the exact checks and `--no-kwin-script` to skip the KWin dump.

## Troubleshooting

| Symptom | Likely cause | Fix |
| --- | --- | --- |
| No wallpaper visible, Plasma wallpaper stays | Another instance is already running, widdgyy exited, or the surface is on another output. | `pgrep -a widdgyy`; run with `RUST_LOG=widdgyy=debug`; on multi-monitor this build renders one output only. |
| Wallpaper hidden behind the Plasma desktop | Wrong layer/namespace (for example Background in normal mode), or the surface was created before plasmashell. | Use the KDE defaults (`bottom`/`desktop`); start via the autostart entry after the panel; check the `platform ... layer ...` log line. |
| Wrong ordering after `systemctl --user restart plasma-plasmashell` | The Plasma desktop window was recreated and stacking changed. Bottom normally survives; the icons integration re-applies its constraint. | Restart widdgyy once. For the icons mode, confirm **Widdgyy Desktop Stacking** is still enabled. |
| Text is blurry / wrong scale | Fractional-scale or viewporter missing, or the buffer is 1:1 at 125%/150%. | Run `scripts/kde-diagnose.sh`; check the `layer configure` log; lower the scale in System Settings (Display & Monitor) as a temporary workaround. |
| Duplicate wallpaper / flicker | Autostart plus a manual launch on a build without the single-instance guard, or the unit and the autostart entry are both installed. | `pgrep -c -x widdgyy` must print 1; uninstall one autostart path. |
| "wlr-layer-shell is not available on this compositor" | Not a layer-shell compositor (GNOME/Mutter) or a broken session. | Use Plasma/Wayland or a wlroots compositor; run `wayland-info`. |
| Desktop icons are covered by the wallpaper | Default KDE mode sits above Plasma's desktop window. | Use the [icons integration](KDE%20Plasma%20Icons.md), or disable desktop icons/FolderView. |
| Need logs | No log output by default beyond info/warn. | `RUST_LOG=widdgyy=debug widdgyy`; for autostart/systemd see [KDE Plasma Autostart](KDE%20Plasma%20Autostart.md#logs). |

The [KWin scripting console](KDE%20Plasma%20Icons.md#verify) (KRunner ->
`wm console`) shows `layer` values live: `0` Desktop, `1` Below, `2` Normal,
`3` Above. `scripts/kde-diagnose.sh` prints the same values from the journal.

## Current limitations

- **Single output.** This build creates one layer surface with `output = None`.
  Only one output shows the live wallpaper, and `--output` selection does not
  exist yet. Multi-output, per-output scale and hotplug are Phase 2/3 in the
  [plan](KDE%20Plasma%20Support%20Plan.md) and are not claimed here.
- **Per-output media cost is not implemented.** When multi-output lands, each
  output will need its own runtime and renderer; sharing decoded images may
  keep memory bounded, but video pipelines may decode once per output. See the
  plan's Phase 2 for the intended behavior and cost notes.
- **Desktop icons are not supported in the default mode.** Use the optional
  [icons integration](KDE%20Plasma%20Icons.md), which has its own caveats (no
  fallback wallpaper, one-time plasmashell restart, one output today).
- **Plasma 5.27 / KWin 5 is not guaranteed.** KWin 5 has different layer
  behavior; only Plasma 6.8+ is tested.
- **GNOME/Mutter is unsupported.** Mutter does not implement
  `zwlr_layer_shell_v1`; there is no X11/Windows backend.
- **HDR and color management** are out of scope; output color handling is left
  to KWin.
- **Manual test coverage.** The development machine has one physical output
  (HDMI-A-1 at 125%), so multi-monitor and mixed-scale claims remain
  manual-pending.

## Related documentation

- [KDE Plasma Support Plan](KDE%20Plasma%20Support%20Plan.md) — phases,
  acceptance criteria and open questions.
- [KDE Plasma Autostart](KDE%20Plasma%20Autostart.md) — XDG autostart and
  systemd user unit.
- [KDE Plasma Icons](KDE%20Plasma%20Icons.md) — transparent wallpaper plus
  KWin stacking for icons and plasmoids.
- [Configuration & Styling Guide](Configuration%20%26%20Styling%20Guide.md) —
  scene DSL and CSS reference.
