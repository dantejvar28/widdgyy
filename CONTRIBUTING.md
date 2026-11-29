# Contributing to Widdgyy

Thanks for your interest in contributing.

## Quick Start

1. Fork the repository and clone your fork.
2. Create a branch from `develop`:

```bash
git checkout -b feat/my-change
```

3. Install Rust 1.89+ and the system dependencies listed in the README.
4. Build and run:

```bash
cargo build
./target/debug/widdgyy
```

5. Optional: install the local binary:

```bash
./scripts/install-local-cli.sh
widdgyy
```

## Development Workflow

- Keep PRs focused and small.
- Write clear commit messages.
- Update docs when behavior changes.
- Add tests for bug fixes and new features.

## Code Style

- Run `cargo fmt` before committing.
- Run `cargo clippy --all-targets -- -D warnings` when possible.
- Keep the CSS layer typed: parse once, resolve at cascade time, never parse property strings inside a painter.
- Keep style families in their own modules (`css/properties/*`, `render/*_painter.rs`) instead of adding long `if property == ...` chains.
- Treat media/assets lifecycle explicitly: caches must stay bounded and `Drop` must release GPU/media resources.

## Tests and Checks

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```

`tests/offscreen_render.rs` renders a scene to a wgpu texture and reads the pixels back. It skips the GPU assertion when no adapter is available, so it still works in headless CI.

## KDE Plasma Manual Checklist

KWin and layer-shell behavior cannot be tested in headless CI. Changes touching `src/platform/`, the KDE docs or the autostart/icons scripts need a manual pass on KDE Plasma 6.8+ / Wayland. Run `./scripts/kde-diagnose.sh` first; it must exit 0.

- [ ] Build and start: `cargo build --release && ./target/release/widdgyy`; the wallpaper appears above the Plasma wallpaper and below normal windows.
- [ ] `Meta+D` ("Show Desktop") keeps the wallpaper visible; normal windows still cover it; the panel stays on top.
- [ ] Right-click on an empty desktop area opens Plasma's context menu (input passes through).
- [ ] Test scale 100%, 125% and 150% in System Settings -> Display & Monitor. At 125% the debug log must show `logical 1536x864, scale 1.250, physical 1920x1080` on a 1080p output, and text must stay crisp.
- [ ] Output selection: read the exact name from `kscreen-doctor -o` and run `./target/release/widdgyy --output HDMI-A-1`; only that screen gets the wallpaper. A wrong name must log `waiting for output ...; available outputs: ...` and keep running.
- [ ] Multi-monitor, when hardware is available: two outputs with different resolutions/scales (for example 100% + 150%). Both render, every output has its own `layer configure` line with the right logical -> physical size, and mirroring does not duplicate or hide the wallpaper. Mark manual-pending if the host has one output.
- [ ] Hotplug, when hardware is available: unplug/replug an output while widdgyy runs. The logs show `removed layer surface` and `created layer surface` for that output, with no crash or stale surface; when the compositor closes the last surface, widdgyy exits cleanly.
- [ ] Autostart: `./scripts/install-kde-autostart.sh install`, log out/in; exactly one process (`pgrep -c -x widdgyy` prints 1) starts after the panel. Uninstall it afterwards unless the test needs it.
- [ ] Icons mode: install `./scripts/install-kde-icons-integration.sh install`, run with `--layer background --namespace widdgyy`, select the transparent wallpaper, restart plasmashell once, and confirm icons/widgets/right-click work over the live wallpaper.
- [ ] Restart plasmashell (`systemctl --user restart plasma-plasmashell.service`); the wallpaper survives, or a widdgyy restart restores it.

State the tested Plasma/KWin version, scales and number of outputs in the PR. Two-monitor, mixed-scale, mirror and hotplug testing remain manual-pending until the hardware is available.

## Pull Requests

- Open a PR against `develop`.
- Fill in the PR template completely.
- Link related issues.
- Include screenshots or short videos for UI changes.
- Mention which CSS properties or sticker types are affected.

## Reporting Bugs

Use the bug report issue template and include:

- Linux distribution, compositor and GPU driver
- Rust version (`rustc --version`)
- Widdgyy version / commit
- Whether the issue happens with the sample config or a custom one
- Steps to reproduce
- Expected vs actual behavior
- Relevant logs (`RUST_LOG=widdgyy=debug`)

## License

By contributing, you agree that your contributions are licensed under GPL-3.0-or-later.
