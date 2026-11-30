// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Window
import org.kde.plasma.plasmoid

/*
 * Transparent Plasma wallpaper for widdgyy's desktop-icons mode.
 *
 * Plasma draws the wallpaper, desktop icons and widgets in one layer-shell
 * window. This item draws no pixels at all. The Binding below makes that
 * window's clear colour transparent, which lets the widdgyy surface on the
 * Background layer show through while Plasma keeps drawing icons, widgets,
 * selection, drag and the context menu on top.
 *
 * The wallpaper is intentionally non-interactive: it installs no MouseArea,
 * no handlers and no input items. Plasma's own desktop input is untouched.
 */
WallpaperItem {
    id: root

    // DesktopView creates the desktop window with an opaque black clear colour.
    // Restoring the previous value keeps Plasma usable if this plugin is
    // unloaded at runtime.
    Binding {
        target: root.Window.window
        property: "color"
        value: "transparent"
        when: root.Window.window !== null
        restoreMode: Binding.RestoreBindingOrValue
    }
}
