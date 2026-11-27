//! No system-wide keybinds here: [`start`] refuses, and the caller keeps its in-window keybinds. A Linux hook needs the
//! X server's raw input events (XInput2) or the desktop portal's GlobalShortcuts on Wayland.

use crate::Part;

/// Never made on this platform; [`start`] refuses first.
pub struct Hook(());

/// Refuses: this platform has no system-wide keyboard hook yet.
pub fn start(
    shortcut: Vec<Part>,
    on_change: impl Fn(bool) + Send + Sync + 'static,
) -> Result<Hook, &'static str> {
    let _ = (shortcut, on_change);
    Err("System-wide keybinds are not available on this platform")
}

impl Hook {
    /// The keybind changed on the settings page.
    pub fn set_shortcut(&self, shortcut: Vec<Part>) {
        let _ = shortcut;
    }

    /// Lets go of the keybind.
    pub fn stop(self) {}
}
