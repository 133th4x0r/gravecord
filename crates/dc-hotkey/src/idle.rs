//! Read-only system input age. This does not change the account's presence or install an input hook.

#[cfg(windows)]
pub fn system_idle_ms() -> Option<u64> {
    use windows_sys::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let mut input = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // Both API timestamps use the same wrapping 32-bit millisecond clock.
    unsafe {
        if GetLastInputInfo(&mut input) == 0 {
            return None;
        }
        Some(u64::from(GetTickCount().wrapping_sub(input.dwTime)))
    }
}

/// X11: the screen saver extension's time since the last input. A Wayland session's X server only sees its own X
/// clients' input, so there is no answer under Wayland.
#[cfg(target_os = "linux")]
pub fn system_idle_ms() -> Option<u64> {
    use std::sync::OnceLock;
    use x11rb::connection::Connection;
    use x11rb::protocol::screensaver::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    static SERVER: OnceLock<Option<(RustConnection, u32)>> = OnceLock::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return None;
    }
    let (connection, root) = SERVER
        .get_or_init(|| {
            let (connection, screen) = x11rb::connect(None).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            Some((connection, root))
        })
        .as_ref()?;
    let info = connection
        .screensaver_query_info(*root)
        .ok()?
        .reply()
        .ok()?;
    Some(u64::from(info.ms_since_user_input))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn system_idle_ms() -> Option<u64> {
    None
}
