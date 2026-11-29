// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Platform hosting. Currently Wayland layer-shell is the only backend.

pub mod instance;
pub mod session;
pub mod wayland;

pub use session::{LayerKind, Platform};
pub use wayland::run;

use std::collections::HashMap;
use std::hash::Hash;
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
    /// `--output`: create a surface only for the output with this wl_output
    /// name (for example `HDMI-A-1`). `None` covers every output.
    pub output: Option<String>,
}

/// `--output` selection.
///
/// The filter is intentionally passive: an output that does not exist yet is
/// not an error, the host keeps waiting for it to be announced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputFilter {
    name: Option<String>,
}

impl OutputFilter {
    pub fn new(name: Option<String>) -> Self {
        Self { name }
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn is_active(&self) -> bool {
        self.name.is_some()
    }

    /// Whether an output should receive a layer surface.
    pub fn accepts(&self, output_name: Option<&str>) -> bool {
        match self.name.as_deref() {
            None => true,
            Some(wanted) => output_name == Some(wanted),
        }
    }

    /// Log message used once while the requested output has not appeared.
    pub fn waiting_message(&self, available: &[String]) -> Option<String> {
        let wanted = self.name.as_deref()?;
        Some(if available.is_empty() {
            format!("waiting for output {wanted:?}: no output names reported yet")
        } else {
            format!(
                "waiting for output {wanted:?}; available outputs: {}",
                available.join(", ")
            )
        })
    }
}

/// Whether an output still needs a layer surface.
///
/// Kept pure (and generic over the map) so duplicate suppression and
/// `--output` selection can be tested without a compositor.
pub fn should_create_surface<K, V>(
    existing: &HashMap<K, V>,
    key: &K,
    filter: &OutputFilter,
    output_name: Option<&str>,
) -> bool
where
    K: Eq + Hash,
{
    !existing.contains_key(key) && filter.accepts(output_name)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{OutputFilter, should_create_surface};

    #[test]
    fn no_filter_accepts_every_output_including_unnamed_ones() {
        let filter = OutputFilter::new(None);
        assert!(filter.accepts(Some("HDMI-A-1")));
        assert!(filter.accepts(Some("DP-2")));
        assert!(filter.accepts(None));
        assert!(!filter.is_active());
        assert_eq!(filter.waiting_message(&["HDMI-A-1".to_string()]), None);
    }

    #[test]
    fn named_filter_requires_an_exact_name() {
        let filter = OutputFilter::new(Some("HDMI-A-1".to_string()));
        assert!(filter.accepts(Some("HDMI-A-1")));
        assert!(!filter.accepts(Some("HDMI-A-2")));
        assert!(!filter.accepts(Some("hdmi-a-1")));
        assert!(!filter.accepts(None));
        assert!(filter.is_active());
    }

    #[test]
    fn waiting_message_lists_available_outputs() {
        let filter = OutputFilter::new(Some("DOES-NOT-EXIST".to_string()));
        let message = filter
            .waiting_message(&["HDMI-A-1".to_string()])
            .expect("message");
        assert!(message.contains("DOES-NOT-EXIST"), "{message}");
        assert!(message.contains("HDMI-A-1"), "{message}");

        let message = filter.waiting_message(&[]).expect("message");
        assert!(message.contains("no output names"), "{message}");
    }

    #[test]
    fn duplicate_output_ids_do_not_create_a_second_surface() {
        let mut surfaces: HashMap<u32, &'static str> = HashMap::new();
        let filter = OutputFilter::new(None);

        assert!(should_create_surface(
            &surfaces,
            &7,
            &filter,
            Some("HDMI-A-1")
        ));
        surfaces.insert(7, "first");
        assert!(!should_create_surface(
            &surfaces,
            &7,
            &filter,
            Some("HDMI-A-1")
        ));
        assert!(should_create_surface(&surfaces, &8, &filter, Some("DP-1")));
        assert_eq!(surfaces.len(), 1);
        surfaces.remove(&7);
        assert!(should_create_surface(
            &surfaces,
            &7,
            &filter,
            Some("HDMI-A-1")
        ));
    }

    #[test]
    fn filtered_outputs_never_receive_a_surface() {
        let mut surfaces: HashMap<u32, ()> = HashMap::new();
        let filter = OutputFilter::new(Some("HDMI-A-1".to_string()));

        assert!(!should_create_surface(&surfaces, &1, &filter, Some("DP-1")));
        assert!(!should_create_surface(&surfaces, &2, &filter, None));
        assert!(should_create_surface(
            &surfaces,
            &3,
            &filter,
            Some("HDMI-A-1")
        ));
        surfaces.insert(3, ());
        assert!(!should_create_surface(
            &surfaces,
            &3,
            &filter,
            Some("HDMI-A-1")
        ));
    }
}
