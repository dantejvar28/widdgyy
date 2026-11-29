# KDE Plasma

Status: draft · 2026-11-28 · applies to KDE Plasma 6.8+ on Wayland.

Widdgyy has a dedicated KDE mode: instead of the wlroots background layer it
uses a `Layer::Bottom` surface with the `"desktop"` namespace, so KWin places
the wallpaper above Plasma's desktop window and below normal windows. This
guide covers install, behavior, scaling, autostart, the optional icons
integration and troubleshooting.

> **Multi-output is implemented; hardware validation is pending.** Widdgyy
> creates one layer surface, runtime and renderer per output, at startup and on
> hotplug, with per-output fractional scale. Without flags every output gets
> the wallpaper; `--output NAME` restricts it to one. Two-monitor, mixed-scale,
> mirror and hotplug testing is still manual-pending because the development
> host has one physical output. See
> [Multi-output and hotplug](#multi-output-and-hotplug) and
> [Current limitations](#current-limitations).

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
# only one screen (exact wl_output name, see kscreen-doctor -o)
widdgyy --output HDMI-A-1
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

Every output's surface uses the same layer and namespace; only the per-output
logical size, scale and buffer differ.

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
INFO  widdgyy::platform::wayland > platform Kde: layer bottom, namespace "desktop", output all, instance lock /run/user/1000/widdgyy.lock
```

On a configure you should see one line per size/scale change. On a multi-output
desk there is one line per output, each with that output's own scale:

```text
DEBUG widdgyy::platform::wayland > layer configure: logical 1536x864, scale 1.250, physical 1920x1080
```

If `scale` is `1.000` and `physical` equals the logical size at 125%, the
fractional-scale or viewporter global is missing. `wayland-info` and
[`scripts/kde-diagnose.sh`](../scripts/kde-diagnose.sh) report both globals.

## Multi-output and hotplug

Widdgyy creates one `wlr-layer-shell` surface per output. Each surface owns its
own `Runtime`, `GpuRenderer`, `wp_viewport` and `wp_fractional_scale_v1`,
keyed by the `wl_output` id. Surfaces are created for outputs present at
startup and for outputs announced later.

- **All outputs by default.** Without `--output`, every enabled output gets the
  wallpaper. Layout is resolved per output, so `100vw`/`100vh` and media
  queries use that output's logical size.
- **Per-output scale.** Fractional scale is negotiated per surface. On a
  mixed-scale desk (for example 100% + 150%) each output keeps its own buffer
  scale; compare the `layer configure` lines to verify each one.
- **Hotplug.** A new output gets a surface when it is announced. Mode, name and
  scale changes are applied to the existing surface, and the next layer
  configure resizes it. Disconnecting an output destroys its surface and
  releases its GPU resources (renderer first, then the layer surface) while
  widdgyy keeps running, so a reconnected output can get a new surface. If the
  compositor closes the last surface, widdgyy exits.
- **`--output NAME`.** Render only on the output whose `wl_output` name matches
  exactly (`HDMI-A-1`, `DP-1`, `eDP-1`, ...). Names are case-sensitive; there
  are no globs or position-based selectors. Other outputs keep their Plasma
  wallpaper.

The filter is passive: naming an output that is not connected yet is not an
error. Widdgyy keeps running and logs once, then creates the surface when the
output appears:

```text
WARN  widdgyy::platform::wayland > waiting for output "DP-1"; available outputs: HDMI-A-1; waiting for it to appear
```

Find the exact names in the `Output:` lines of `kscreen-doctor -o` or in
[`scripts/kde-diagnose.sh`](../scripts/kde-diagnose.sh).

All outputs load the same config file; only the layout viewport differs per
output. Per-output config files are not supported.

### Per-output media cost

Each output owns a full runtime, renderer, config watcher and media pipeline;
none of these are shared between outputs yet. A video wallpaper is decoded once
per output, images and GIF frames are decoded per output, and every output
holds its own GPU textures and scene caches. Two 1080p outputs therefore
roughly double video decode, GPU memory and animated GPU work compared with one
output. Static scenes are cheaper, but their scene and text caches are still
duplicated.

Use `--output NAME` when the wallpaper is only wanted on one screen. Sharing
the config watcher, decoded images/GIF frames and possibly a video pipeline
across outputs is follow-up work.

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

To start with the wallpaper on one output only, add the flag to the entry or
unit (for example `Exec=widdgyy --output HDMI-A-1` in
`~/.config/autostart/widdgyy.desktop`, or an `ExecStart=` override for the
systemd unit) and log in again.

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
| No wallpaper visible, Plasma wallpaper stays | No instance is running, startup failed, or `--output` names a different output. | `pgrep -a widdgyy`; run with `RUST_LOG=widdgyy=debug`; look for `created layer surface` versus `waiting for output`. |
| Wallpaper missing on one of several outputs | That output is disabled in Plasma, `--output` restricts rendering to another screen, or surface creation failed for it. | Compare `kscreen-doctor -o` with the `created layer surface for output` logs; run without `--output`; check `cannot create surface` errors. |
| `--output` seems ignored | The name does not match exactly (it is case-sensitive) or the output has not been announced yet. | Copy the name from the `Output:` line of `kscreen-doctor -o`; the warning lists available outputs. |
| A screen stays on the Plasma wallpaper after hotplug | The surface was not recreated after the output was re-announced, or its name changed. | Check `created`/`removed layer surface` logs; restart widdgyy; run `scripts/kde-diagnose.sh` while it is running. |
| CPU, GPU or RAM grows with the number of screens | Expected: each output decodes media and owns a renderer and video pipeline. | Limit rendering with `--output NAME`; see [Per-output media cost](#per-output-media-cost). |
| Wallpaper hidden behind the Plasma desktop | Wrong layer/namespace (for example Background in normal mode), or the surface was created before plasmashell. | Use the KDE defaults (`bottom`/`desktop`); start via the autostart entry after the panel; check the `platform ... layer ...` log line. |
| Wrong ordering after `systemctl --user restart plasma-plasmashell` | The Plasma desktop window was recreated and stacking changed. Bottom normally survives; the icons integration re-applies its constraint. | Restart widdgyy once. For the icons mode, confirm **Widdgyy Desktop Stacking** is still enabled. |
| Text is blurry / wrong scale | Fractional-scale or viewporter missing, or the buffer is 1:1 at 125%/150%. On a mixed-scale desk, only one output may be wrong. | Run `scripts/kde-diagnose.sh`; check each output's `layer configure` line; lower the scale in System Settings (Display & Monitor) as a temporary workaround. |
| Duplicate wallpaper / flicker | Autostart plus a manual launch on a build without the single-instance guard, or the unit and the autostart entry are both installed. | `pgrep -c -x widdgyy` must print 1; uninstall one autostart path. |
| "wlr-layer-shell is not available on this compositor" | Not a layer-shell compositor (GNOME/Mutter) or a broken session. | Use Plasma/Wayland or a wlroots compositor; run `wayland-info`. |
| Desktop icons are covered by the wallpaper | Default KDE mode sits above Plasma's desktop window. | Use the [icons integration](KDE%20Plasma%20Icons.md), or disable desktop icons/FolderView. |
| Need logs | No log output by default beyond info/warn. | `RUST_LOG=widdgyy=debug widdgyy`; for autostart/systemd see [KDE Plasma Autostart](KDE%20Plasma%20Autostart.md#logs). |

The [KWin scripting console](KDE%20Plasma%20Icons.md#verify) (KRunner ->
`wm console`) shows `layer` values live: `0` Desktop, `1` Below, `2` Normal,
`3` Above. `scripts/kde-diagnose.sh` prints the same values from the journal.

## Current limitations

- **Multi-output is implemented; hardware validation is pending.** One layer
  surface, runtime and renderer per output, with hotplug handling and
  per-output fractional scale. It has been validated end-to-end on a single
  physical output (layer `1`, windowType `Desktop`, desktopWindow `true`,
  1536x864 logical -> 1920x1080 physical at 1.25). Two-monitor, mixed-scale,
  mirrored-output and physical hotplug testing remain **manual-pending**: the
  development host has one output (HDMI-A-1 at 125%).
- **Output selection is exact-name only.** `--output` matches the `wl_output`
  name case-sensitively; there are no globs, connector aliases, position-based
  selectors or per-output config files. Naming an absent output is not an error:
  widdgyy waits for it and logs the available names.
- **Per-output media cost.** Every output owns its runtime, renderer, config
  watcher and media pipeline. Video is decoded once per output and images/GIF
  frames are decoded per output, so CPU, GPU memory and animated GPU work grow
  roughly linearly with the number of screens. Shared watchers/caches and a
  possible shared video pipeline are follow-up work. Use `--output` to limit
  the cost.
- **Desktop icons are not supported in the default mode.** Use the optional
  [icons integration](KDE%20Plasma%20Icons.md), which has its own caveats (no
  fallback wallpaper, one-time plasmashell restart). The integration is
  configured per screen; combining it with multi-output has not been validated
  on hardware.
- **Plasma 5.27 / KWin 5 is not guaranteed.** KWin 5 has different layer
  behavior; only Plasma 6.8+ is tested.
- **GNOME/Mutter is unsupported.** Mutter does not implement
  `zwlr_layer_shell_v1`; there is no X11/Windows backend.
- **HDR and color management** are out of scope; output color handling is left
  to KWin.

Update this section when two-monitor, mixed-scale, mirror and hotplug hardware
validation is completed.

## Related documentation

- [KDE Plasma Support Plan](KDE%20Plasma%20Support%20Plan.md) — phases,
  acceptance criteria and open questions.
- [KDE Plasma Autostart](KDE%20Plasma%20Autostart.md) — XDG autostart and
  systemd user unit.
- [KDE Plasma Icons](KDE%20Plasma%20Icons.md) — transparent wallpaper plus
  KWin stacking for icons and plasmoids.
- [Configuration & Styling Guide](Configuration%20%26%20Styling%20Guide.md) —
  scene DSL and CSS reference.
