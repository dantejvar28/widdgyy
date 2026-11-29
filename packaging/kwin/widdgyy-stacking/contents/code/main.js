// SPDX-FileCopyrightText: 2026 Daniel
// SPDX-License-Identifier: GPL-3.0-or-later

// Keep widdgyy's Background layer surface underneath the Plasma desktop
// window. Plasma draws icons, widgets and the context menu in that window, so
// the wallpaper must be below it rather than in the Bottom layer above it.
//
// workspace.constrain(below, above) has existed since KWin 6.5 and is present
// in the KWin 6.8 branch. The script only changes the stacking order of
// windows whose executable is named "widdgyy"; it never raises, lowers, hides
// or otherwise changes a Plasma window.

"use strict";

const WIDDGY_RESOURCE = "widdgyy";
const PLASMA_RESOURCE = "plasmashell";

function normalized(value) {
    return String(value === undefined || value === null ? "" : value).toLowerCase();
}

function isWiddgyyWindow(window) {
    if (!window || window.deleted) {
        return false;
    }
    return normalized(window.resourceClass) === WIDDGY_RESOURCE
        || normalized(window.resourceName) === WIDDGY_RESOURCE;
}

function isPlasmaDesktopWindow(window) {
    if (!window || window.deleted || !window.desktopWindow) {
        return false;
    }
    return normalized(window.resourceClass) === PLASMA_RESOURCE
        || normalized(window.resourceName) === PLASMA_RESOURCE;
}

function currentWindows(extraWindow) {
    let windows = [];
    if (workspace.stackingOrder) {
        windows = workspace.stackingOrder.slice();
    } else if (workspace.windowList) {
        // Compatibility with older KWin scripting wrappers.
        windows = workspace.windowList();
    }
    if (extraWindow && windows.indexOf(extraWindow) === -1) {
        windows.push(extraWindow);
    }
    return windows;
}

function synchronize(extraWindow) {
    const windows = currentWindows(extraWindow);
    const desktops = windows.filter(isPlasmaDesktopWindow);
    if (desktops.length === 0) {
        return;
    }

    for (const wallpaper of windows) {
        if (!isWiddgyyWindow(wallpaper)) {
            continue;
        }
        for (const desktop of desktops) {
            // Idempotent: KWin ignores a constraint that already exists.
            workspace.constrain(wallpaper, desktop);
        }
    }
}

// windowAdded also covers plasmashell restarts and newly started widdgyy
// processes. windowRemoved lets KWin drop the constraints it owns for the
// window that went away, after which the remaining pairs are reasserted.
workspace.windowAdded.connect(function (window) {
    if (isWiddgyyWindow(window) || isPlasmaDesktopWindow(window)) {
        synchronize(window);
    }
});

workspace.windowRemoved.connect(function () {
    synchronize(null);
});

// Apply the constraint to windows that already existed when the script was
// enabled in System Settings.
synchronize(null);
