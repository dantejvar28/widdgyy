// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform hosting. Currently Wayland layer-shell is the only backend.

pub mod instance;
pub mod session;
pub mod wayland;

pub use session::{LayerKind, Platform};
pub use wayland::run;

use std::path::PathBuf;

/// Values resolved by the CLI and handed to the platform host.
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub config_path: Option<PathBuf>,
    /// `--layer`: overrides the platform default (`bottom` on KDE,
    /// `background` elsewhere).
    pub layer: Option<LayerKind>,
    /// `--namespace`: overrides the layer-shell namespace.
    pub namespace: Option<String>,
}
