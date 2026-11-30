// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Desktop session detection and layer defaults.
//!
//! KWin and wlroots compositors disagree on where a layer-shell surface must
//! live, so the host needs to know which family it is talking to. Detection is
//! a pure function over environment lookups to keep it testable without a
//! compositor.

use std::fmt;
use std::str::FromStr;

/// Compositor family the wallpaper targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// KDE Plasma (KWin): the wallpaper belongs on the `Bottom` layer so the
    /// Plasma desktop does not hide it.
    Kde,
    /// wlroots-family compositors (Hyprland, Sway, river, ...): use the
    /// conventional background layer.
    Wlroots,
}

impl Platform {
    pub fn default_layer(self) -> LayerKind {
        match self {
            Self::Kde => LayerKind::Bottom,
            Self::Wlroots => LayerKind::Background,
        }
    }

    pub fn default_namespace(self) -> &'static str {
        match self {
            Self::Kde => "desktop",
            Self::Wlroots => "widdgyy",
        }
    }
}

/// Layer-shell layer name accepted by `--layer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerKind {
    Background,
    Bottom,
}

impl LayerKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "background" => Some(Self::Background),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Bottom => "bottom",
        }
    }
}

impl FromStr for LayerKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
            .ok_or_else(|| format!("invalid layer {value:?}; expected background or bottom"))
    }
}

impl fmt::Display for LayerKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Environment variable that overrides session detection. Needed when the
/// graphical session variables are not inherited (for example systemd user
/// units started from a login shell).
pub const PLATFORM_ENV: &str = "WIDDGY_PLATFORM";

/// Detect the compositor family from environment lookups.
///
/// `WIDDGY_PLATFORM=kde|wlroots` wins; otherwise `KDE_FULL_SESSION` or a KDE
/// marker in `XDG_CURRENT_DESKTOP`/`XDG_SESSION_DESKTOP` selects KDE and
/// everything else defaults to the wlroots path.
pub fn detect_platform<F>(lookup: F) -> Platform
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(value) = lookup(PLATFORM_ENV) {
        match value.trim().to_ascii_lowercase().as_str() {
            "kde" | "plasma" => return Platform::Kde,
            "wlroots" | "hyprland" | "sway" => return Platform::Wlroots,
            other => log::warn!("unknown {PLATFORM_ENV}={other:?}; detecting the session instead"),
        }
    }
    if lookup("KDE_FULL_SESSION").is_some() {
        return Platform::Kde;
    }
    let kde = ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP"]
        .iter()
        .filter_map(|key| lookup(key))
        .any(|value| value.to_ascii_lowercase().contains("kde"));
    if kde {
        Platform::Kde
    } else {
        Platform::Wlroots
    }
}

/// Detect the compositor family of the running session.
pub fn detect_session_platform() -> Platform {
    detect_platform(|key| std::env::var(key).ok())
}

/// Convert a logical surface size to the buffer size in physical pixels.
///
/// Layer-shell configures carry logical (surface-local) sizes; the buffer is
/// sent at the fractional scale so KWin does not upscale it. Rounding is half
/// away from zero, as the fractional-scale protocol recommends for toplevels.
pub fn physical_size(logical: (u32, u32), scale: f64) -> (u32, u32) {
    fn axis(value: u32, scale: f64) -> u32 {
        (value as f64 * scale).round().max(1.0) as u32
    }
    (axis(logical.0, scale), axis(logical.1, scale))
}

#[cfg(test)]
mod tests {
    use super::{LayerKind, Platform, detect_platform, physical_size};

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_string())
        }
    }

    #[test]
    fn detects_kde_from_session_variables() {
        assert_eq!(
            detect_platform(env(&[("XDG_CURRENT_DESKTOP", "KDE")])),
            Platform::Kde
        );
        assert_eq!(
            detect_platform(env(&[("XDG_SESSION_DESKTOP", "KDE")])),
            Platform::Kde
        );
        assert_eq!(
            detect_platform(env(&[("KDE_FULL_SESSION", "true")])),
            Platform::Kde
        );
        // KDE's own value can be a colon-separated list.
        assert_eq!(
            detect_platform(env(&[("XDG_CURRENT_DESKTOP", "KDE:Plasma")])),
            Platform::Kde
        );
    }

    #[test]
    fn defaults_to_wlroots_for_other_sessions_and_missing_variables() {
        assert_eq!(
            detect_platform(env(&[("XDG_CURRENT_DESKTOP", "Hyprland")])),
            Platform::Wlroots
        );
        assert_eq!(detect_platform(env(&[])), Platform::Wlroots);
    }

    #[test]
    fn platform_override_beats_session_variables() {
        assert_eq!(
            detect_platform(env(&[
                ("WIDDGY_PLATFORM", "kde"),
                ("XDG_CURRENT_DESKTOP", "Hyprland"),
            ])),
            Platform::Kde
        );
        assert_eq!(
            detect_platform(env(&[
                ("WIDDGY_PLATFORM", "wlroots"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
            ])),
            Platform::Wlroots
        );
        // Unknown overrides fall back to detection.
        assert_eq!(
            detect_platform(env(&[
                ("WIDDGY_PLATFORM", "gnome"),
                ("XDG_CURRENT_DESKTOP", "KDE"),
            ])),
            Platform::Kde
        );
    }

    #[test]
    fn defaults_match_the_platform() {
        assert_eq!(Platform::Kde.default_layer(), LayerKind::Bottom);
        assert_eq!(Platform::Kde.default_namespace(), "desktop");
        assert_eq!(Platform::Wlroots.default_layer(), LayerKind::Background);
        assert_eq!(Platform::Wlroots.default_namespace(), "widdgyy");
        assert_eq!(LayerKind::parse("Bottom"), Some(LayerKind::Bottom));
        assert_eq!(LayerKind::parse("BACKGROUND"), Some(LayerKind::Background));
        assert_eq!(LayerKind::parse("top"), None);
    }

    #[test]
    fn rounds_physical_sizes_half_away_from_zero() {
        assert_eq!(physical_size((1536, 864), 1.25), (1920, 1080));
        assert_eq!(physical_size((100, 50), 1.5), (150, 75));
        assert_eq!(physical_size((11, 7), 1.25), (14, 9));
        assert_eq!(physical_size((1920, 1080), 1.0), (1920, 1080));
        // Never configure a zero-sized buffer.
        assert_eq!(physical_size((0, 0), 1.25), (1, 1));
    }
}
