# KDE Plasma Desktop Icons

Status: draft · 2026-11-28 · applies to KDE Plasma 6.8+ on Wayland.

This is the optional Phase 5A integration from
[KDE Plasma Support Plan](KDE%20Plasma%20Support%20Plan.md#phase-5--desktop-icons-and-plasmoids-decision-gate).
It keeps Plasma's desktop icons, widgets, right-click menu, selection and drag
working while widdgyy renders the live wallpaper underneath them.

The normal KDE mode is not used here. In the default KDE mode widdgyy creates a
`Layer::Bottom` surface with the `"desktop"` namespace; KWin places it in the
Below layer, above the Plasma desktop window. That is the right choice when the
desktop has no icons, but it hides icons when they are enabled. This integration
uses the Background layer plus a KWin stacking constraint instead.

## Architecture

Plasma draws the wallpaper and the desktop icons in the same layer-shell window
(`DesktopView`). There is no layer between "wallpaper" and "icons" inside that
window. The integration therefore uses two small pieces:

1. **Transparent Plasma wallpaper plugin**
   (`com.github.widdgyy.transparent`). Its `WallpaperItem` draws no pixels and
   binds the desktop window's clear colour to `transparent`. Plasma still draws
   icons and widgets in that window, but the window no longer paints an opaque
   background.
2. **KWin script** (`widdgyy-stacking`). It constrains widdgyy's window below
   each Plasma desktop window with `workspace.constrain(widdgyy, desktop)`.
   The constraint is re-applied when windows are added or removed, including
   after a plasmashell restart.

Resulting order, bottom to top:

| Order | Window | KWin layer |
| --- | --- | --- |
| 1 | compositor background | — |
| 2 | widdgyy (Background layer, constrained below the desktops) | Desktop (0) |
| 3 | plasmashell `DesktopView`: icons, widgets, context menu | Desktop (0) |
| 4 | normal application windows | Normal (2) |
| 5 | Plasma panel | Above (3) |

KWin maps a layer-shell Background surface to `DesktopLayer`, the same layer as
Plasma's desktop window; the constraint decides the order inside that layer.
This is why widdgyy must run with `Layer::Background` and the `"widdgyy"`
namespace for this mode. `Layer::Bottom` maps to `BelowLayer`, which is above
the whole desktop window, so even a transparent Plasma wallpaper would not let
the wallpaper show through. The namespace stays `"widdgyy"` so KWin does not
classify the surface as another Plasma desktop window; the Background layer,
not the namespace, determines its layer.

The KWin script only looks at windows whose `resourceClass` or `resourceName`
is `widdgyy`. KWin derives those values from the executable basename for
Wayland clients. It never raises, lowers, hides, minimizes or changes a Plasma
window; it only changes where widdgyy sits relative to an existing Plasma
desktop window.

## Prerequisites

- KDE Plasma 6.8 or newer, Wayland session.
- KWin 6.5 or newer for `workspace.constrain()`. The 6.8 branch is the supported
  baseline; the API was verified against the KWin `Plasma/6.8` sources.
- `widdgyy` installed as a binary named exactly `widdgyy`. If the executable is
  renamed, KWin sees a different `resourceClass` and the script will not match
  it.
- A widdgyy build that can select `Layer::Background` and the `"widdgyy"`
  namespace. Phase 0 provides `--layer background|bottom` and
  `--namespace NAME`; this branch includes that CLI. Verify with
  `widdgyy --help`. The defaults are still `Layer::Bottom` and `"desktop"` on
  KDE, so the options must be passed explicitly. Do not edit the Rust sources
  as part of installing the integration.
- A systemd user session is assumed for the plasmashell restart command. If
  Plasma is not systemd-managed, log out and back in instead.

No root access is needed. Everything is installed in the current user's
`$XDG_DATA_HOME` (normally `~/.local/share`).

## Install

From the repository root:

```bash
./scripts/install-kde-icons-integration.sh install
```

The script copies:

```text
${XDG_DATA_HOME:-$HOME/.local/share}/plasma/wallpapers/com.github.widdgyy.transparent/
${XDG_DATA_HOME:-$HOME/.local/share}/kwin/scripts/widdgyy-stacking/
```

It removes a previous copy of those two directories before copying, so stale
files from an older version do not remain. It does not write `kwinrc`, does not
select the wallpaper, does not enable the KWin script, and does not restart or
reload anything. The remaining steps are deliberately manual and are printed by
the installer.

Check the installed files at any time with:

```bash
./scripts/install-kde-icons-integration.sh status
```

## Select the wallpaper per screen

Plasma stores the wallpaper per containment, so the selection is per screen and
per Activity. Repeat for every screen and every Activity that should use the
integration:

1. Right-click that screen's desktop.
2. Choose **Configure Desktop and Wallpaper...**.
3. Set **Wallpaper type** to **Widdgyy Transparent**.
4. Apply.

Alternatively, open **System Settings → Appearance & Style → Wallpaper**,
choose the screen in the screen selector, and select **Widdgyy Transparent**.

Do not select the transparent wallpaper on an output where widdgyy is not
rendering. The plugin deliberately draws nothing, so that screen will show a
black background behind its icons. See [Multi-screen](#multi-screen) below.

## Restart plasmashell once

After installing or updating the wallpaper plugin, restart plasmashell exactly
once:

```bash
systemctl --user restart plasma-plasmashell.service
```

Why this is required: `DesktopView` is a long-lived Qt/layer-shell window that
is created with an opaque black clear colour. The wallpaper's QML binding can
change that colour, but an already-created opaque surface cannot acquire a
working alpha buffer just by changing the clear colour. Recreating the desktop
window gives it an alpha-capable surface and loads the new QML. Restarting
plasmashell also recreates panels; running applications are not closed. The
wallpaper selection and the KWin script setting persist across the restart.

Select all screens before restarting, so one restart is enough. Do not restart
plasmashell on every login or every widdgyy start; after the one-time restart
the setting is persistent.

## Enable the KWin script

Open **System Settings → Window Management → KWin Scripts**, enable
**Widdgyy Desktop Stacking**, and apply.

The script takes effect immediately: it constrains existing widdgyy and Plasma
desktop windows, then listens for `workspace.windowAdded` and
`workspace.windowRemoved`. A KWin restart is not required.

If the script is not listed, verify that
`${XDG_DATA_HOME:-$HOME/.local/share}/kwin/scripts/widdgyy-stacking/metadata.json`
exists and that its `KPlugin.Id` is `widdgyy-stacking`. As a fallback, log out
and back in so KWin rescans its script packages.

## Start widdgyy in the compatible mode

Start widdgyy with the Background layer and the `widdgyy` namespace. The Phase 0
interface is:

```bash
widdgyy --layer background --namespace widdgyy
```

This branch includes those options; confirm them with `widdgyy --help`. The
exact launcher or autostart entry must include them. Do not rely on the KDE
default: it uses `Layer::Bottom` and `"desktop"`, which sits above the Plasma
desktop window and covers icons. A transparent Plasma wallpaper does not change
that ordering.

Keep the binary name `widdgyy` so the KWin script can identify it. The explicit
options take precedence over the session detection.

## Verify

Read-only checks:

```bash
./scripts/install-kde-icons-integration.sh status
qdbus6 org.kde.KWin /Scripting \
  org.kde.kwin.Scripting.isScriptLoaded widdgyy-stacking
```

The second command should print `true`. To inspect the actual window ordering,
open the KWin scripting console (KRunner → `wm console`) and look at widdgyy:

- `layer` should be `0` (Desktop). If it is `1` (Below), widdgyy is still in
  the default Bottom mode and will cover icons. Do not expect `windowType` to
  be Desktop: the required `"widdgyy"` namespace is not one of KWin's
  desktop/dock scopes, so KWin reports the surface as a normal window type.
  The Background layer, not the window type, is what places it in the desktop
  layer.
- The Plasma desktop window should appear above widdgyy in the stacking order.

Visual checks:

- Desktop icons, widgets, drag, rubber-band selection and the right-click menu
  work normally.
- The live widdgyy wallpaper is visible behind the icons and widgets.
- Normal windows still cover the desktop, and the panel stays above them.
- Restarting plasmashell leaves the wallpaper and icon ordering correct after
  widdgyy and the desktop window are recreated.

## Rollback

1. Select a normal wallpaper on every screen and Activity.
2. Disable **Widdgyy Desktop Stacking** in
   **System Settings → Window Management → KWin Scripts**.
3. Remove the per-user files:

   ```bash
   ./scripts/install-kde-icons-integration.sh uninstall
   ```

4. Restart plasmashell once and restart widdgyy (or log out and back in):

   ```bash
   systemctl --user restart plasma-plasmashell.service
   ```

Disabling a KWin script does not retroactively delete constraints it already
created. KWin drops a constraint when either of its windows is destroyed.
Restarting plasmashell destroys the desktop windows, and restarting widdgyy
destroys its layer surface, so both sides are cleaned up. After that, start
widdgyy normally, without the Background-layer override, to return to the
default KDE mode.

If the uninstaller removed the plugin while a screen still used it, Plasma falls
back after its desktop window is recreated. Select the desired wallpaper again
if the fallback is not the one you want.

## Troubleshooting

| Symptom | Likely cause | Fix |
| --- | --- | --- |
| Desktop is black behind the icons | The transparent plugin is selected but widdgyy is not running, crashed, or is on another output. The plugin draws no fallback. | Start or restart widdgyy. Select a normal wallpaper on screens that should not be transparent. |
| Icons are covered by the wallpaper | widdgyy is running in the default KDE `Bottom`/`"desktop"` mode, or the KWin script is disabled. | Start it with `--layer background --namespace widdgyy`; enable the script. Check `layer` in the KWin console. |
| Desktop stays opaque after installing the plugin | plasmashell has not been restarted since the plugin was installed or updated. | Restart `plasma-plasmashell.service` once. |
| Right-click menu works but the wallpaper does not react to clicks | Expected. The wallpaper surface has an empty input region and Plasma owns desktop input. | None; interaction is intentionally not forwarded. |
| KWin script is enabled but nothing changes | Binary is not named `widdgyy`, KWin is older than 6.5, or the script failed to load. | Check `pgrep -a widdgyy`; keep the binary name; inspect the KWin log. |
| Some screens have a black desktop | widdgyy currently creates one layer surface, so only one output has the live wallpaper. | Select the transparent plugin only on the output widdgyy renders to, or wait for Phase 2 multi-output. |
| After disabling the script, the old ordering persists until logout | The constraint still exists while both windows are alive. | Restart plasmashell once and restart widdgyy, or log out and back in. |
| Script is not listed in System Settings | Package path or metadata is wrong, or KWin has not rescanned. | Check `kwin/scripts/widdgyy-stacking/metadata.json`, then log out and back in. |

KWin logs are available in the user journal. The exact unit name varies by
distribution; find it with:

```bash
systemctl --user list-units | grep -i kwin
journalctl --user -b -u plasma-kwin_wayland.service
```

## Limitations

- **No fallback wallpaper.** The plugin is intentionally empty. If widdgyy
  stops or crashes, the desktop shows black behind its icons. Keep a normal
  Plasma wallpaper selected if that is not acceptable, or add a fallback in a
  future version.
- **No wallpaper interaction.** Clicks, hover, drag and parallax are not
  forwarded to widdgyy. Plasma owns the desktop input. The reference
  implementation has an optional experimental mouse relay; this integration
  does not ship one.
- **Multi-screen.** The wallpaper plugin can be selected per screen, but the
  current widdgyy code creates a single layer surface with `output = None`
  (Phase 2 work). Until multi-output lands, only one output can show the live
  wallpaper. Do not enable the transparent plugin on the other outputs.
- **Fractional scaling and output hotplug** follow the widdgyy build in use.
  Phases 1 and 3 are separate from this integration; test them independently
  with the normal wallpaper mode before relying on them here.
- **Plasma updates** can change QML or compositor behavior. The plugin uses only
  `WallpaperItem` and the desktop window's `color` property; the script uses
  `workspace.constrain()`, `windowAdded`/`windowRemoved`, `desktopWindow`,
  `resourceClass` and `resourceName`.
- **No native code in plasmashell.** The wallpaper is QML/KPackage only. It
  cannot take down plasmashell with native code, but a QML error can still make
  the wallpaper blank. Check the Plasma QML logs if the desktop turns black.

## Verified APIs and references

The implementation was checked against these upstream sources:

- KWin `Plasma/6.8`, `Workspace::constrain(Window below, Window above)` and
  `unconstrain`, documented since 6.5:
  <https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.8/src/scripting/workspace_wrapper.h>
- KWin layer-shell mapping: Background → `DesktopLayer`, Bottom → `BelowLayer`:
  <https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.8/src/layershellv1window.cpp>
- KWin constraint application in the stacking order:
  <https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.8/src/layers.cpp>
- Plasma `DesktopView`: Background layer, `"desktop"` scope, opaque black clear
  colour:
  <https://invent.kde.org/plasma/plasma-workspace/-/blob/master/shell/desktopview.cpp>
- Plasma desktop view QML:
  <https://invent.kde.org/plasma/plasma-desktop/-/blob/master/desktoppackage/contents/views/Desktop.qml>
- KWin scripting example package metadata (`KWin/Script`,
  `X-Plasma-API: javascript`):
  <https://invent.kde.org/plasma/kwin/-/blob/master/examples/quick-script/package/metadata.json>
- Reference implementation for the same approach
  (`linux-wallpaperengine-kde-desktop`, KDE integration):
  <https://github.com/ZenoMetal/linux-wallpaperengine-kde-desktop/tree/kde-plasma-desktop/kde>
- KDE Plasma wallpaper package structure and examples:
  <https://invent.kde.org/plasma/plasma-framework/-/blob/master/src/plasma/packagestructure/qmlWallpaper/plasma-packagestructure-wallpaper.json>

Validation performed for this change is static/harness-level: JSON parsing,
`bash -n`, `qmllint`, `kpackagetool6` package import for both package types,
an install/status/uninstall round-trip with an isolated `HOME` and
`XDG_DATA_HOME`, and KWin-script logic executed under Qt's `QJSEngine` with a
mocked `workspace` (window add/remove, plasmashell restart, name filtering).
Runtime behavior on a live Plasma session (icons, input, the one-time
plasmashell restart, multi-screen) remains a manual test and is not claimed
here.
