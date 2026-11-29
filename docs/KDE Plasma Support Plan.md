# KDE Plasma Support Plan

Status: implemented on branch `kde-plasma-support` · 2026-11-28
(code complete for single output; hardware matrix pending)
Goal: first-class support for KDE Plasma 6.8+ on Wayland, without regressing
Hyprland/wlroots.

## Implementation status

| Phase | State | Evidence |
| --- | --- | --- |
| 0. Consolidate KDE mode | Done | session detection + tests, `--layer`/`--namespace`, `WIDDGY_PLATFORM`, single-instance lock, docs |
| 1. Fractional scaling | Done | live log `logical 1536x864, scale 1.250, physical 1920x1080`; crisp screenshot; `cargo test --release` green |
| 2. Multi-output | Done, hardware manual-pending | one surface/runtime/renderer per output; `--output`; unit tests |
| 3. Output lifecycle | Done, hardware manual-pending | new/update/destroy/close, scale fallback, surface enter/leave, GPU-before-layer drop |
| 4. Autostart/packaging | Done, not installed/enabled | `.desktop`, systemd unit, installer, isolated round-trip |
| 5A. Transparent wallpaper + KWin script | Files done, runtime manual-pending | KPackage + KWin script accepted by `kpackagetool6`; installer round-trip |
| 5B. Native Plasma plugin | Not started by decision | 5A covers the icons requirement; gate remains |
| 6. Docs/diagnostics/CI | Done | KDE guide, `kde-diagnose.sh`, README/CONTRIBUTING, CI workflow |

Commits: `716eab6` base, `5f0c639` autostart, `8ef1380` icons integration,
`0ff1aa7` Phase 0/1, `84ba5a1` docs, `629c981` Phase 2/3, `b762454` CI,
`fe8576a` docs follow-up.

### Manual-pending (environment/hardware)

- Two monitors, mixed scale, mirror mode, hotplug/replug and mode change.
- Icons mode live test: install the plugin, select it per screen, restart
  plasmashell once, enable the KWin script, run with `--layer background`.
- Visual checks at 100% and 150% (125% passed).
- Desktop right-click, virtual desktops/activities and panel overlap.
- Plasma 5.27 is not covered; the baseline is Plasma 6.8+/KWin 6.8+.

### Deferred optimizations

- One shared config watcher instead of one watcher per output.
- Shared decoded images/GIF frames across outputs; video pipelines are
  per output for now.
- The AUR package does not install autostart by default (intentional).

## Verified on KDE 6.8.3

- KWin implements `zwlr_layer_shell_v1` v5 and advertises both
  `wp_fractional_scale_manager_v1` and `wp_viewporter`.
- KDE mode in `src/platform/wayland.rs`: `Layer::Bottom` plus the `"desktop"`
  namespace, so KWin reports `windowType = Desktop` and places the surface
  between the Plasma desktop and normal windows.

  | window | KWin layer | type |
  | --- | --- | --- |
  | plasmashell desktop | 0 = DesktopLayer | Desktop |
  | widdgyy | 1 = BelowLayer | Desktop |
  | normal windows | 2 = NormalLayer | Normal |
  | Plasma panel | 3 = AboveLayer | Dock |

- "Show Desktop" (`Meta+D`) leaves widdgyy visible.
- `kde-diagnose.sh` exits 0 and reports the live window as
  `layer=1, windowType=Desktop, desktopWindow=true`.
- Hyprland path is unchanged (`Layer::Background`, namespace `"widdgyy"`).

## Principles

- CSS layout stays in logical pixels; rasterization moves to physical pixels.
- One output = one layer surface + one runtime + one renderer.
- KDE-specific behavior is detected, not hardcoded globally.
- No Plasma plugin is required for the core wallpaper path in the common case
  (no desktop icons).
- Prefer small, testable changes over one large platform rewrite.

---

## Phase 0 — Consolidate the KDE mode (0.5 day)

- [ ] Extract `session_is_kde()` with an injectable environment lookup; add
      unit tests for `KDE`, `Hyprland`, and missing variables.
- [ ] Add `WIDDGY_PLATFORM=kde|wlroots` as an explicit override for cases
      where the session environment is not inherited (systemd user units).
- [ ] Add advanced `--layer background|bottom` and `--namespace NAME` flags
      (defaults: KDE = `bottom`/`desktop`, wlroots = `background`/`widdgyy`).
      This is required later for the transparent-wallpaper mode.
- [ ] Add a single-instance guard (`flock` on
      `$XDG_RUNTIME_DIR/widdgyy.lock`) so autostart plus a manual launch does
      not create two surfaces.
- [ ] Verify virtual desktops/activities, desktop right-click pass-through
      (empty input region), and panel overlap.
- [ ] Update `README.md` and `docs/Architecture & Memory.md` with the KDE
      behavior, the 6.8+ baseline and the icon caveat.
- [ ] Commit the current KDE patch and the launcher rebuild fix.

Acceptance:

- `cargo test` passes.
- On KDE, `Meta+D` keeps the wallpaper visible.
- Right-click on the desktop still opens Plasma's menu.
- On Hyprland, layer, namespace and behavior are unchanged.

## Phase 1 — Fractional scaling (2–3 days)

Problem: KWin reports layer-shell sizes in logical coordinates. At 125%,
1536x864 logical = 1920x1080 physical. Rendering a 1536x864 buffer gives a
1.25x upscale and soft text.

- [ ] Add a direct dependency on
      `wayland-protocols = { version = "0.32", features = ["client", "staging"] }`.
      The crate is already in the lockfile through Smithay and exposes
      `wp::fractional_scale` and `wp::viewporter`.
- [ ] Bind `wp_fractional_scale_manager_v1` and `wp_viewporter` when present.
      Smithay Client Toolkit 0.21 has no wrapper modules, so implement
      `Dispatch2` handlers directly.
- [ ] Create one `wp_fractional_scale_v1` and one `wp_viewport` per surface.
      Read `preferred_scale` (120 = 1.0) and keep `wl_surface` buffer scale at
      1, as the protocol requires.
- [ ] On configure: logical size from layer-shell; physical size =
      `round(logical * scale)`; `viewporter.set_destination(logical)`.
- [ ] Thread `render_scale` through `Runtime` and `GpuRenderer`:
      - scene root uses `Affine::scale(render_scale)`;
      - `clear_scene`, `paint`, `paint_root` and text/backdrop masks use it;
      - GPU scissors and pass regions are multiplied by `render_scale`
        (combine with `SHADOW_MASK_SCALE` / `BACKDROP_MASK_SCALE`);
      - video and backdrop composites use physical coordinates.
- [ ] Set `css::Viewport.scale_factor` to the fractional scale so the
      `resolution` media feature reports the real value.
- [ ] Fallback: `OutputInfo.scale_factor` (integer) or 1.0 when the protocols
      are unavailable.
- [ ] Test 100%, 125% and 150%, including video, blue-free blur, backdrop and
      masks.

Files: `src/platform/wayland.rs`, `src/render/engine.rs`,
`src/render/painter.rs`, `src/render/compositor.rs`, `src/app/mod.rs`,
`src/css/mod.rs`, `Cargo.toml`.

Acceptance:

- Text is crisp at 125% and 150%.
- Layout and `--dump-layout` output are unchanged (logical units).
- No regression at 100%; Hyprland 100/150% still correct.
- CPU stays flat; GPU/pixel cost is proportional to the physical area.

Risks:

- wgpu-hal does not manage viewporter, `buffer_scale` or fractional scale.
- The renderer currently assumes `logical == physical` in several passes;
  every scissor and texture extent must be audited.
- Filter/mask quality can change if the scale is applied twice.

## Phase 2 — Multi-output (3–5 days)

- [ ] Replace the single `WaylandState` surface/renderer/runtime with a map
      keyed by output (for example `HashMap<u32, OutputSurface>`).
- [ ] Create one layer surface per output at startup and on hotplug, passing
      `Some(&output)` to `create_layer_surface`.
- [ ] Give each output its own `Runtime`, `GpuRenderer` and viewport. Layout
      differs per output (`100vw`, media queries), so scenes cannot be shared
      blindly.
- [ ] Coordinate the config watcher: one watcher should trigger a reload on
      every runtime, rather than one watcher per output.
- [ ] Share decoded images and GIF frames through `Arc` where possible; keep
      one video pipeline per output only if required, and document the cost.
- [ ] Add output selection (`--output NAME` or config) for users who do not
      want the wallpaper on every screen.
- [ ] Render only dirty outputs; the event-loop timeout is the minimum across
      outputs.

Acceptance:

- Two monitors with different resolutions and scales both render correctly.
- Disconnecting or reconnecting a monitor does not crash or leak textures.
- No duplicate wallpaper on mirrored outputs.
- Memory and video cost are documented.

Risks:

- Per-output video pipelines decode the same file multiple times.
- Startup race: outputs may be discovered after the initial roundtrip.
- Destruction order: drop the wgpu surface/renderer before its layer surface.

## Phase 3 — Output lifecycle (1–2 days)

- [ ] Implement `OutputHandler::new_output`, `update_output` and
      `output_destroyed` against the output map.
- [ ] Handle mode/scale/transform changes: rely on the new layer-shell
      configure where possible; recreate the surface when the output is
      recreated.
- [ ] Implement `CompositorHandler::scale_factor_changed` as the fallback path
      when fractional scale is unavailable.
- [ ] Track `surface_enter` / `surface_leave` to map surfaces to outputs.
- [ ] On `closed` (per surface), remove only that output; exit when the map is
      empty.
- [ ] Add regression tests for scaling math and output mapping (pure
      functions, no compositor required).

Acceptance:

- Plug/unplug and resolution changes while running keep the correct wallpaper,
  size and scale.
- No stale `GpuRenderer` or layer surface remains after an output disappears.

## Phase 4 — Autostart and packaging (1 day)

- [ ] Add `packaging/kde/widdgyy.desktop`:
      `OnlyShowIn=KDE`, `NoDisplay=true`,
      `X-KDE-autostart-after=panel`, `X-KDE-autostart-phase=2`.
- [ ] Add an opt-in `scripts/install-kde-autostart.sh` (or
      `install-local-cli.sh --kde-autostart`) that copies the file to
      `~/.config/autostart/`.
- [ ] Add an optional systemd user unit with
      `After=plasma-plasmashell.service` and
      `PartOf=graphical-session.target` for users who prefer systemd.
- [ ] Decide whether the AUR package installs an autostart file by default;
      if yes, keep it opt-outable.
- [ ] Document logging and recovery (`RUST_LOG=widdgyy=debug`,
      `systemctl --user restart plasma-plasmashell`, removing the autostart
      file).
- [ ] Use the Phase 0 single-instance guard to avoid duplicates.

Acceptance:

- After login, widdgyy starts after plasmashell and the panel, with the
  correct layer.
- Restarting plasmashell does not hide widdgyy (Bottom layer is above the
  recreated desktop).
- A second manual launch exits cleanly instead of stacking another surface.

## Phase 5 — Desktop icons and plasmoids (decision gate)

Only needed if desktop icons, widgets or FolderView must stay visible. There
are two tracks; do not start both.

### 5A — Transparent Plasma wallpaper + KWin stacking script (3–5 days)

- [ ] Ship a small KPackage wallpaper plugin
      (`com.github.widdgyy.transparent`) whose `WallpaperItem` root draws
      nothing. It makes the Plasma desktop window alpha-capable.
- [ ] Install per screen and restart `plasma-plasmashell` once (an already
      created opaque Qt desktop cannot become transparent at runtime).
- [ ] Ship a KWin script that keeps widdgyy's surface below the Plasma
      desktop window, so Plasma can draw icons and widgets on top.
- [ ] In this mode, widdgyy must run with `Layer::Background` and namespace
      `"widdgyy"` (not the default KDE `Bottom`/`"desktop"`).
- [ ] Add install/uninstall commands and restore instructions.
- [ ] Reference implementation: `linux-wallpaperengine-kde-desktop`.

Acceptance:

- Icons, widgets, right-click, drag and selection keep working.
- The wallpaper is visible through the transparent Plasma background.
- Uninstalling restores the previous Plasma wallpaper.
- Multi-screen works per screen.

Risks:

- Plasma QML/KPackage API churn; one-time plasmashell restart; KWin script
  lifecycle; extra support burden.

### 5B — Native Plasma wallpaper plugin (2–4 weeks, high risk)

- [ ] Build a KPackage `com.github.widdgyy.wallpaper` with a `WallpaperItem`
      root.
- [ ] Choose the frame transport:
      - in-process rendering (requires porting or embedding the
        Vello/wgpu renderer in Qt Quick), or
      - an out-of-process DMA-BUF bridge with sync fences and format
        negotiation (the `waywallen-display` approach).
- [ ] Define the control channel (config reload, pause, per-screen state).
- [ ] Ensure a crash in the plugin cannot take down plasmashell, or accept and
      document the risk.
- [ ] Package and document installation.

Acceptance:

- Full desktop semantics: icons, widgets, right-click, virtual desktops,
  activities.
- Stable frame rate and no plasmashell crash under normal use.
- Clean uninstall.

Decision: implement 5B only if 5A cannot meet the requirement, or if the
project wants a single first-class Plasma integration.

## Phase 6 — Diagnostics, docs and release (1–2 days)

- [ ] Add `docs/KDE Plasma.md`: install, autostart, icons caveat, known
      limits, troubleshooting.
- [ ] Add `scripts/kde-diagnose.sh`:
      - session variables and Plasma/KWin versions;
      - `wayland-info` presence of layer-shell, fractional scale, viewporter;
      - `kscreen-doctor -o` output list and scales;
      - a KWin scripting dump of `resourceClass`, layer, window type and
        `desktopWindow` for `widdgyy`.
- [ ] Update the README platform table and limitations.
- [ ] Add a manual KDE checklist to `CONTRIBUTING.md`.
- [ ] Add `cargo test` CI if the repository does not have it yet.
- [ ] Write release notes for the KDE milestone.

## Test matrix

| Environment | Session | Scale | Outputs | Checks |
| --- | --- | --- | --- | --- |
| KDE Plasma 6.8 | Wayland | 100% | 1 | wallpaper, panel, Meta+D, right-click, restart |
| KDE Plasma 6.8 | Wayland | 125% | 1 | crisp text, filters, video |
| KDE Plasma 6.8 | Wayland | 150% | 1 | crisp text, layout unchanged |
| KDE Plasma 6.8 | Wayland | 100/125% | 2 | both screens, mixed scale, hotplug |
| Hyprland | Wayland | 100% | 1 | no regression |
| Hyprland | Wayland | 150% | 2 | no regression, per-output scale |
| Sway/labwc | Wayland | 100% | 1 | layer-shell smoke test |

GNOME/Mutter has no layer-shell and is out of scope.

## Milestones

- M1 — KDE single monitor: Phase 0 + 1.
- M2 — KDE multi-monitor: Phase 2 + 3.
- M3 — Login experience: Phase 4.
- M4 — Icons/plasmoids: 5A (or 5B if required).
- M5 — Documentation and release: Phase 6.

## Open questions

- Do we need desktop icons/plasmoids, or is the no-icon path enough?
- Should KDE mode be automatic or explicit (`WIDDGY_PLATFORM=kde`)?
- Is one process with per-output runtimes acceptable, or should each output
  run in its own process to isolate GPU/video cost?
- Is Plasma 5.27 support required? KWin 5 has a different layer behavior and
  would need a separate compatibility pass.
- HDR/color management and fractional-scale color handling are out of scope
  for this plan.
