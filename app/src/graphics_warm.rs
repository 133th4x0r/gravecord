//! Loads the graphics driver and DirectWrite beside the rest of the start. gpui makes its text system and its Direct3D
//! device one after the other on the UI thread before it runs the app, and most of that time is the first use in the
//! process: the driver's libraries, its adapter and shader cache, the system's font collection. The same calls made
//! here first, on threads of their own, leave the UI thread the short second ones.

use std::sync::mpsc;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
    D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory5,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIFactory6,
};

/// Keeps the device made here until gpui has its own: the driver unloads with its last device. Dropping it lets go.
pub(crate) struct Warm {
    _held: mpsc::Sender<()>,
}

/// Returns at once. Without a usable graphics card nothing is held, and gpui finds and reports that itself.
pub(crate) fn start() -> Warm {
    let _ = std::thread::Builder::new()
        .name("warm-dwrite".to_owned())
        .spawn(|| {
            let _ = fonts();
            crate::start_trace::mark("warm_dwrite");
        });
    hold(|| {
        let device = device(0);
        crate::start_trace::mark("warm_d3d");
        device
    })
}

/// Makes a value on a thread of its own and keeps it there until the returned [`Warm`] is dropped.
fn hold<T>(make: impl FnOnce() -> T + Send + 'static) -> Warm {
    let (held, released) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("warm-d3d".to_owned())
        .spawn(move || {
            let made = make();
            let _ = released.recv();
            drop(made);
        });
    Warm { _held: held }
}
/// A device as gpui's `directx_devices.rs` makes it, on one adapter.
fn device(adapter: u32) -> windows::core::Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS::default())?;
        let adapter = factory.EnumAdapters(adapter)?;
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            Some(&[
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
            ]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

/// The shared factory and the system's font collection, which every later caller in the process is handed.
fn fonts() -> windows::core::Result<()> {
    unsafe {
        let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(false, &mut collection, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    struct Told(mpsc::Sender<&'static str>);

    impl Drop for Told {
        fn drop(&mut self) {
            let _ = self.0.send("dropped");
        }
    }

    #[test]
    fn what_is_made_is_kept_until_the_guard_goes() {
        let (tell, told) = mpsc::channel();
        let warm = hold(move || {
            let _ = tell.send("made");
            Told(tell)
        });
        let wait = Duration::from_secs(20);
        assert_eq!(told.recv_timeout(wait), Ok("made"));
        assert!(told.recv_timeout(Duration::from_millis(50)).is_err());
        drop(warm);
        assert_eq!(told.recv_timeout(wait), Ok("dropped"));
    }

    /// The start does not wait for a slow driver: the guard can go before the device is there, which then goes too.
    #[test]
    fn a_guard_dropped_early_waits_for_nothing() {
        let (tell, told) = mpsc::channel();
        let (go, gate) = mpsc::channel::<()>();
        let warm = hold(move || {
            let _ = gate.recv();
            Told(tell)
        });
        drop(warm);
        assert!(told.try_recv().is_err());
        drop(go);
        assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok("dropped"));
    }

    #[test]
    fn a_missing_adapter_is_an_error_not_a_panic() {
        assert!(device(u32::MAX).is_err());
    }
}
