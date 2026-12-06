//! Windows Graphics Capture written directly over the `windows` crate: a free-threaded frame pool on a D3D11 device,
//! one staging texture, and tightly packed BGRA frames handed to a callback. Serein uses the `windows-capture` crate
//! (`crates/discord-voice/src/screen/capture_windows.rs`, MIT OR Apache-2.0) which needs `windows` 0.61; this does the
//! same job on 0.62 so the workspace keeps one version. The consent handling and the error wording are Serein's.
#![allow(unsafe_code)]

use super::SourceId;
use crate::picture::pack_plane;
use crate::{Error, Layout, Picture, Result};
use std::mem::ManuallyDrop;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::{
        Capture::{
            Direct3D11CaptureFramePool, GraphicsCaptureAccess, GraphicsCaptureAccessKind,
            GraphicsCaptureItem, GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus,
    System::DispatcherQueueController,
    Win32::{
        Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
            DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_MODE_INFO,
            DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL,
            DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
            GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
        },
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HMODULE, HWND, LUID, RECT},
        Graphics::{
            Direct3D::{
                D3D_DRIVER_TYPE_HARDWARE, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                D3D11_SRV_DIMENSION_TEXTURE2D,
                Fxc::{D3DCOMPILE_IEEE_STRICTNESS, D3DCompile},
                ID3DBlob,
            },
            Direct3D11::*,
            Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
            Dxgi::{
                Common::{
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601, DXGI_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM,
                    DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_RATIONAL,
                    DXGI_SAMPLE_DESC,
                },
                IDXGIDevice, IDXGIDevice3,
            },
            Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow},
        },
        Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager},
        System::Com::CoIncrementMTAUsage,
        System::WinRT::{
            CreateDispatcherQueueController, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            DispatcherQueueOptions,
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_MULTITHREADED, RoInitialize,
        },
        UI::WindowsAndMessaging::{
            DispatchMessageW, IsIconic, IsWindow, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
            WM_QUIT,
        },
    },
    core::{IInspectable, IUnknown, Interface, PCSTR},
};

const FRAME_POOL_LIMIT: usize = 2;
const POOL_BUFFERS: i32 = 3;
const MAX_NV12_SLOTS: usize = 6;
const MAX_VPIV_CACHE: usize = 4;

/// Whether zero-copy GPU WGC -> NV12 -> Media Foundation H.264 encoding is enabled (`GRAVECORD_GPU_ENCODE=0` forces
/// the CPU readback path for debugging or fallback).
pub(crate) fn gpu_encode_enabled() -> bool {
    std::env::var("GRAVECORD_GPU_ENCODE")
        .map(|value| value.trim() != "0")
        .unwrap_or(true)
}

#[inline]
fn pack_luid(luid: LUID) -> u64 {
    ((luid.HighPart as u32 as u64) << 32) | (luid.LowPart as u64)
}

/// Aspect-preserving centered letterbox rectangle `(x, y, width, height)` matching [`crate::convert::to_yuv420_vec`].
pub(crate) fn letterbox_rect(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> (u32, u32, u32, u32) {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return (0, 0, 0, 0);
    }
    let scale = (f64::from(dst_w) / f64::from(src_w)).min(f64::from(dst_h) / f64::from(src_h));
    let scaled_w = ((f64::from(src_w) * scale).round() as u32).clamp(1, dst_w);
    let scaled_h = ((f64::from(src_h) * scale).round() as u32).clamp(1, dst_h);
    let x = (dst_w - scaled_w) / 2;
    let y = (dst_h - scaled_h) / 2;
    (x, y, scaled_w, scaled_h)
}

unsafe fn com_refcount<T: Interface>(object: &T) -> u32 {
    let raw = object.as_raw();
    // SAFETY: every COM interface inherits `IUnknown` at vtable offset 0; AddRef + Release is a net no-op.
    unsafe {
        let vtable = object.assume_vtable::<IUnknown>();
        let _ = (vtable.AddRef)(raw);
        (vtable.Release)(raw)
    }
}

fn e_fail() -> windows::core::Error {
    windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4005_u32 as i32))
}

struct ClosingFrame(Option<windows::Graphics::Capture::Direct3D11CaptureFrame>);

impl ClosingFrame {
    fn as_ref(&self) -> Option<&windows::Graphics::Capture::Direct3D11CaptureFrame> {
        self.0.as_ref()
    }

    fn close_now(&mut self) {
        if let Some(frame) = self.0.take() {
            let _ = frame.Close();
        }
    }
}

impl Drop for ClosingFrame {
    fn drop(&mut self) {
        self.close_now();
    }
}

fn drain_latest<T>(mut next: impl FnMut() -> Option<T>) -> Option<T> {
    let mut latest = next()?;
    while let Some(newer) = next() {
        latest = newer;
    }
    Some(latest)
}

struct BufferPool {
    buffers: Mutex<Vec<Vec<u8>>>,
    closed: AtomicBool,
}

impl BufferPool {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            buffers: Mutex::new(Vec::with_capacity(FRAME_POOL_LIMIT)),
            closed: AtomicBool::new(false),
        })
    }

    fn take(&self, needed: usize) -> Vec<u8> {
        let mut buf = if self.closed.load(Ordering::Acquire) {
            Vec::new()
        } else {
            let mut pool = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(index) = pool.iter().position(|b| b.capacity() >= needed) {
                pool.swap_remove(index)
            } else {
                pool.pop().unwrap_or_default()
            }
        };
        buf.clear();
        if buf.capacity() < needed {
            buf.reserve(needed);
        }
        buf
    }

    fn put(&self, mut buf: Vec<u8>) {
        if buf.capacity() == 0 || self.closed.load(Ordering::Acquire) {
            return;
        }
        buf.clear();
        let mut pool = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
        if !self.closed.load(Ordering::Acquire) && pool.len() < FRAME_POOL_LIMIT {
            pool.push(buf);
        }
    }

    fn drain(&self) {
        let dropped = {
            let mut pool = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *pool)
        };
        drop(dropped);
    }

    fn clear(&self) {
        let dropped = {
            let mut pool = self.buffers.lock().unwrap_or_else(|e| e.into_inner());
            self.closed.store(true, Ordering::Release);
            std::mem::take(&mut *pool)
        };
        drop(dropped);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.buffers.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

struct Nv12Slot {
    vpov: Option<(u64, ID3D11VideoProcessorOutputView)>,
    y_rtv: Option<ID3D11RenderTargetView>,
    uv_rtv: Option<ID3D11RenderTargetView>,
    texture: ID3D11Texture2D,
    /// Baseline COM refcount of `texture` when only this slot (and its cached views) hold references.
    idle_refcount: u32,
}

// SAFETY: `ID3D11Texture2D` and its views belong to a multithread-protected D3D11 device; writes only occur when
// `Arc::strong_count == 1` under the `Reader` mutex, and external encoder reads are synchronized by D3D11 FIFO
// ordering plus `com_refcount <= idle_refcount`.
unsafe impl Send for Nv12Slot {}
unsafe impl Sync for Nv12Slot {}

/// Lease on one pooled GPU-resident `DXGI_FORMAT_NV12` texture slot.
pub(crate) struct GpuFrame {
    slot: Arc<Nv12Slot>,
    pub out_width: u32,
    pub out_height: u32,
    /// Letterboxed content rectangle `(x, y, width, height)` inside `(out_width, out_height)`.
    pub content_rect: (u32, u32, u32, u32),
}

impl GpuFrame {
    pub(crate) fn texture(&self) -> &ID3D11Texture2D {
        &self.slot.texture
    }
}

/// A captured picture: either tightly packed CPU BGRA (`data`, `gpu: None`) or a zero-copy GPU NV12 texture lease
/// (`gpu: Some`, `data` empty with zero host allocation).
pub(crate) struct Frame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    /// When the system handed the picture over, before the read-back: its RTP timestamp, so the encode time does not
    /// jitter the viewers' playout.
    pub at: Instant,
    /// Whether this frame was captured from an HDR scRGB pool and tonemapped to SDR BGRA.
    pub hdr: bool,
    pub gpu: Option<GpuFrame>,
    pool: Option<Arc<BufferPool>>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        let data = std::mem::take(&mut self.data);
        if let Some(pool) = self.pool.take() {
            pool.put(data);
        }
    }
}

/// `E_ACCESSDENIED`; Windows 11's "Screenshots and screen recording" privacy setting returns it.
const ACCESS_DENIED: u32 = 0x8007_0005;
/// Windows 11 blocks programmatic capture for applications the user has not allowed.
const DENIED: &str = "Windows blocked screen capture for this app; allow it in Settings, Privacy & security, Screenshots and screen recording";
/// How often a pending consent wait checks whether the share was cancelled.
const CONSENT_POLL: Duration = Duration::from_millis(50);
/// A consent prompt nobody answers must not hold a share forever.
const CONSENT_TIMEOUT: Duration = Duration::from_secs(20);

/// Moves a value to another thread when the caller guarantees it is used under a lock, one thread at a time.
struct Locked<T>(T);
// SAFETY: every use goes through the Mutex that owns it, so the value is touched by one thread at a time, and D3D11
// devices created without the single-threaded flag are free-threaded.
unsafe impl<T> Send for Locked<T> {}

/// The part of a captured texture a share sends, in texture pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A window's client area inside its capture, from screen rectangles: the capture covers the window's extended frame
/// bounds (`frame`, left/top/right/bottom), the client area starts at `client_origin` on screen and is `client_size`
/// big. The part of the client area inside the `content` WGC delivered, cut to even sides, so a share at the source's
/// size encodes the client area pixel for pixel (a borderless window's client area can reach a pixel past its frame).
/// `None` when there is no usable client area (a minimized window): the whole frame.
pub(crate) fn client_crop(
    frame: (i32, i32, i32, i32),
    client_origin: (i32, i32),
    client_size: (u32, u32),
    content: (u32, u32),
) -> Option<Crop> {
    let left = i64::from(client_origin.0) - i64::from(frame.0);
    let top = i64::from(client_origin.1) - i64::from(frame.1);
    let right = (left + i64::from(client_size.0)).min(i64::from(content.0));
    let bottom = (top + i64::from(client_size.1)).min(i64::from(content.1));
    let (x, y) = (left.max(0), top.max(0));
    let width = u32::try_from(right - x).ok()? & !1;
    let height = u32::try_from(bottom - y).ok()? & !1;
    let (x, y) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
    (width >= 2 && height >= 2).then_some(Crop {
        x,
        y,
        width,
        height,
    })
}

struct Reader {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    d3d: IDirect3DDevice,
    staging: Option<(ID3D11Texture2D, u32, u32, DXGI_FORMAT)>,
    /// A shared window, cropped to its client area; `None` for a display.
    window: Option<HWND>,
    last_size: SizeInt32,
    pool_format: DirectXPixelFormat,
    sdr_white_scrgb: f32,
    tonemapper: Option<HdrTonemapper>,
    gpu_pipeline: Option<GpuNv12Pipeline>,
    buffers: Arc<BufferPool>,
    stopped: bool,
}

const TONEMAP_HLSL: &[u8] = b"
cbuffer Params : register(b0) {
    uint crop_x;
    uint crop_y;
    float inv_sdr_white;
    float _pad;
};
Texture2D<float4> srcTex : register(t0);

float4 VSMain(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float linear_to_srgb(float v) {
    v = saturate(v);
    return (v <= 0.0031308) ? (v * 12.92) : (1.055 * pow(max(v, 0.0031308), 1.0 / 2.4) - 0.055);
}

float sanitize_scrgb(float v) {
    uint bits = asuint(v);
    if ((bits & 0x7F800000u) == 0x7F800000u) {
        if ((bits & 0x007FFFFFu) != 0u) return 0.0;
        return (bits == 0x7F800000u) ? 125.0 : 0.0;
    }
    return clamp(v, 0.0, 125.0);
}

float4 PSMain(float4 pos : SV_Position) : SV_Target {
    float3 rgb = srcTex.Load(int3(int(pos.x) + int(crop_x), int(pos.y) + int(crop_y), 0)).rgb;
    rgb = float3(sanitize_scrgb(rgb.r), sanitize_scrgb(rgb.g), sanitize_scrgb(rgb.b));
    float3 c = rgb * inv_sdr_white;
    float peak = max(c.r, max(c.g, c.b));
    const float KNEE = 0.85;
    if (peak > KNEE) {
        float excess = peak - KNEE;
        float head = 1.0 - KNEE;
        float new_peak = KNEE + head * (excess / (head + excess));
        c *= (new_peak / peak);
    }
    return float4(linear_to_srgb(c.r), linear_to_srgb(c.g), linear_to_srgb(c.b), 1.0);
}
";

#[repr(C)]
#[derive(Clone, Copy)]
struct TonemapParams {
    crop_x: u32,
    crop_y: u32,
    inv_sdr_white: f32,
    _pad: f32,
}

struct HdrTonemapper {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    rs: ID3D11RasterizerState,
    cb: ID3D11Buffer,
    rt: Option<(ID3D11Texture2D, ID3D11RenderTargetView, u32, u32)>,
}

fn compile_hlsl_source(
    source: &[u8],
    entry: &[u8],
    target: &[u8],
    flags: u32,
) -> windows::core::Result<ID3DBlob> {
    let mut code = None;
    // SAFETY: `source` is valid ASCII HLSL; `entry` and `target` are NUL-terminated.
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            flags,
            0,
            &mut code,
            None,
        )?;
    }
    code.ok_or_else(e_fail)
}

fn compile_hlsl(entry: &[u8], target: &[u8]) -> windows::core::Result<ID3DBlob> {
    // `D3DCOMPILE_IEEE_STRICTNESS` (/Gis) preserves strict IEEE-754 float semantics in the tonemapper.
    compile_hlsl_source(TONEMAP_HLSL, entry, target, D3DCOMPILE_IEEE_STRICTNESS)
}

impl HdrTonemapper {
    fn new(device: &ID3D11Device) -> windows::core::Result<Self> {
        let vs_blob = compile_hlsl(b"VSMain\0", b"vs_5_0\0")?;
        let ps_blob = compile_hlsl(b"PSMain\0", b"ps_5_0\0")?;
        let mut vs = None;
        let mut ps = None;
        // SAFETY: shader blobs come from D3DCompile above and live for the duration of creation.
        unsafe {
            let vs_bytes = std::slice::from_raw_parts(
                vs_blob.GetBufferPointer().cast::<u8>(),
                vs_blob.GetBufferSize(),
            );
            device.CreateVertexShader(vs_bytes, None, Some(&mut vs))?;
            let ps_bytes = std::slice::from_raw_parts(
                ps_blob.GetBufferPointer().cast::<u8>(),
                ps_blob.GetBufferSize(),
            );
            device.CreatePixelShader(ps_bytes, None, Some(&mut ps))?;
        }
        let rs_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: false.into(),
            ..Default::default()
        };
        let mut rs = None;
        unsafe { device.CreateRasterizerState(&rs_desc, Some(&mut rs))? };
        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<TonemapParams>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut cb = None;
        unsafe { device.CreateBuffer(&cb_desc, None, Some(&mut cb))? };
        match (vs, ps, rs, cb) {
            (Some(vs), Some(ps), Some(rs), Some(cb)) => Ok(Self {
                vs,
                ps,
                rs,
                cb,
                rt: None,
            }),
            _ => Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8000_4005_u32 as i32,
            ))),
        }
    }

    /// Runs the HDR scRGB -> sRGB BGRA tonemap pass into the cached GPU render target and returns a handle to it.
    ///
    /// # Safety
    /// Caller guarantees `src_tex` is an `R16G16B16A16_FLOAT` texture at least `crop.x + crop.width` by
    /// `crop.y + crop.height`.
    unsafe fn tonemap_to_rt(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        crop: Crop,
        sdr_white_scrgb: f32,
    ) -> windows::core::Result<ID3D11Texture2D> {
        if self
            .rt
            .as_ref()
            .is_none_or(|(_, _, w, h)| *w != crop.width || *h != crop.height)
        {
            let rt_desc = D3D11_TEXTURE2D_DESC {
                Width: crop.width,
                Height: crop.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut rt_tex = None;
            unsafe { device.CreateTexture2D(&rt_desc, None, Some(&mut rt_tex))? };
            let rt_tex = rt_tex.ok_or_else(e_fail)?;
            let mut rtv = None;
            unsafe { device.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv))? };
            let rtv = rtv.ok_or_else(e_fail)?;
            self.rt = Some((rt_tex, rtv, crop.width, crop.height));
        }
        let Some((rt_tex, rtv, _, _)) = self.rt.as_ref() else {
            return Err(e_fail());
        };
        let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(src_tex, Some(&srv_desc), Some(&mut srv))? };
        let params = TonemapParams {
            crop_x: crop.x,
            crop_y: crop.y,
            inv_sdr_white: 1.0 / sdr_white_scrgb.max(0.5),
            _pad: 0.0,
        };
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: crop.width as f32,
            Height: crop.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            context.UpdateSubresource(&self.cb, 0, None, (&raw const params).cast(), 0, 0);
            context.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            context.RSSetViewports(Some(&[vp]));
            context.RSSetState(&self.rs);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            context.PSSetShaderResources(0, Some(&[srv]));
            context.Draw(3, 0);
            // Unbind SRV and RTV immediately so the WGC frame texture and RT have no lingering bindings.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(Some(&[None]), None);
        }
        Ok(rt_tex.clone())
    }

    /// Runs the HDR scRGB -> sRGB BGRA tonemap pass into `staging`.
    ///
    /// # Safety
    /// Caller guarantees `src_tex` is an `R16G16B16A16_FLOAT` texture at least `crop.x + crop.width` by
    /// `crop.y + crop.height`, and `staging` is a `B8G8R8A8_UNORM` staging texture of size `(crop.width, crop.height)`.
    unsafe fn tonemap_to_staging(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        crop: Crop,
        sdr_white_scrgb: f32,
        staging: &ID3D11Texture2D,
    ) -> windows::core::Result<()> {
        // SAFETY: forwarded from caller's contract.
        unsafe {
            let rt_tex = self.tonemap_to_rt(device, context, src_tex, crop, sdr_white_scrgb)?;
            context.CopyResource(staging, &rt_tex);
        }
        Ok(())
    }
}

const NV12_HLSL: &[u8] = b"
cbuffer Nv12Params : register(b0) {
    float2 uv_origin;
    float2 uv_size;
    float2 lb_origin;
    float2 lb_size;
};
Texture2D<float4> srcTex : register(t0);
SamplerState linearSamp : register(s0);

float4 VSMain(uint id : SV_VertexID) : SV_Position {
    float2 uv = float2((id << 1) & 2, id & 2);
    return float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float3 sample_rgb(float2 dst_px, float2 half_texel) {
    if (dst_px.x < lb_origin.x || dst_px.y < lb_origin.y
        || dst_px.x >= lb_origin.x + lb_size.x
        || dst_px.y >= lb_origin.y + lb_size.y) {
        return float3(0.0, 0.0, 0.0);
    }
    float2 rel = (dst_px - lb_origin + 0.5) / lb_size;
    float2 uv_min = uv_origin + half_texel;
    float2 uv_max = max(uv_min, uv_origin + uv_size - half_texel);
    float2 uv = clamp(uv_origin + rel * uv_size, uv_min, uv_max);
    return srcTex.SampleLevel(linearSamp, uv, 0).rgb * 255.0;
}

float PSY(float4 pos : SV_Position) : SV_Target {
    uint sw, sh;
    srcTex.GetDimensions(sw, sh);
    float2 half_texel = 0.5 / max(float2(sw, sh), 1.0);
    float3 rgb = sample_rgb(floor(pos.xy), half_texel);
    float y = ((66.0 * rgb.r + 129.0 * rgb.g + 25.0 * rgb.b) / 256.0 + 16.0) / 255.0;
    return saturate(y);
}

float2 PSUV(float4 pos : SV_Position) : SV_Target {
    uint sw, sh;
    srcTex.GetDimensions(sw, sh);
    float2 half_texel = 0.5 / max(float2(sw, sh), 1.0);
    float2 base = floor(pos.xy) * 2.0;
    float3 rgb = 0.25 * (
        sample_rgb(base, half_texel)
        + sample_rgb(base + float2(1.0, 0.0), half_texel)
        + sample_rgb(base + float2(0.0, 1.0), half_texel)
        + sample_rgb(base + float2(1.0, 1.0), half_texel)
    );
    float u = ((-38.0 * rgb.r - 74.0 * rgb.g + 112.0 * rgb.b) / 256.0 + 128.0) / 255.0;
    float v = ((112.0 * rgb.r - 94.0 * rgb.g - 18.0 * rgb.b) / 256.0 + 128.0) / 255.0;
    return float2(saturate(u), saturate(v));
}
";

#[repr(C)]
#[derive(Clone, Copy)]
struct Nv12Params {
    uv_origin: [f32; 2],
    uv_size: [f32; 2],
    lb_origin: [f32; 2],
    lb_size: [f32; 2],
}

/// Fixed-function D3D11 video processor converting BGRA -> letterboxed BT.601 studio-range NV12.
struct VideoProcConverter {
    /// Cached per-texture input views for the current `generation` (declared first so views drop before
    /// `processor`/`enumerator`/`video_device`). Cleared before `pool.Recreate`, on processor rebuild, and on stop.
    input_views: Vec<(usize, ID3D11VideoProcessorInputView)>,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    video_context1: Option<ID3D11VideoContext1>,
    enumerator: Option<ID3D11VideoProcessorEnumerator>,
    processor: Option<ID3D11VideoProcessor>,
    src_size: (u32, u32),
    dst_size: (u32, u32),
    generation: u64,
}

impl VideoProcConverter {
    fn new(device: &ID3D11Device, context: &ID3D11DeviceContext) -> windows::core::Result<Self> {
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;
        let video_context1: Option<ID3D11VideoContext1> = context.cast().ok();
        Ok(Self {
            input_views: Vec::with_capacity(MAX_VPIV_CACHE),
            video_device,
            video_context,
            video_context1,
            enumerator: None,
            processor: None,
            src_size: (0, 0),
            dst_size: (0, 0),
            generation: 0,
        })
    }

    fn clear_input_views(&mut self) {
        self.input_views.clear();
    }

    fn ensure_processor(
        &mut self,
        src_size: (u32, u32),
        dst_size: (u32, u32),
    ) -> windows::core::Result<()> {
        if self.processor.is_some() && self.src_size == src_size && self.dst_size == dst_size {
            return Ok(());
        }
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            InputWidth: src_size.0,
            InputHeight: src_size.1,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            OutputWidth: dst_size.0,
            OutputHeight: dst_size.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        // SAFETY: queries fixed-function D3D11 video processor format support and creates processor state.
        unsafe {
            let enumerator = self.video_device.CreateVideoProcessorEnumerator(&desc)?;
            let in_flags = enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)?;
            let out_flags = enumerator.CheckVideoProcessorFormat(DXGI_FORMAT_NV12)?;
            if (in_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32) == 0
                || (out_flags & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32) == 0
            {
                return Err(e_fail());
            }
            let processor = self.video_device.CreateVideoProcessor(&enumerator, 0)?;
            self.video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            self.video_context
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            if let Some(ctx1) = &self.video_context1 {
                ctx1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                ctx1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
                );
            } else {
                // D3D11_VIDEO_PROCESSOR_COLOR_SPACE: bits 4..5 are Nominal_Range (1 = 16..235, 2 = 0..255);
                // RGB_Range = 0 (full 0..255), YCbCr_Matrix = 0 (BT.601).
                let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 };
                let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 };
                self.video_context
                    .VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
                self.video_context
                    .VideoProcessorSetOutputColorSpace(&processor, &out_cs);
            }
            // Studio-range BT.601 black (Y=16, Cb=128, Cr=128) so letterbox bars match `convert.rs` instead of
            // writing out-of-range superblack Y=0 on drivers that skip nominal-range mapping for RGBA backgrounds.
            let bg = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    YCbCr: D3D11_VIDEO_COLOR_YCbCrA {
                        Y: 16.0 / 255.0,
                        Cb: 128.0 / 255.0,
                        Cr: 128.0 / 255.0,
                        A: 1.0,
                    },
                },
            };
            self.video_context
                .VideoProcessorSetOutputBackgroundColor(&processor, true, &bg);
            self.input_views.clear();
            self.enumerator = Some(enumerator);
            self.processor = Some(processor);
            self.src_size = src_size;
            self.dst_size = dst_size;
            self.generation = self.generation.wrapping_add(1);
        }
        Ok(())
    }

    unsafe fn convert(
        &mut self,
        src_tex: &ID3D11Texture2D,
        src_size: (u32, u32),
        crop: Crop,
        dst_size: (u32, u32),
        lb: (u32, u32, u32, u32),
        slot: &mut Nv12Slot,
    ) -> windows::core::Result<()> {
        self.ensure_processor(src_size, dst_size)?;
        let (Some(enumerator), Some(processor)) = (&self.enumerator, &self.processor) else {
            return Err(e_fail());
        };
        // SAFETY: `slot` is exclusively owned (`Arc::strong_count == 1`, `com_refcount <= idle_refcount`); transient
        // input view is unwrapped out of `ManuallyDrop` immediately after `VideoProcessorBlt`.
        unsafe {
            if slot
                .vpov
                .as_ref()
                .is_none_or(|(gen_id, _)| *gen_id != self.generation)
            {
                slot.vpov = None;
                let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                    },
                };
                let mut vpov = None;
                self.video_device.CreateVideoProcessorOutputView(
                    &slot.texture,
                    enumerator,
                    &out_desc,
                    Some(&mut vpov),
                )?;
                slot.vpov = Some((self.generation, vpov.ok_or_else(e_fail)?));
                slot.idle_refcount = com_refcount(&slot.texture);
            }
            let Some((_, vpov)) = slot.vpov.as_ref() else {
                return Err(e_fail());
            };
            let src_raw = src_tex.as_raw() as usize;
            let vpiv = if let Some((_, cached)) =
                self.input_views.iter().find(|(raw, _)| *raw == src_raw)
            {
                cached.clone()
            } else {
                let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut created = None;
                self.video_device.CreateVideoProcessorInputView(
                    src_tex,
                    enumerator,
                    &in_desc,
                    Some(&mut created),
                )?;
                let created = created.ok_or_else(e_fail)?;
                if self.input_views.len() >= MAX_VPIV_CACHE {
                    self.input_views.remove(0);
                }
                // Holding the view keeps the underlying D3D11 texture allocation alive while cached,
                // so `src_raw` cannot be reused by a different texture before eviction/clear.
                self.input_views.push((src_raw, created.clone()));
                created
            };
            let src_rect = RECT {
                left: crop.x as i32,
                top: crop.y as i32,
                right: (crop.x + crop.width) as i32,
                bottom: (crop.y + crop.height) as i32,
            };
            let dst_rect = RECT {
                left: lb.0 as i32,
                top: lb.1 as i32,
                right: (lb.0 + lb.2) as i32,
                bottom: (lb.1 + lb.3) as i32,
            };
            let target_rect = RECT {
                left: 0,
                top: 0,
                right: dst_size.0 as i32,
                bottom: dst_size.1 as i32,
            };
            self.video_context.VideoProcessorSetStreamSourceRect(
                processor,
                0,
                true,
                Some(&raw const src_rect),
            );
            self.video_context.VideoProcessorSetStreamDestRect(
                processor,
                0,
                true,
                Some(&raw const dst_rect),
            );
            self.video_context.VideoProcessorSetOutputTargetRect(
                processor,
                true,
                Some(&raw const target_rect),
            );
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(vpiv)),
                ..Default::default()
            };
            let res = self.video_context.VideoProcessorBlt(
                processor,
                vpov,
                0,
                std::slice::from_ref(&stream),
            );
            drop(ManuallyDrop::into_inner(stream.pInputSurface));
            res
        }
    }
}

/// Two-pass HLSL fallback converting BGRA -> letterboxed BT.601 limited-range NV12 (`R8_UNORM` Y + `R8G8_UNORM` UV).
struct HlslNv12Converter {
    vs: ID3D11VertexShader,
    ps_y: ID3D11PixelShader,
    ps_uv: ID3D11PixelShader,
    rs: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    cb: ID3D11Buffer,
}

impl HlslNv12Converter {
    fn new(device: &ID3D11Device) -> windows::core::Result<Self> {
        let vs_blob = compile_hlsl_source(NV12_HLSL, b"VSMain\0", b"vs_5_0\0", 0)?;
        let ps_y_blob = compile_hlsl_source(NV12_HLSL, b"PSY\0", b"ps_5_0\0", 0)?;
        let ps_uv_blob = compile_hlsl_source(NV12_HLSL, b"PSUV\0", b"ps_5_0\0", 0)?;
        // SAFETY: shader blobs come directly from `D3DCompile` above and outlive creation.
        unsafe {
            let mut vs = None;
            device.CreateVertexShader(
                std::slice::from_raw_parts(
                    vs_blob.GetBufferPointer().cast::<u8>(),
                    vs_blob.GetBufferSize(),
                ),
                None,
                Some(&mut vs),
            )?;
            let mut ps_y = None;
            device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_y_blob.GetBufferPointer().cast::<u8>(),
                    ps_y_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps_y),
            )?;
            let mut ps_uv = None;
            device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_uv_blob.GetBufferPointer().cast::<u8>(),
                    ps_uv_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps_uv),
            )?;
            let rs_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: false.into(),
                ..Default::default()
            };
            let mut rs = None;
            device.CreateRasterizerState(&rs_desc, Some(&mut rs))?;
            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut sampler = None;
            device.CreateSamplerState(&samp_desc, Some(&mut sampler))?;
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Nv12Params>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let mut cb = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;
            Ok(Self {
                vs: vs.ok_or_else(e_fail)?,
                ps_y: ps_y.ok_or_else(e_fail)?,
                ps_uv: ps_uv.ok_or_else(e_fail)?,
                rs: rs.ok_or_else(e_fail)?,
                sampler: sampler.ok_or_else(e_fail)?,
                cb: cb.ok_or_else(e_fail)?,
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn convert(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        src_size: (u32, u32),
        crop: Crop,
        dst_size: (u32, u32),
        lb: (u32, u32, u32, u32),
        slot: &mut Nv12Slot,
    ) -> windows::core::Result<()> {
        // SAFETY: `slot` is exclusively owned; `R8_UNORM` and `R8G8_UNORM` RTVs bind luma/chroma planes of NV12.
        unsafe {
            if slot.y_rtv.is_none() || slot.uv_rtv.is_none() {
                let y_desc = D3D11_RENDER_TARGET_VIEW_DESC {
                    Format: DXGI_FORMAT_R8_UNORM,
                    ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                    },
                };
                let uv_desc = D3D11_RENDER_TARGET_VIEW_DESC {
                    Format: DXGI_FORMAT_R8G8_UNORM,
                    ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                    },
                };
                let mut y_rtv = None;
                let mut uv_rtv = None;
                device.CreateRenderTargetView(&slot.texture, Some(&y_desc), Some(&mut y_rtv))?;
                device.CreateRenderTargetView(&slot.texture, Some(&uv_desc), Some(&mut uv_rtv))?;
                slot.y_rtv = Some(y_rtv.ok_or_else(e_fail)?);
                slot.uv_rtv = Some(uv_rtv.ok_or_else(e_fail)?);
                slot.idle_refcount = com_refcount(&slot.texture);
            }
            let (Some(y_rtv), Some(uv_rtv)) = (&slot.y_rtv, &slot.uv_rtv) else {
                return Err(e_fail());
            };
            let srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV {
                        MostDetailedMip: 0,
                        MipLevels: 1,
                    },
                },
            };
            let mut srv = None;
            device.CreateShaderResourceView(src_tex, Some(&srv_desc), Some(&mut srv))?;
            let (sw, sh) = (src_size.0.max(1) as f32, src_size.1.max(1) as f32);
            let params = Nv12Params {
                uv_origin: [crop.x as f32 / sw, crop.y as f32 / sh],
                uv_size: [crop.width as f32 / sw, crop.height as f32 / sh],
                lb_origin: [lb.0 as f32, lb.1 as f32],
                lb_size: [lb.2.max(1) as f32, lb.3.max(1) as f32],
            };
            let vp_y = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: dst_size.0 as f32,
                Height: dst_size.1 as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let vp_uv = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: (dst_size.0 / 2) as f32,
                Height: (dst_size.1 / 2) as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            context.UpdateSubresource(&self.cb, 0, None, (&raw const params).cast(), 0, 0);
            context.RSSetState(&self.rs);
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.cb.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetShaderResources(0, Some(&[srv]));
            // Pass 1: full-resolution luma (R8_UNORM).
            context.OMSetRenderTargets(Some(&[Some(y_rtv.clone())]), None);
            context.RSSetViewports(Some(&[vp_y]));
            context.PSSetShader(&self.ps_y, None);
            context.Draw(3, 0);
            // Pass 2: half-resolution interleaved chroma (R8G8_UNORM).
            context.OMSetRenderTargets(Some(&[Some(uv_rtv.clone())]), None);
            context.RSSetViewports(Some(&[vp_uv]));
            context.PSSetShader(&self.ps_uv, None);
            context.Draw(3, 0);
            // Unbind SRV and RTV immediately so WGC surfaces and pooled NV12 slots have zero lingering bindings.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(Some(&[None]), None);
        }
        Ok(())
    }
}

enum Nv12Backend {
    VideoProc(VideoProcConverter),
    Hlsl(HlslNv12Converter),
}

/// GPU BGRA -> letterboxed `DXGI_FORMAT_NV12` converter and lazily allocated texture pool.
pub(crate) struct GpuNv12Pipeline {
    out_width: u32,
    out_height: u32,
    backend: Nv12Backend,
    slots: Vec<Arc<Nv12Slot>>,
}

impl GpuNv12Pipeline {
    pub(crate) fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        out_width: u32,
        out_height: u32,
    ) -> windows::core::Result<Self> {
        if out_width < 2
            || out_height < 2
            || !out_width.is_multiple_of(2)
            || !out_height.is_multiple_of(2)
        {
            return Err(e_fail());
        }
        let backend = match VideoProcConverter::new(device, context) {
            Ok(vpe) => Nv12Backend::VideoProc(vpe),
            Err(_) => Nv12Backend::Hlsl(HlslNv12Converter::new(device)?),
        };
        Ok(Self {
            out_width,
            out_height,
            backend,
            slots: Vec::with_capacity(MAX_NV12_SLOTS),
        })
    }

    fn create_slot(&self, device: &ID3D11Device) -> windows::core::Result<Arc<Nv12Slot>> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.out_width,
            Height: self.out_height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        // SAFETY: creates a default-pool NV12 texture on `device` suitable for VPE/RTV writes and MF encoder reads.
        unsafe {
            let mut tex = None;
            device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let texture = tex.ok_or_else(e_fail)?;
            let idle_refcount = com_refcount(&texture);
            Ok(Arc::new(Nv12Slot {
                vpov: None,
                y_rtv: None,
                uv_rtv: None,
                texture,
                idle_refcount,
            }))
        }
    }

    fn clear_input_views(&mut self) {
        if let Nv12Backend::VideoProc(vpe) = &mut self.backend {
            vpe.clear_input_views();
        }
    }

    fn has_idle_slot(&self) -> bool {
        self.slots.len() < MAX_NV12_SLOTS
            || self.slots.iter().any(|slot| {
                Arc::strong_count(slot) == 1
                    // SAFETY: queries public COM refcount to confirm the async MF encoder has released this texture.
                    && unsafe { com_refcount(&slot.texture) } <= slot.idle_refcount
            })
    }

    fn acquire_idle_index(&mut self, device: &ID3D11Device) -> windows::core::Result<Option<usize>> {
        for (idx, slot) in self.slots.iter().enumerate() {
            if Arc::strong_count(slot) != 1 {
                continue;
            }
            // SAFETY: queries public COM refcount to confirm the async MF encoder has released this texture.
            if unsafe { com_refcount(&slot.texture) } <= slot.idle_refcount {
                return Ok(Some(idx));
            }
        }
        if self.slots.len() < MAX_NV12_SLOTS {
            self.slots.push(self.create_slot(device)?);
            return Ok(Some(self.slots.len() - 1));
        }
        Ok(None)
    }

    /// Converts `crop` of `src_tex` (`DXGI_FORMAT_B8G8R8A8_UNORM`) into an idle pooled `DXGI_FORMAT_NV12` slot.
    /// Returns `Ok(None)` when all pooled slots are still held by the worker or hardware encoder.
    pub(crate) unsafe fn convert(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        src_size: (u32, u32),
        crop: Crop,
    ) -> windows::core::Result<Option<GpuFrame>> {
        let Some(index) = self.acquire_idle_index(device)? else {
            return Ok(None);
        };
        let dst_size = (self.out_width, self.out_height);
        let lb = letterbox_rect(crop.width, crop.height, self.out_width, self.out_height);
        let Some(slot_mut) = Arc::get_mut(&mut self.slots[index]) else {
            return Ok(None);
        };
        // SAFETY: `slot_mut` is exclusively owned; `src_tex` belongs to `device` and stays alive during this call.
        let res = unsafe {
            match &mut self.backend {
                Nv12Backend::VideoProc(vpe) => {
                    match vpe.convert(src_tex, src_size, crop, dst_size, lb, slot_mut) {
                        Ok(()) => Ok(()),
                        Err(vpe_err) => {
                            tracing::debug!(
                                "D3D11 video processor NV12 conversion unavailable ({vpe_err}); switching to HLSL"
                            );
                            let hlsl = HlslNv12Converter::new(device)?;
                            slot_mut.vpov = None;
                            slot_mut.idle_refcount = com_refcount(&slot_mut.texture);
                            hlsl.convert(
                                device, context, src_tex, src_size, crop, dst_size, lb, slot_mut,
                            )?;
                            self.backend = Nv12Backend::Hlsl(hlsl);
                            Ok(())
                        }
                    }
                }
                Nv12Backend::Hlsl(hlsl) => hlsl.convert(
                    device, context, src_tex, src_size, crop, dst_size, lb, slot_mut,
                ),
            }
        };
        res?;
        Ok(Some(GpuFrame {
            slot: Arc::clone(&self.slots[index]),
            out_width: self.out_width,
            out_height: self.out_height,
            content_rect: lb,
        }))
    }
}

/// Reads a GPU `DXGI_FORMAT_NV12` texture back into tightly packed `out` using a transient staging texture.
unsafe fn read_nv12_texture(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) -> Result<()> {
    let packed_len = Layout::Nv12
        .len(width, height)
        .ok_or_else(|| Error::invalid("invalid NV12 dimensions"))?;
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    // SAFETY: `texture` belongs to `device`; transient staging texture frees immediately after Unmap.
    unsafe {
        let mut staging = None;
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .map_err(|e| Error::failed(format!("NV12 staging texture: {e}")))?;
        let staging = staging.ok_or_else(|| Error::failed("NV12 staging texture was null"))?;
        context.CopyResource(&staging, texture);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(|e| Error::failed(format!("NV12 staging map: {e}")))?;
        let packed = (|| {
            if mapped.pData.is_null() {
                return false;
            }
            let stride = mapped.RowPitch as usize;
            let (w, h) = (width as usize, height as usize);
            let Some(luma_len) = stride.checked_mul(h) else {
                return false;
            };
            let chroma_rows = h / 2;
            let Some(total) = h.checked_add(chroma_rows).and_then(|r| stride.checked_mul(r)) else {
                return false;
            };
            let bytes = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), total);
            let (luma, chroma) = bytes.split_at(luma_len);
            out.clear();
            if out.capacity() < packed_len {
                out.reserve(packed_len - out.len());
            }
            pack_plane(out, luma, stride, w, h).is_some()
                && pack_plane(out, chroma, stride, w, chroma_rows).is_some()
                && out.len() == packed_len
        })();
        context.Unmap(&staging, 0);
        if !packed {
            return Err(Error::failed("NV12 staging readback layout mismatch"));
        }
        Ok(())
    }
}

/// Downscales `content_rect` of a GPU NV12 texture into a small RGBA preview using a transient VPE target + staging
/// texture so zero full-resolution host buffers are allocated or retained.
unsafe fn read_nv12_preview_vpe(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    gpu: &GpuFrame,
    pw: u32,
    ph: u32,
) -> Option<Picture> {
    let video_device: ID3D11VideoDevice = device.cast().ok()?;
    let video_context: ID3D11VideoContext = context.cast().ok()?;
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        },
        InputWidth: gpu.out_width,
        InputHeight: gpu.out_height,
        OutputFrameRate: DXGI_RATIONAL {
            Numerator: 30,
            Denominator: 1,
        },
        OutputWidth: pw,
        OutputHeight: ph,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
    };
    // SAFETY: transient small (<= 640x360) BGRA preview target and staging texture created and released in one call.
    unsafe {
        let enumerator = video_device.CreateVideoProcessorEnumerator(&desc).ok()?;
        let processor = video_device.CreateVideoProcessor(&enumerator, 0).ok()?;
        video_context.VideoProcessorSetStreamFrameFormat(
            &processor,
            0,
            D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        );
        video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        if let Ok(ctx1) = context.cast::<ID3D11VideoContext1>() {
            ctx1.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
            );
            ctx1.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
        } else {
            let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 1 << 4 };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 };
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
            video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
        }
        let rt_desc = D3D11_TEXTURE2D_DESC {
            Width: pw,
            Height: ph,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut rt = None;
        device
            .CreateTexture2D(&rt_desc, None, Some(&mut rt))
            .ok()?;
        let rt = rt?;
        let in_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let out_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut vpiv = None;
        let mut vpov = None;
        video_device
            .CreateVideoProcessorInputView(gpu.texture(), &enumerator, &in_desc, Some(&mut vpiv))
            .ok()?;
        video_device
            .CreateVideoProcessorOutputView(&rt, &enumerator, &out_desc, Some(&mut vpov))
            .ok()?;
        let vpov = vpov?;
        let (lx, ly, lw, lh) = gpu.content_rect;
        let src_rect = RECT {
            left: lx as i32,
            top: ly as i32,
            right: (lx + lw.max(1)) as i32,
            bottom: (ly + lh.max(1)) as i32,
        };
        let dst_rect = RECT {
            left: 0,
            top: 0,
            right: pw as i32,
            bottom: ph as i32,
        };
        video_context.VideoProcessorSetStreamSourceRect(
            &processor,
            0,
            true,
            Some(&raw const src_rect),
        );
        video_context.VideoProcessorSetStreamDestRect(
            &processor,
            0,
            true,
            Some(&raw const dst_rect),
        );
        video_context.VideoProcessorSetOutputTargetRect(
            &processor,
            true,
            Some(&raw const dst_rect),
        );
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: ManuallyDrop::new(vpiv),
            ..Default::default()
        };
        let blit = video_context.VideoProcessorBlt(
            &processor,
            &vpov,
            0,
            std::slice::from_ref(&stream),
        );
        drop(ManuallyDrop::into_inner(stream.pInputSurface));
        blit.ok()?;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..rt_desc
        };
        let mut staging = None;
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .ok()?;
        let staging = staging?;
        context.CopyResource(&staging, &rt);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .ok()?;
        let row_bytes = pw as usize * 4;
        let pitch = mapped.RowPitch as usize;
        let rgba = if !mapped.pData.is_null() && pitch >= row_bytes {
            let mut out = vec![0u8; row_bytes * ph as usize];
            let src = mapped.pData.cast::<u8>();
            for y in 0..ph as usize {
                let srow = std::slice::from_raw_parts(src.add(y * pitch), row_bytes);
                let drow = &mut out[y * row_bytes..(y + 1) * row_bytes];
                for (spx, dpx) in srow.chunks_exact(4).zip(drow.chunks_exact_mut(4)) {
                    dpx[0] = spx[2];
                    dpx[1] = spx[1];
                    dpx[2] = spx[0];
                    dpx[3] = 255;
                }
            }
            Some(out)
        } else {
            None
        };
        context.Unmap(&staging, 0);
        rgba.map(|bytes| Picture::from_bytes(pw, ph, Layout::Rgba, bytes))
    }
}

fn nv12_preview_cpu(nv12: &[u8], gpu: &GpuFrame, pw: u32, ph: u32) -> Option<Picture> {
    let (w, h) = (gpu.out_width as usize, gpu.out_height as usize);
    let y_len = w.checked_mul(h)?;
    if nv12.len() < y_len + y_len / 2 {
        return None;
    }
    let (y_plane, uv_plane) = nv12.split_at(y_len);
    let (lx, ly, lw, lh) = (
        gpu.content_rect.0 as usize,
        gpu.content_rect.1 as usize,
        gpu.content_rect.2.max(1) as usize,
        gpu.content_rect.3.max(1) as usize,
    );
    let mut out = vec![0u8; pw as usize * ph as usize * 4];
    for dy in 0..ph as usize {
        let sy = (ly + dy * lh / ph as usize).min(h - 1);
        let uv_row = (sy / 2) * w;
        let y_row = sy * w;
        for dx in 0..pw as usize {
            let sx = (lx + dx * lw / pw as usize).min(w - 1);
            let c = i32::from(y_plane[y_row + sx]) - 16;
            let uv_off = uv_row + (sx & !1);
            let d = i32::from(uv_plane[uv_off]) - 128;
            let e = i32::from(uv_plane[uv_off + 1]) - 128;
            let off = (dy * pw as usize + dx) * 4;
            out[off] = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
            out[off + 1] = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
            out[off + 2] = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
            out[off + 3] = 255;
        }
    }
    Some(Picture::from_bytes(pw, ph, Layout::Rgba, out))
}

fn linear_to_srgb_cpu(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// CPU reference matching [`TONEMAP_HLSL`] for testing highlight roll-off and SDR white normalization.
#[allow(dead_code)]
pub(crate) fn tonemap_scrgb_pixel(r: f32, g: f32, b: f32, sdr_white_scrgb: f32) -> [u8; 3] {
    let inv = 1.0
        / if sdr_white_scrgb.is_finite() {
            sdr_white_scrgb.max(0.5)
        } else {
            1.0
        };
    let clean = |x: f32| {
        if x.is_nan() {
            0.0
        } else if x.is_infinite() {
            if x.is_sign_positive() {
                125.0 * inv
            } else {
                0.0
            }
        } else {
            x.clamp(0.0, 125.0) * inv
        }
    };
    let mut c = [clean(r), clean(g), clean(b)];
    let peak = c[0].max(c[1]).max(c[2]);
    const KNEE: f32 = 0.85;
    if peak > KNEE {
        let excess = peak - KNEE;
        let head = 1.0 - KNEE;
        let new_peak = KNEE + head * (excess / (head + excess));
        let scale = new_peak / peak;
        c[0] *= scale;
        c[1] *= scale;
        c[2] *= scale;
    }
    [
        (linear_to_srgb_cpu(c[0]) * 255.0).round() as u8,
        (linear_to_srgb_cpu(c[1]) * 255.0).round() as u8,
        (linear_to_srgb_cpu(c[2]) * 255.0).round() as u8,
    ]
}

/// Returns `Some(sdr_white_scrgb)` when Windows HDR (Advanced Color) is enabled for `source`'s monitor.
fn detect_hdr_for_source(source: SourceId) -> Option<f32> {
    let monitor = match source {
        SourceId::Display(handle) => HMONITOR(handle as usize as _),
        SourceId::Window(handle) => unsafe {
            MonitorFromWindow(HWND(handle as usize as _), MONITOR_DEFAULTTONEAREST)
        },
    };
    if monitor.0.is_null() {
        return None;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut mi).cast()) }.as_bool() {
        return None;
    }
    let monitor_len = mi
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(mi.szDevice.len());
    let monitor_name = &mi.szDevice[..monitor_len];

    let mut paths = Vec::new();
    for _ in 0..2 {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if unsafe {
            GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                &mut mode_count,
            )
        } != ERROR_SUCCESS
        {
            return None;
        }
        paths.resize(path_count as usize, DISPLAYCONFIG_PATH_INFO::default());
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let err = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if err == ERROR_SUCCESS {
            paths.truncate(path_count as usize);
            break;
        }
        if err != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }

    for path in &paths {
        let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut src_name.header) } != 0 {
            continue;
        }
        let name_len = src_name
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(src_name.viewGdiDeviceName.len());
        if &src_name.viewGdiDeviceName[..name_len] != monitor_name {
            continue;
        }
        let mut color_info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                size: size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        if unsafe { DisplayConfigGetDeviceInfo(&raw mut color_info.header) } != 0 {
            return None;
        }
        // Bit 1 (0x2) in `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO` is `advancedColorEnabled`.
        let hdr_enabled = unsafe { (color_info.Anonymous.value & 0x2) != 0 };
        if !hdr_enabled {
            return None;
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            ..Default::default()
        };
        let sdr_white = if unsafe { DisplayConfigGetDeviceInfo(&raw mut white.header) } == 0
            && white.SDRWhiteLevel > 0
        {
            (white.SDRWhiteLevel as f32 / 1000.0).clamp(1.0, 6.0)
        } else {
            2.5
        };
        return Some(sdr_white);
    }
    None
}

/// The official `graphicsCaptureStaleFrameTimeoutMs` (`eJ` = 5 s in module 754712, passed to `setGoLiveSource`): how
/// long a Windows Graphics Capture source may deliver nothing before the capturer acts on it.
pub(crate) const GRAPHICS_CAPTURE_STALE: Duration = Duration::from_secs(5);

/// What a share does about a source that stopped delivering frames. The native capturer logs both, in this order of
/// words: "stale frame, asking for repaint" and "stale frame, resetting".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stale {
    /// Ask the shared window to paint again, so the compositor hands over a new frame.
    Repaint,
    /// Recreate the frame pool, as after a resize.
    Reset,
}

/// The step due after `since_fresh` without a new frame when `taken` steps have already been taken since the last
/// fresh one: a repaint after one timeout, then a reset after each further one.
pub(crate) fn stale_step(since_fresh: Duration, taken: u32) -> Option<Stale> {
    if since_fresh < GRAPHICS_CAPTURE_STALE.saturating_mul(taken.saturating_add(1)) {
        return None;
    }
    Some(if taken == 0 {
        Stale::Repaint
    } else {
        Stale::Reset
    })
}

type SharedReader = Arc<Mutex<Locked<(Reader, Box<dyn FnMut(Frame) + Send>)>>>;

pub(crate) struct Capture {
    pool: Direct3D11CaptureFramePool,
    reader: SharedReader,
    adapter_luid: Option<u64>,
    adapter_vendor: Option<u32>,
    /// Owned on the worker thread and dropped before `_mf_runtime` (`MFShutdown`).
    dxgi_manager: Option<IMFDXGIDeviceManager>,
    _mf_runtime: Option<crate::mfrt::Runtime>,
    window: Option<u64>,
    hdr_capable: bool,
    closed_flag: Arc<AtomicBool>,
    dispatcher_queue: Option<DispatcherQueueController>,
    session: GraphicsCaptureSession,
    item: GraphicsCaptureItem,
    arrived: i64,
    closed: i64,
    /// Keeps the capture thread out of Windows EcoQoS throttling for the lifetime of the share.
    _unthrottled: crate::throttle::Guard,
}

impl Capture {
    /// Starts capturing `source`. `want` is asked before each frame is read back, so a frame the consumer would drop
    /// costs no copy. `deliver` runs on a system thread-pool thread for each frame that was wanted. `cancel` abandons
    /// a pending consent prompt.
    pub(crate) fn start(
        source: SourceId,
        cursor: bool,
        fps: u32,
        cancel: &AtomicBool,
        want: impl Fn() -> bool + Send + Sync + 'static,
        deliver: impl FnMut(Frame) + Send + 'static,
        on_closed: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        // SAFETY: WinRT activation needs an initialized apartment on this thread; an already-initialized mode is
        // harmless because only the calls below decide the outcome. The process-wide MTA usage keeps the
        // multithreaded apartment (and the activation factories cached in it) alive when the last thread that
        // initialized it exits, which otherwise leaves later captures calling a freed factory.
        unsafe {
            static MTA: std::sync::OnceLock<()> = std::sync::OnceLock::new();
            MTA.get_or_init(|| {
                let _ = CoIncrementMTAUsage();
            });
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        // `GraphicsCaptureItem::Closed` is delivered via a DispatcherQueue bound to the creating thread. Creating one
        // here lets WinRT post closure notifications into this thread's message queue (pumped in `pump_events`).
        // SAFETY: plain stack options struct; a thread that already owns a DispatcherQueue returns an error ignored here.
        let dispatcher_queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })
        }
        .ok();
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(Error::unavailable(
                "Windows Graphics Capture is unavailable on this Windows build",
            ));
        }
        // Windows 11 keeps a per-application consent; an application that never asks is denied and the Settings page
        // lists no request. Asking here shows the system prompt once.
        request_access(cancel)?;
        let item = create_item(source)?;
        let size = item.Size().map_err(|e| refusal(&e))?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(Error::unavailable("the selected source has no size"));
        }
        let (device, context) = create_device()?;
        let dxgi: IDXGIDevice = device.cast().map_err(|e| failed("dxgi device", &e))?;
        let (adapter_luid, adapter_vendor) = adapter_identity(&dxgi);
        // SAFETY: `dxgi` is a live DXGI device on the D3D11 device above.
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|inspectable| inspectable.cast())
            .map_err(|e| failed("WinRT device", &e))?;
        let mut pool_format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let mut sdr_white_scrgb = 1.0_f32;
        let mut tonemapper = None;
        let mut hdr_capable = false;
        let mut pool = None;
        if let Some(sdr_white) = detect_hdr_for_source(source) {
            match (
                HdrTonemapper::new(&device),
                Direct3D11CaptureFramePool::CreateFreeThreaded(
                    &d3d,
                    DirectXPixelFormat::R16G16B16A16Float,
                    POOL_BUFFERS,
                    size,
                ),
            ) {
                (Ok(tm), Ok(hdr_pool)) => {
                    tracing::info!(
                        sdr_white,
                        "enabled HDR scRGB capture with GPU tonemapping"
                    );
                    pool_format = DirectXPixelFormat::R16G16B16A16Float;
                    sdr_white_scrgb = sdr_white;
                    tonemapper = Some(tm);
                    hdr_capable = true;
                    pool = Some(hdr_pool);
                }
                (Err(err), _) | (_, Err(err)) => {
                    tracing::warn!("HDR capture init failed, falling back to SDR BGRA: {err}");
                }
            }
        }
        let pool = match pool {
            Some(pool) => pool,
            None => Direct3D11CaptureFramePool::CreateFreeThreaded(
                &d3d,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                POOL_BUFFERS,
                size,
            )
            .map_err(|e| failed("frame pool", &e))?,
        };
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|e| failed("capture session", &e))?;
        if let Some(cursor) = cursor_capture(source, cursor) {
            let _ = session.SetIsCursorCaptureEnabled(cursor);
        }
        // Pace WGC callbacks proportionally to the requested stream rate (with a 10% phase margin) instead of waking
        // every 1 ms regardless of stream FPS. Builds without the property keep the default.
        let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
            Duration: min_update_interval_100ns(fps),
        });
        // Hide the yellow border where the system allows it; older builds keep the default.
        let _ = session.SetIsBorderRequired(false);
        let reader: SharedReader = Arc::new(Mutex::new(Locked((
            Reader {
                device,
                context,
                d3d,
                staging: None,
                window: match source {
                    SourceId::Window(handle) => Some(HWND(handle as usize as _)),
                    SourceId::Display(_) => None,
                },
                last_size: size,
                pool_format,
                sdr_white_scrgb,
                tonemapper,
                gpu_pipeline: None,
                buffers: BufferPool::new(),
                stopped: false,
            },
            Box::new(deliver) as Box<dyn FnMut(Frame) + Send>,
        ))));
        let handler = {
            let reader = reader.clone();
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
                // Keep WinRT's free-threaded frame-arrival thread-pool thread out of Windows EcoQoS throttling
                // while the app is unfocused (e.g. Alt-Tabbed to a game/fullscreen window during screen share).
                thread_local! {
                    static CALLBACK_UNTHROTTLED: crate::throttle::Guard = crate::throttle::Guard::acquire();
                }
                CALLBACK_UNTHROTTLED.with(|_| {});
                let Some(pool) = pool.as_ref() else {
                    return Ok(());
                };
                let Some(frame) =
                    drain_latest(|| pool.TryGetNextFrame().ok().map(|f| ClosingFrame(Some(f))))
                else {
                    return Ok(());
                };
                if !want() {
                    return Ok(());
                }
                let at = Instant::now();
                let Ok(mut guard) = reader.try_lock() else {
                    return Ok(());
                };
                let Locked((reader, deliver)) = &mut *guard;
                if reader.stopped {
                    return Ok(());
                }
                if let Ok(Some(captured)) = read_frame(reader, pool, frame, at) {
                    deliver(captured);
                }
                Ok(())
            })
        };
        let arrived = pool
            .FrameArrived(&handler)
            .map_err(|e| failed("frame events", &e))?;
        let closed_flag = Arc::new(AtomicBool::new(false));
        let closed_signal = closed_flag.clone();
        let closed_handler =
            TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                closed_signal.store(true, Ordering::Release);
                on_closed();
                Ok(())
            });
        let closed = item
            .Closed(&closed_handler)
            .map_err(|e| failed("close events", &e))?;
        session.StartCapture().map_err(|e| refusal(&e))?;
        Ok(Self {
            pool,
            reader,
            adapter_luid,
            adapter_vendor,
            dxgi_manager: None,
            _mf_runtime: None,
            window: match source {
                SourceId::Window(handle) => Some(handle),
                SourceId::Display(_) => None,
            },
            hdr_capable,
            closed_flag,
            dispatcher_queue,
            session,
            item,
            arrived,
            closed,
            _unthrottled: crate::throttle::Guard::acquire(),
        })
    }
}

impl Capture {
    /// Whether this capture session initialized an HDR `R16G16B16A16Float` pool with GPU tonemapping.
    pub(crate) fn hdr_capable(&self) -> bool {
        self.hdr_capable
    }

    /// Packed DXGI `LUID` of the capture `ID3D11Device`'s adapter.
    pub(crate) fn adapter_luid(&self) -> Option<u64> {
        self.adapter_luid
    }

    /// PCI vendor ID (`0x10DE` NVIDIA, `0x1002` AMD, `0x8086` Intel) of the capture adapter.
    pub(crate) fn adapter_vendor(&self) -> Option<u32> {
        self.adapter_vendor
    }

    /// Lazily initializes an `IMFDXGIDeviceManager` bound to the capture `ID3D11Device` and returns its raw pointer
    /// for `MFT_MESSAGE_SET_D3D_MANAGER`. Any encoder using it MUST drop before this `Capture`.
    pub(crate) fn d3d11_manager_raw(&mut self) -> Option<usize> {
        if let Some(manager) = self.dxgi_manager.as_ref() {
            return Some(manager.as_raw() as usize);
        }
        let runtime = crate::mfrt::Runtime::open().ok()?;
        let device = {
            let guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
            guard.0.0.device.clone()
        };
        // SAFETY: `runtime` initialized Media Foundation on this thread; `device` has multithread protection enabled.
        let manager = unsafe {
            let mut reset_token = 0u32;
            let mut manager: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut manager).ok()?;
            let manager = manager?;
            manager.ResetDevice(&device, reset_token).ok()?;
            manager
        };
        let raw = manager.as_raw() as usize;
        self._mf_runtime = Some(runtime);
        self.dxgi_manager = Some(manager);
        Some(raw)
    }

    /// Switches capture delivery between zero-copy GPU `DXGI_FORMAT_NV12` (`Some((w, h))`) and CPU BGRA staging
    /// (`None`). Returns `true` when the requested mode is active.
    pub(crate) fn set_gpu_output(&self, size: Option<(u32, u32)>) -> bool {
        let mut guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        let Locked((reader, _)) = &mut *guard;
        if reader.stopped {
            return false;
        }
        match size {
            Some((width, height)) => {
                match GpuNv12Pipeline::new(&reader.device, &reader.context, width, height) {
                    Ok(pipeline) => {
                        reader.gpu_pipeline = Some(pipeline);
                        reader.staging = None;
                        reader.buffers.drain();
                        true
                    }
                    Err(err) => {
                        tracing::debug!("GPU NV12 capture pipeline unavailable: {err}");
                        reader.gpu_pipeline = None;
                        false
                    }
                }
            }
            None => {
                reader.gpu_pipeline = None;
                true
            }
        }
    }

    /// Copies a GPU-resident NV12 frame into tightly packed CPU bytes (`local_sink` or mid-stream CPU fallback).
    pub(crate) fn read_nv12_frame(&self, gpu: &GpuFrame, out: &mut Vec<u8>) -> Result<()> {
        let guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        let Locked((reader, _)) = &*guard;
        if reader.stopped {
            return Err(Error::unavailable("screen capture has stopped"));
        }
        // SAFETY: serialized under `reader` lock; `gpu` texture belongs to `reader.device`.
        unsafe {
            read_nv12_texture(
                &reader.device,
                &reader.context,
                gpu.texture(),
                gpu.out_width,
                gpu.out_height,
                out,
            )
        }
    }

    /// Produces a small (`<= max_w x max_h`) RGBA preview thumbnail from a GPU NV12 frame using a tiny GPU-downscaled
    /// readback (`<= 640x360`) instead of mapping a full-resolution frame.
    pub(crate) fn read_gpu_preview(
        &self,
        gpu: &GpuFrame,
        src_w: u32,
        src_h: u32,
        max_w: u32,
        max_h: u32,
    ) -> Option<Picture> {
        let (pw, ph) = crate::convert::fit_size(src_w, src_h, max_w, max_h);
        let guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
        let Locked((reader, _)) = &*guard;
        if reader.stopped {
            return None;
        }
        // SAFETY: serialized under `reader` lock; `gpu` texture belongs to `reader.device`.
        if let Some(pic) = unsafe { read_nv12_preview_vpe(&reader.device, &reader.context, gpu, pw, ph) } {
            return Some(pic);
        }
        let mut scratch = Vec::new();
        // SAFETY: fallback when fixed-function VPE preview is unavailable.
        unsafe {
            read_nv12_texture(
                &reader.device,
                &reader.context,
                gpu.texture(),
                gpu.out_width,
                gpu.out_height,
                &mut scratch,
            )
            .ok()?;
        }
        nv12_preview_cpu(&scratch, gpu, pw, ph)
    }

    /// Drains queued WinRT DispatcherQueue messages on this capture thread so `GraphicsCaptureItem::Closed` fires.
    pub(crate) fn pump_events(&self) {
        if self.dispatcher_queue.is_none() {
            return;
        }
        let mut msg = MSG::default();
        for _ in 0..64 {
            // SAFETY: `msg` is stack-allocated and owned by this loop; dispatches only this thread's queued messages.
            let has = unsafe { PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE) }.as_bool();
            if !has {
                break;
            }
            if msg.message == WM_QUIT {
                break;
            }
            // SAFETY: `msg` came from `PeekMessageW` on this thread.
            unsafe {
                let _ = TranslateMessage(&raw const msg);
                let _ = DispatchMessageW(&raw const msg);
            }
        }
    }

    /// Whether the captured window or display is still alive. Minimizing keeps `IsWindow` true, so minimizing does not
    /// trigger closure.
    pub(crate) fn is_source_alive(&self) -> bool {
        if self.closed_flag.load(Ordering::Acquire) {
            return false;
        }
        if let Some(handle) = self.window {
            return window_handle_exists(handle);
        }
        true
    }

    /// Acts on a stale source (see [`stale_step`]). Returns `false` if the captured source is no longer alive.
    pub(crate) fn refresh(&self, step: Stale) -> bool {
        if !self.is_source_alive() {
            return false;
        }
        match step {
            Stale::Repaint => {
                // A display has nothing to repaint: a still desktop is simply still.
                let Some(handle) = self.window else {
                    return true;
                };
                // SAFETY: a stale handle makes the call fail; nothing is read back.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::RedrawWindow(
                        Some(HWND(handle as usize as _)),
                        None,
                        None,
                        windows::Win32::Graphics::Gdi::RDW_INVALIDATE
                            | windows::Win32::Graphics::Gdi::RDW_FRAME
                            | windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN,
                    );
                }
                self.is_source_alive()
            }
            Stale::Reset => {
                let Ok(size) = self.item.Size() else {
                    return self.is_source_alive();
                };
                if size.Width <= 0 || size.Height <= 0 {
                    return self.is_source_alive();
                }
                let mut guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
                let Locked((reader, _)) = &mut *guard;
                if let Some(pipeline) = reader.gpu_pipeline.as_mut() {
                    pipeline.clear_input_views();
                }
                if self
                    .pool
                    .Recreate(&reader.d3d, reader.pool_format, POOL_BUFFERS, size)
                    .is_ok()
                {
                    reader.last_size = size;
                }
                true
            }
        }
    }
}

/// Checks whether a Win32 window handle still exists. Stays `true` while the window is minimized.
pub(crate) fn window_handle_exists(handle: u64) -> bool {
    if handle == 0 {
        return false;
    }
    // SAFETY: `IsWindow` validates the HWND without dereferencing user memory.
    unsafe { IsWindow(Some(HWND(handle as usize as _))).as_bool() }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        let _ = self.item.RemoveClosed(self.closed);
        // Release cached input views on WGC frame-pool textures before closing the session/pool.
        {
            let mut guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
            let Locked((reader, _)) = &mut *guard;
            reader.stopped = true;
            if let Some(pipeline) = reader.gpu_pipeline.as_mut() {
                pipeline.clear_input_views();
            }
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
        {
            let mut guard = self.reader.lock().unwrap_or_else(|e| e.into_inner());
            let Locked((reader, _)) = &mut *guard;
            reader.stopped = true;
            // SAFETY: `self.reader` serializes all immediate-context access and the session/pool are already closed.
            unsafe {
                reader.context.ClearState();
            }
            reader.gpu_pipeline = None;
            reader.staging = None;
            reader.tonemapper = None;
            reader.buffers.clear();
            // Release `IMFDXGIDeviceManager` before flushing/trimming the D3D11 device and before `_mf_runtime` calls
            // `MFShutdown`.
            self.dxgi_manager = None;
            // SAFETY: flushes deferred resource destruction and asks DXGI to release driver staging/command pools.
            unsafe {
                reader.context.Flush();
                if let Ok(dxgi) = reader.device.cast::<IDXGIDevice3>() {
                    dxgi.Trim();
                }
            }
            let _ = reader.d3d.Close();
        }
        self._mf_runtime = None;
        if let Some(queue) = self.dispatcher_queue.take() {
            let _ = queue.ShutdownQueueAsync();
            let mut msg = MSG::default();
            for _ in 0..16 {
                // SAFETY: draining final dispatcher messages on shutdown.
                if !unsafe { PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if msg.message != WM_QUIT {
                    // SAFETY: `msg` came from `PeekMessageW` on this thread.
                    unsafe {
                        let _ = TranslateMessage(&raw const msg);
                        let _ = DispatchMessageW(&raw const msg);
                    }
                }
            }
        }
    }
}

/// What the session is told about the pointer, `None` to leave its default (captured). A window's capture never turns
/// cursor capture off: on some Windows builds and drivers that makes the system pointer vanish over the captured
/// window, a fullscreen game most of all, for as long as the capture runs. Its pictures then show the pointer where
/// the window shows it. A display follows `wanted`.
pub(crate) fn cursor_capture(source: SourceId, wanted: bool) -> Option<bool> {
    match source {
        SourceId::Window(_) => None,
        SourceId::Display(_) => Some(wanted),
    }
}

fn create_item(source: SourceId) -> Result<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| failed("capture interop", &e))?;
    // SAFETY: the handle is only used for this call; a stale one makes it fail.
    unsafe {
        match source {
            SourceId::Display(handle) => interop
                .CreateForMonitor::<GraphicsCaptureItem>(HMONITOR(handle as usize as _))
                .map_err(|e| {
                    if e.code().0 as u32 == ACCESS_DENIED {
                        Error::unavailable(DENIED)
                    } else {
                        Error::unavailable("Selected display is no longer available")
                    }
                }),
            SourceId::Window(handle) => interop
                .CreateForWindow::<GraphicsCaptureItem>(HWND(handle as usize as _))
                .map_err(|e| {
                    if e.code().0 as u32 == ACCESS_DENIED {
                        Error::unavailable(DENIED)
                    } else {
                        Error::unavailable(
                            "Selected window is no longer available or cannot be captured",
                        )
                    }
                }),
        }
    }
}

fn adapter_identity(dxgi: &IDXGIDevice) -> (Option<u64>, Option<u32>) {
    // SAFETY: read-only DXGI adapter descriptor query on a live device.
    unsafe {
        dxgi.GetAdapter()
            .and_then(|adapter| adapter.GetDesc())
            .map(|desc| (Some(pack_luid(desc.AdapterLuid)), Some(desc.VendorId)))
            .unwrap_or((None, None))
    }
}

fn create_device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let try_create = |flags| {
        let mut device = None;
        let mut context = None;
        // SAFETY: the out-pointers refer to initialized locals.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map(|()| (device, context))
    };
    let (device, context) =
        try_create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| try_create(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
            .map_err(|_| Error::unavailable("The graphics driver could not start screen capture"))?;
    match (device, context) {
        (Some(device), Some(context)) => {
            // Enable D3D11 multithread protection so capture and async Media Foundation encoders safely share the
            // same `ID3D11Device` via `IMFDXGIDeviceManager`.
            if let Ok(mt) = context
                .cast::<ID3D11Multithread>()
                .or_else(|_| device.cast::<ID3D11Multithread>())
            {
                // SAFETY: enables the runtime critical section on a live immediate context/device.
                unsafe {
                    let _ = mt.SetMultithreadProtected(true);
                }
            }
            if let Ok(dxgi) = device.cast::<IDXGIDevice>() {
                // Lowest DXGI GPU scheduling priority (`[-7, 7]`) so foreground games and `dwm.exe`
                // cursor composition always win WDDM scheduling ahead of capture work.
                // SAFETY: `dxgi` is a live `IDXGIDevice`; `-7` is the documented minimum priority.
                let res = unsafe { dxgi.SetGPUThreadPriority(-7) };
                tracing::debug!(?res, "set capture DXGI GPU thread priority to -7");
            }
            Ok((device, context))
        }
        _ => Err(Error::unavailable(
            "The graphics driver could not start screen capture",
        )),
    }
}

/// Returns `true` when `bgra` is an all-zero `(B=0, G=0, R=0, A=0)` DWM DirectFlip/transition frame.
///
/// Strictly requires `A == 0` on every pixel so legitimate opaque black frames `(0, 0, 0, 255)` are never dropped.
/// Probes a sparse grid first so normal opaque frames return `false` on the first pixel.
pub(crate) fn is_transparent_black_transition(bgra: &[u8], width: u32, height: u32) -> bool {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return false;
    }
    let Some(expected) = w.checked_mul(h).and_then(|pixels| pixels.checked_mul(4)) else {
        return false;
    };
    if bgra.len() != expected {
        return false;
    }
    const GRID: usize = 16;
    let cols = w.min(GRID);
    let rows = h.min(GRID);
    for gy in 0..rows {
        let y = if rows == 1 {
            0
        } else {
            gy * (h - 1) / (rows - 1)
        };
        let row_off = y * w * 4;
        for gx in 0..cols {
            let x = if cols == 1 {
                0
            } else {
                gx * (w - 1) / (cols - 1)
            };
            let off = row_off + x * 4;
            if (bgra[off] | bgra[off + 1] | bgra[off + 2] | bgra[off + 3]) != 0 {
                return false;
            }
        }
    }
    let chunks = bgra.chunks_exact(8);
    let remainder = chunks.remainder();
    for chunk in chunks {
        let word = u64::from_ne_bytes([
            chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
        ]);
        if word != 0 {
            return false;
        }
    }
    remainder.iter().all(|&b| b == 0)
}

/// Checks whether a captured window is currently minimized or DWM-cloaked (e.g. virtual desktop or Alt-Tab transition).
fn is_window_minimized_or_cloaked(hwnd: HWND) -> bool {
    // SAFETY: read-only queries on a window handle that may have closed; failures return false/0.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return true;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

/// Maps the staging texture and reads its BGRA rows into a pooled host buffer.
/// Returns `Ok(None)` for all-zero transparent transition frames (`B=G=R=A=0`).
///
/// # Safety
/// The caller must guarantee that `CopySubresourceRegion` into `reader.staging` already ran under the reader lock.
unsafe fn map_staging(
    reader: &Reader,
    width: u32,
    height: u32,
    at: Instant,
    hdr: bool,
) -> windows::core::Result<Option<Frame>> {
    let Some((staging, _, _, _)) = reader.staging.as_ref() else {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8000_4005_u32 as i32,
        )));
    };
    unsafe {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        reader
            .context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let row_bytes = width as usize * 4;
        let needed = row_bytes * height as usize;
        let mut data = reader.buffers.take(needed);
        let pitch = mapped.RowPitch as usize;
        let source = mapped.pData.cast::<u8>();
        if !source.is_null() && pitch >= row_bytes {
            if pitch == row_bytes {
                data.extend_from_slice(std::slice::from_raw_parts(source, needed));
            } else {
                for row in 0..height as usize {
                    data.extend_from_slice(std::slice::from_raw_parts(
                        source.add(row * pitch),
                        row_bytes,
                    ));
                }
            }
        }
        reader.context.Unmap(staging, 0);
        if data.len() != needed {
            reader.buffers.put(data);
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8000_4005_u32 as i32,
            )));
        }
        if is_transparent_black_transition(&data, width, height) {
            reader.buffers.put(data);
            return Ok(None);
        }
        Ok(Some(Frame {
            width,
            height,
            data,
            at,
            hdr,
            gpu: None,
            pool: Some(Arc::clone(&reader.buffers)),
        }))
    }
}

/// Where a shared window's client area sits in its capture right now.
fn window_crop(window: HWND, content: (u32, u32)) -> Option<Crop> {
    let geometry = super::enumerate::client_geometry(window)?;
    client_crop(
        geometry.frame,
        geometry.client_origin,
        geometry.client_size,
        content,
    )
}

/// Copies the frame's texture (a window's client area only) to the staging texture, releases the WGC frame, and
/// reads that same picture back. Each delivered frame is the one that just arrived, stamped with its own arrival: an
/// earlier ping-pong ring handed over the previous picture, so a still source never delivered its last one and the
/// first frame after a pause went out with the stale timestamp of the frame before it.
fn read_frame(
    reader: &mut Reader,
    pool: &Direct3D11CaptureFramePool,
    mut frame: ClosingFrame,
    at: Instant,
) -> windows::core::Result<Option<Frame>> {
    if reader.window.is_some_and(is_window_minimized_or_cloaked) {
        frame.close_now();
        return Ok(None);
    }
    let raw_frame = frame.as_ref().ok_or_else(|| {
        windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4005_u32 as i32))
    })?;
    let content = raw_frame.ContentSize()?;
    if content.Width <= 0 || content.Height <= 0 {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x8000_4005_u32 as i32,
        )));
    }
    let resized =
        content.Width != reader.last_size.Width || content.Height != reader.last_size.Height;
    let surface = raw_frame.Surface()?;
    let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
    // SAFETY: the texture is the frame's own; CopySubresourceRegion, Map and Unmap execute sequentially under the
    // reader lock, and the WGC frame closes before any pool.Recreate or Map.
    unsafe {
        let texture: ID3D11Texture2D = access.GetInterface()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut desc);
        let visible = (
            (content.Width as u32).min(desc.Width),
            (content.Height as u32).min(desc.Height),
        );
        let crop = reader
            .window
            .and_then(|window| window_crop(window, visible))
            .unwrap_or(Crop {
                x: 0,
                y: 0,
                width: visible.0,
                height: visible.1,
            });
        let is_hdr_frame = desc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT;
        if reader.gpu_pipeline.is_some()
            && (is_hdr_frame || desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM)
        {
            if is_hdr_frame
                && reader
                    .gpu_pipeline
                    .as_ref()
                    .is_some_and(|pipeline| !pipeline.has_idle_slot())
            {
                drop(texture);
                drop(access);
                drop(surface);
                frame.close_now();
                if resized {
                    reader.last_size = content;
                    if let Some(pipeline) = reader.gpu_pipeline.as_mut() {
                        pipeline.clear_input_views();
                    }
                    pool.Recreate(&reader.d3d, reader.pool_format, POOL_BUFFERS, content)?;
                }
                return Ok(None);
            }
            let gpu_source = if is_hdr_frame {
                let sdr_white_scrgb = reader.sdr_white_scrgb;
                reader.tonemapper.as_mut().and_then(|tonemapper| {
                    tonemapper
                        .tonemap_to_rt(&reader.device, &reader.context, &texture, crop, sdr_white_scrgb)
                        .ok()
                        .map(|rt| {
                            (
                                rt,
                                (crop.width, crop.height),
                                Crop {
                                    x: 0,
                                    y: 0,
                                    width: crop.width,
                                    height: crop.height,
                                },
                            )
                        })
                })
            } else {
                Some((texture.clone(), (desc.Width, desc.Height), crop))
            };
            if let Some((src_tex, src_size, src_crop)) = gpu_source
                && let Some(pipeline) = reader.gpu_pipeline.as_mut()
            {
                match pipeline.convert(&reader.device, &reader.context, &src_tex, src_size, src_crop)
                {
                    Ok(gpu_frame) => {
                        if gpu_frame.is_some() {
                            // Submit GPU work referencing the WGC texture before releasing its frame pool slot.
                            reader.context.Flush();
                        }
                        drop(src_tex);
                        drop(texture);
                        drop(access);
                        drop(surface);
                        frame.close_now();
                        if resized {
                            reader.last_size = content;
                            pipeline.clear_input_views();
                            pool.Recreate(&reader.d3d, reader.pool_format, POOL_BUFFERS, content)?;
                        }
                        return Ok(gpu_frame.map(|gpu| Frame {
                            width: crop.width,
                            height: crop.height,
                            data: Vec::new(),
                            at,
                            hdr: is_hdr_frame,
                            gpu: Some(gpu),
                            pool: None,
                        }));
                    }
                    Err(err) => {
                        tracing::warn!(
                            "GPU NV12 conversion failed ({err}); falling back to CPU readback"
                        );
                        reader.gpu_pipeline = None;
                    }
                }
            } else {
                reader.gpu_pipeline = None;
            }
        }
        let staging_format = if is_hdr_frame {
            DXGI_FORMAT_B8G8R8A8_UNORM
        } else {
            desc.Format
        };
        if reader
            .staging
            .as_ref()
            .is_none_or(|(_, w, h, f)| *w != crop.width || *h != crop.height || *f != staging_format)
        {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: crop.width,
                Height: crop.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: staging_format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging = None;
            reader
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))?;
            reader.staging = staging.map(|tex| (tex, crop.width, crop.height, staging_format));
        }
        let Some((staging, _, _, _)) = reader.staging.as_ref() else {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x8000_4005_u32 as i32,
            )));
        };
        if is_hdr_frame {
            let sdr_white_scrgb = reader.sdr_white_scrgb;
            let Some(tonemapper) = reader.tonemapper.as_mut() else {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    0x8000_4005_u32 as i32,
                )));
            };
            tonemapper.tonemap_to_staging(
                &reader.device,
                &reader.context,
                &texture,
                crop,
                sdr_white_scrgb,
                staging,
            )?;
        } else {
            let region = D3D11_BOX {
                left: crop.x,
                top: crop.y,
                front: 0,
                right: crop.x + crop.width,
                bottom: crop.y + crop.height,
                back: 1,
            };
            reader
                .context
                .CopySubresourceRegion(staging, 0, 0, 0, 0, &texture, 0, Some(&region));
        }
        // Submit GPU commands referencing the WGC surface before returning the frame slot to DWM.
        reader.context.Flush();
        drop(texture);
        drop(access);
        drop(surface);
        frame.close_now();
        if resized {
            // The source was resized: later frames come at the new size.
            reader.last_size = content;
            if let Some(pipeline) = reader.gpu_pipeline.as_mut() {
                pipeline.clear_input_views();
            }
            pool.Recreate(&reader.d3d, reader.pool_format, POOL_BUFFERS, content)?;
        }
        map_staging(reader, crop.width, crop.height, at, is_hdr_frame)
    }
}

/// Asks Windows for programmatic and best-effort borderless capture consent, giving up at once when `cancel` is set.
fn request_access(cancel: &AtomicBool) -> Result<()> {
    let Ok(operation) =
        GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Programmatic)
    else {
        // Builds without the consent API report their decision through the capture item instead.
        return Ok(());
    };
    let deadline = Instant::now() + CONSENT_TIMEOUT;
    while operation.Status().is_ok_and(|status| status.0 == 0) {
        if cancel.load(Ordering::Acquire) {
            return Err(Error::unavailable("Screen sharing was cancelled"));
        }
        if Instant::now() >= deadline {
            // Nobody answered; let the capture item give its own verdict.
            return Ok(());
        }
        std::thread::sleep(CONSENT_POLL);
    }
    match operation.GetResults() {
        // Only a decision the user made is trusted: an unpackaged executable reports NotDeclaredByApp even where
        // capture is already allowed, and that decision still belongs to the capture item.
        Ok(status)
            if status == AppCapabilityAccessStatus::DeniedByUser
                || status == AppCapabilityAccessStatus::DeniedBySystem =>
        {
            return Err(Error::unavailable(DENIED));
        }
        _ => {}
    }
    if let Ok(borderless) =
        GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless)
    {
        let border_deadline = Instant::now() + CONSENT_TIMEOUT.min(Duration::from_millis(250));
        while borderless.Status().is_ok_and(|status| status.0 == 0) {
            if cancel.load(Ordering::Acquire) {
                return Err(Error::unavailable("Screen sharing was cancelled"));
            }
            if Instant::now() >= border_deadline {
                break;
            }
            std::thread::sleep(CONSENT_POLL);
        }
    }
    Ok(())
}

fn refusal(error: &windows::core::Error) -> Error {
    if error.code().0 as u32 == ACCESS_DENIED {
        Error::unavailable(DENIED)
    } else {
        Error::unavailable(format!("Screen capture could not be started: {error}"))
    }
}

fn failed(what: &str, error: &windows::core::Error) -> Error {
    Error::unavailable(format!(
        "Screen capture could not be started ({what}): {error}"
    ))
}

fn min_update_interval_100ns(fps: u32) -> i64 {
    (10_000_000_i64 / i64::from(fps.clamp(1, 240))) * 9 / 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_capture_never_turns_cursor_capture_off() {
        // The clip buffer and the picker thumbnails ask for no cursor, Go Live for one: a window keeps the default.
        assert_eq!(cursor_capture(SourceId::Window(0x1234), false), None);
        assert_eq!(cursor_capture(SourceId::Window(0x1234), true), None);
        assert_eq!(cursor_capture(SourceId::Display(1), false), Some(false));
        assert_eq!(cursor_capture(SourceId::Display(1), true), Some(true));
    }

    #[test]
    fn min_update_interval_scales_with_target_fps() {
        assert_eq!(min_update_interval_100ns(30), 299_999);
        assert_eq!(min_update_interval_100ns(60), 149_999);
        assert!(min_update_interval_100ns(0) > min_update_interval_100ns(30));
    }

    #[test]
    fn frame_drop_recycles_buffer_up_to_pool_limit() {
        let pool = BufferPool::new();
        let data = pool.take(4096);
        let ptr = data.as_ptr();
        let cap = data.capacity();
        assert!(cap >= 4096);

        let frame = Frame {
            width: 32,
            height: 32,
            data,
            at: Instant::now(),
            hdr: false,
            gpu: None,
            pool: Some(Arc::clone(&pool)),
        };
        drop(frame);

        let reused = pool.take(4096);
        assert_eq!(reused.as_ptr(), ptr);
        assert_eq!(reused.capacity(), cap);
        assert!(reused.is_empty());

        for _ in 0..(FRAME_POOL_LIMIT + 3) {
            pool.put(vec![0u8; 4096]);
        }
        assert_eq!(pool.len(), FRAME_POOL_LIMIT);
    }

    #[test]
    fn buffer_pool_clear_drops_buffers_and_rejects_late_frame_returns() {
        let pool = BufferPool::new();
        let in_flight = pool.take(8192);
        pool.put(vec![0u8; 8192]);
        assert_eq!(pool.len(), 1);

        let frame = Frame {
            width: 64,
            height: 32,
            data: in_flight,
            at: Instant::now(),
            hdr: false,
            gpu: None,
            pool: Some(Arc::clone(&pool)),
        };

        pool.clear();
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.buffers.lock().unwrap().capacity(), 0);

        // An in-flight Frame dropped after Capture::drop must not repopulate the closed pool.
        drop(frame);
        pool.put(vec![0u8; 8192]);
        assert_eq!(pool.len(), 0);
        assert_eq!(pool.buffers.lock().unwrap().capacity(), 0);
    }

    #[test]
    fn drain_latest_drops_superseded_frames_immediately_and_handles_empty() {
        use std::cell::Cell;
        use std::collections::VecDeque;
        use std::rc::Rc;

        struct Counted(usize, Rc<Cell<usize>>);
        impl Drop for Counted {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }

        let empty: Option<Counted> = drain_latest(|| None);
        assert!(empty.is_none());

        let drops = Rc::new(Cell::new(0));
        let mut queue: VecDeque<Counted> =
            (1..=4).map(|id| Counted(id, Rc::clone(&drops))).collect();
        let kept = drain_latest(|| queue.pop_front()).unwrap();
        assert_eq!(kept.0, 4);
        assert_eq!(drops.get(), 3);
        drop(kept);
        assert_eq!(drops.get(), 4);
    }

    /// The crop assumes a window's capture covers its extended frame bounds: the capture item's size must equal them.
    #[test]
    #[ignore = "reads the geometry of the windows on this desktop"]
    fn window_captures_cover_the_extended_frame_bounds() {
        let mut checked = 0;
        for source in super::super::sources().unwrap() {
            let SourceId::Window(handle) = source.id else {
                continue;
            };
            let window = HWND(handle as usize as _);
            let Some(super::super::enumerate::Geometry {
                frame,
                client_origin: origin,
                client_size: client,
            }) = super::super::enumerate::client_geometry(window)
            else {
                continue;
            };
            let Ok(item) = create_item(source.id) else {
                continue;
            };
            let size = item.Size().unwrap();
            println!(
                "{:?}: item {}x{}, frame {:?} = {}x{}, client at {:?} {:?}, shared {}x{}",
                source.name,
                size.Width,
                size.Height,
                frame,
                frame.2 - frame.0,
                frame.3 - frame.1,
                origin,
                client,
                source.width,
                source.height
            );
            assert_eq!(
                (size.Width, size.Height),
                (frame.2 - frame.0, frame.3 - frame.1)
            );
            checked += 1;
        }
        println!("{checked} windows checked");
    }

    #[test]
    fn a_stale_source_is_repainted_after_five_seconds_then_reset_every_five() {
        let s = Duration::from_secs;
        assert_eq!(GRAPHICS_CAPTURE_STALE, s(5));
        assert_eq!(stale_step(Duration::from_millis(4_999), 0), None);
        assert_eq!(stale_step(s(5), 0), Some(Stale::Repaint));
        // Once repainted, nothing until a second timeout has passed, then a reset per timeout.
        assert_eq!(stale_step(s(7), 1), None);
        assert_eq!(stale_step(s(10), 1), Some(Stale::Reset));
        assert_eq!(stale_step(s(12), 2), None);
        assert_eq!(stale_step(s(15), 2), Some(Stale::Reset));
    }

    #[test]
    fn window_shares_crop_to_the_client_area_on_even_sides() {
        // A 1000x700 frame at (100, 50); the client area starts 8 px in and 31 px down and is 984x661.
        let crop = client_crop((100, 50, 1100, 750), (108, 81), (984, 661), (1000, 700)).unwrap();
        assert_eq!(
            crop,
            Crop {
                x: 8,
                y: 31,
                width: 984,
                height: 660
            }
        );
        // A client area larger than the delivered content is clamped to it.
        let crop = client_crop((0, 0, 800, 600), (0, 30), (800, 600), (800, 600)).unwrap();
        assert_eq!((crop.width, crop.height), (800, 570));
        // A client area with no size (minimized) or outside the frame keeps the whole frame.
        // A borderless client area reaching past the frame keeps the part inside it.
        let crop = client_crop((0, 0, 800, 600), (-1, -1), (802, 602), (800, 600)).unwrap();
        assert_eq!((crop.x, crop.y, crop.width, crop.height), (0, 0, 800, 600));
        assert_eq!(
            client_crop((0, 0, 800, 600), (0, 0), (0, 0), (800, 600)),
            None
        );
        assert_eq!(
            client_crop((0, 0, 800, 600), (900, 0), (10, 10), (800, 600)),
            None
        );
    }

    #[test]
    fn closed_or_destroyed_window_handle_is_not_alive() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
        };
        use windows::core::PCWSTR;

        assert!(!window_handle_exists(0));
        assert!(!window_handle_exists(0x00FF_FFFF));

        let class: [u16; 7] = [
            b'S' as u16,
            b'T' as u16,
            b'A' as u16,
            b'T' as u16,
            b'I' as u16,
            b'C' as u16,
            0,
        ];
        // SAFETY: creates and destroys a message-only STATIC window with valid null-terminated UTF-16 class name.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
            .expect("message-only test window");
            let raw = hwnd.0 as usize as u64;
            assert!(window_handle_exists(raw));
            let _ = DestroyWindow(HWND(raw as usize as _));
            assert!(!window_handle_exists(raw));
        }
    }

    /// The first frames of the primary display: each one handed over is the picture that just arrived, so its
    /// arrival time is fresh when it is delivered.
    #[test]
    #[ignore = "captures the primary display"]
    fn delivered_frames_are_the_ones_that_just_arrived() {
        let display = super::super::sources()
            .unwrap()
            .into_iter()
            .find(|source| matches!(source.id, SourceId::Display(_)))
            .expect("a display");
        let (send, receive) = std::sync::mpsc::sync_channel::<(Instant, Instant)>(8);
        let cancel = AtomicBool::new(false);
        let _capture = Capture::start(
            display.id,
            false,
            60,
            &cancel,
            || true,
            move |frame| {
                let _ = send.try_send((frame.at, Instant::now()));
            },
            || {},
        )
        .unwrap();
        let (at, delivered) = receive
            .recv_timeout(Duration::from_secs(3))
            .expect("a first frame");
        // The first frame comes at once, not when a second one arrives.
        assert!(delivered.duration_since(at) < Duration::from_millis(100));
        // The read-back of each following frame, copy and map included, against a 60 fps frame interval.
        let mut waits: Vec<Duration> = (0..30)
            .filter_map(|_| receive.recv_timeout(Duration::from_secs(2)).ok())
            .map(|(at, delivered)| delivered.duration_since(at))
            .collect();
        waits.sort();
        if let (Some(median), Some(worst)) = (waits.get(waits.len() / 2), waits.last()) {
            println!(
                "{} frames: read-back median {median:?}, worst {worst:?}",
                waits.len()
            );
        }
    }

    #[test]
    fn hdr_tonemap_normalizes_sdr_white_rolls_off_highlights_and_preserves_hue() {
        assert_eq!(tonemap_scrgb_pixel(0.0, 0.0, 0.0, 2.5), [0, 0, 0]);
        assert_eq!(tonemap_scrgb_pixel(-0.2, f32::NAN, 0.0, 2.5), [0, 0, 0]);

        // Mid-gray (0.214 * sdr_white -> sRGB ~0.5 = 127)
        let mid = tonemap_scrgb_pixel(2.5 * 0.214, 2.5 * 0.214, 2.5 * 0.214, 2.5);
        assert!(mid[0] >= 125 && mid[0] <= 129, "mid={mid:?}");

        // SDR white at configured white level (2.5 scRGB = 200 nits) stays bright
        let sdr_white = tonemap_scrgb_pixel(2.5, 2.5, 2.5, 2.5);
        assert!(sdr_white[0] >= 244 && sdr_white[0] < 255, "sdr_white={sdr_white:?}");

        // Bright HDR highlights compress monotonically below/up to 255 without clipping below SDR white
        let hdr_4x = tonemap_scrgb_pixel(10.0, 10.0, 10.0, 2.5);
        let hdr_10x = tonemap_scrgb_pixel(25.0, 25.0, 25.0, 2.5);
        assert!(hdr_4x[0] > sdr_white[0] && hdr_4x[0] <= hdr_10x[0]);

        // Colored highlight preserves channel ordering
        let warm = tonemap_scrgb_pixel(8.0, 4.0, 1.0, 2.5);
        assert!(warm[0] > warm[1] && warm[1] > warm[2], "warm={warm:?}");

        // Non-finite scRGB inputs sanitize cleanly without collapsing +Inf highlights to black
        assert_eq!(
            tonemap_scrgb_pixel(f32::INFINITY, f32::INFINITY, f32::INFINITY, 2.5),
            [255, 255, 255]
        );
        assert_eq!(
            tonemap_scrgb_pixel(f32::NEG_INFINITY, f32::NAN, f32::NEG_INFINITY, 2.5),
            [0, 0, 0]
        );
        assert_eq!(
            tonemap_scrgb_pixel(f32::INFINITY, 0.0, f32::NAN, 2.5),
            [255, 0, 0]
        );
    }

    #[test]
    fn tonemap_hlsl_compiles_without_warnings_and_sanitizes_inf_nan_on_gpu() {
        const D3DCOMPILE_WARNINGS_ARE_ERRORS: u32 = 1 << 18;
        for (entry, target) in [
            (b"VSMain\0".as_slice(), b"vs_5_0\0".as_slice()),
            (b"PSMain\0".as_slice(), b"ps_5_0\0".as_slice()),
        ] {
            let mut code = None;
            let mut errors: Option<ID3DBlob> = None;
            // SAFETY: `TONEMAP_HLSL` is valid ASCII; entry/target are NUL-terminated.
            let res = unsafe {
                D3DCompile(
                    TONEMAP_HLSL.as_ptr().cast(),
                    TONEMAP_HLSL.len(),
                    PCSTR::null(),
                    None,
                    None,
                    PCSTR(entry.as_ptr()),
                    PCSTR(target.as_ptr()),
                    D3DCOMPILE_IEEE_STRICTNESS | D3DCOMPILE_WARNINGS_ARE_ERRORS,
                    0,
                    &mut code,
                    Some(&mut errors),
                )
            };
            let msg = errors.map(|blob| {
                // SAFETY: D3DCompile error blob contains ASCII diagnostic bytes.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        blob.GetBufferPointer().cast::<u8>(),
                        blob.GetBufferSize(),
                    )
                };
                String::from_utf8_lossy(bytes).into_owned()
            });
            assert!(
                res.is_ok() && code.is_some(),
                "D3DCompile failed for {}: res={res:?}, msg={msg:?}",
                String::from_utf8_lossy(entry)
            );
        }

        let Ok((device, context)) = create_device() else {
            return;
        };
        let mut tm = HdrTonemapper::new(&device).expect("create tonemapper");
        // IEEE 754 binary16 bit patterns: +Inf = 0x7C00, -Inf = 0xFC00, qNaN = 0x7E00, 1.0 = 0x3C00, 0.0 = 0x0000.
        const POS_INF: u16 = 0x7C00;
        const NEG_INF: u16 = 0xFC00;
        const QNAN: u16 = 0x7E00;
        const ONE: u16 = 0x3C00;
        const ZERO: u16 = 0x0000;
        let pixels: [[u16; 4]; 4] = [
            [POS_INF, POS_INF, POS_INF, ONE],
            [QNAN, QNAN, QNAN, ONE],
            [NEG_INF, NEG_INF, NEG_INF, ONE],
            [POS_INF, ZERO, QNAN, ONE],
        ];
        let src_desc = D3D11_TEXTURE2D_DESC {
            Width: 4,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: size_of_val(&pixels) as u32,
            SysMemSlicePitch: 0,
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: 4,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        // SAFETY: local D3D11 textures initialized from stack pixel array; Map is balanced by Unmap.
        unsafe {
            let mut src_tex = None;
            device
                .CreateTexture2D(&src_desc, Some(&init), Some(&mut src_tex))
                .expect("create f16 src");
            let src_tex = src_tex.unwrap();
            let mut staging = None;
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .expect("create staging");
            let staging = staging.unwrap();
            tm.tonemap_to_staging(
                &device,
                &context,
                &src_tex,
                Crop {
                    x: 0,
                    y: 0,
                    width: 4,
                    height: 1,
                },
                2.5,
                &staging,
            )
            .expect("tonemap_to_staging");
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map");
            let out = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), 16).to_vec();
            context.Unmap(&staging, 0);
            // Output format is B8G8R8A8_UNORM.
            assert_eq!(&out[0..4], &[255, 255, 255, 255], "+Inf should map to white");
            assert_eq!(&out[4..8], &[0, 0, 0, 255], "NaN should map to black");
            assert_eq!(&out[8..12], &[0, 0, 0, 255], "-Inf should map to black");
            assert_eq!(
                &out[12..16],
                &[0, 0, 255, 255],
                "(+Inf, 0, NaN) should map to pure red (BGRA [0,0,255,255])"
            );
        }
    }

    #[test]
    fn transparent_black_transition_requires_zero_alpha_and_all_zero_pixels() {
        assert!(!is_transparent_black_transition(&[], 0, 0));
        assert!(!is_transparent_black_transition(&[0, 0, 0, 0], 2, 1));
        assert!(is_transparent_black_transition(&[0; 4], 1, 1));
        assert!(is_transparent_black_transition(&[0; 64 * 64 * 4], 64, 64));

        // Legitimate opaque black screen (0, 0, 0, 255) must NEVER be dropped.
        let mut opaque_black = vec![0u8; 64 * 64 * 4];
        for px in opaque_black.chunks_exact_mut(4) {
            px[3] = 255;
        }
        assert!(!is_transparent_black_transition(&opaque_black, 64, 64));

        // Single non-zero alpha off the 16x16 sampled grid must return false.
        let mut single_alpha = vec![0u8; 64 * 64 * 4];
        single_alpha[(3 * 64 + 5) * 4 + 3] = 1;
        assert!(!is_transparent_black_transition(&single_alpha, 64, 64));

        // Single non-zero colour channel at the last pixel must return false.
        let mut single_color = vec![0u8; 35 * 19 * 4];
        single_color[35 * 19 * 4 - 2] = 1;
        assert!(!is_transparent_black_transition(&single_color, 35, 19));
    }

    #[test]
    fn letterbox_rect_matches_aspect_preserving_centering() {
        assert_eq!(letterbox_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(letterbox_rect(2560, 1440, 1280, 720), (0, 0, 1280, 720));
        // 4:3 inside 16:9 -> centered pillarbox (80 px bars left and right).
        assert_eq!(letterbox_rect(480, 360, 640, 360), (80, 0, 480, 360));
        // 21:9 (2520x1080) inside 16:9 (1280x720) -> centered letterbox top/bottom.
        let (x, y, w, h) = letterbox_rect(2520, 1080, 1280, 720);
        assert_eq!((x, w), (0, 1280));
        assert!(y > 0 && h < 720 && y * 2 + h <= 720);
    }

    fn loaded_module(dll_name: &str) -> bool {
        unsafe extern "system" {
            fn GetModuleHandleW(lp_module_name: *const u16) -> *mut core::ffi::c_void;
        }
        let wide: Vec<u16> = dll_name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16; `GetModuleHandleW` only inspects loaded modules in this process.
        unsafe { !GetModuleHandleW(wide.as_ptr()).is_null() }
    }

    fn sample_decoded_yuv(pic: &Picture, x: u32, y: u32) -> (u8, u8, u8) {
        let data = pic.materialize().expect("materialize decoded picture");
        let (w, h) = (pic.width as usize, pic.height as usize);
        let (px, py) = (x as usize, y as usize);
        let y_val = data[py * w + px];
        match pic.layout {
            Layout::Nv12 => {
                let uv_off = w * h + (py / 2) * w + (px & !1);
                (y_val, data[uv_off], data[uv_off + 1])
            }
            Layout::I420 => {
                let u_off = w * h + (py / 2) * (w / 2) + (px / 2);
                let v_off = w * h + (w * h) / 4 + (py / 2) * (w / 2) + (px / 2);
                (y_val, data[u_off], data[v_off])
            }
            other => panic!("unexpected decoded layout: {other:?}"),
        }
    }

    fn make_bgra_texture(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        bgra: &[u8],
    ) -> ID3D11Texture2D {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        // SAFETY: `bgra` holds `width * height * 4` bytes matching `desc` and `SysMemPitch`.
        unsafe {
            device
                .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
                .expect("create synthetic BGRA texture");
        }
        tex.expect("non-null BGRA texture")
    }

    #[test]
    fn gpu_nv12_hlsl_fallback_compiles_without_warnings_and_preserves_bt601_and_letterbox() {
        const D3DCOMPILE_WARNINGS_ARE_ERRORS: u32 = 1 << 18;
        for (entry, target) in [
            (b"VSMain\0".as_slice(), b"vs_5_0\0".as_slice()),
            (b"PSY\0".as_slice(), b"ps_5_0\0".as_slice()),
            (b"PSUV\0".as_slice(), b"ps_5_0\0".as_slice()),
        ] {
            compile_hlsl_source(NV12_HLSL, entry, target, D3DCOMPILE_WARNINGS_ARE_ERRORS)
                .unwrap_or_else(|e| {
                    panic!(
                        "NV12_HLSL failed for {}: {e}",
                        String::from_utf8_lossy(entry)
                    )
                });
        }
        let Ok((device, context)) = create_device() else {
            return;
        };
        let hlsl = HlslNv12Converter::new(&device).expect("init HlslNv12Converter");
        let mut pipeline = GpuNv12Pipeline {
            out_width: 640,
            out_height: 360,
            backend: Nv12Backend::Hlsl(hlsl),
            slots: Vec::with_capacity(MAX_NV12_SLOTS),
        };
        // Solid pure red 480x360 BGRA -> pillarboxed into 640x360 (bars at x in 0..80 and 560..640).
        let mut bgra = vec![0u8; 480 * 360 * 4];
        for px in bgra.chunks_exact_mut(4) {
            px[2] = 255;
            px[3] = 255;
        }
        let src = make_bgra_texture(&device, 480, 360, &bgra);
        // SAFETY: local D3D11 textures owned by this test.
        let gpu = unsafe {
            pipeline
                .convert(
                    &device,
                    &context,
                    &src,
                    (480, 360),
                    Crop {
                        x: 0,
                        y: 0,
                        width: 480,
                        height: 360,
                    },
                )
                .expect("hlsl convert")
                .expect("nv12 slot")
        };
        assert_eq!(gpu.content_rect, (80, 0, 480, 360));
        let mut packed = Vec::new();
        // SAFETY: local NV12 texture belongs to `device`.
        unsafe {
            read_nv12_texture(&device, &context, gpu.texture(), 640, 360, &mut packed)
                .expect("readback nv12");
        }
        let pic = Picture::from_bytes(640, 360, Layout::Nv12, packed);
        let bar = sample_decoded_yuv(&pic, 20, 180);
        assert_eq!(bar, (16, 128, 128), "pillarbox bar should be studio black");
        let red = sample_decoded_yuv(&pic, 320, 180);
        assert!(
            red.0.abs_diff(82) <= 1 && red.1.abs_diff(90) <= 1 && red.2.abs_diff(240) <= 1,
            "expected BT.601 studio red ~(82, 90, 240), got {red:?}"
        );
    }

    #[test]
    fn gpu_zero_copy_d3d11_nv12_encode_decode_roundtrip_and_letterbox() {
        let Ok((device, context)) = create_device() else {
            return;
        };
        let dxgi: IDXGIDevice = device.cast().expect("IDXGIDevice");
        let (adapter_luid, adapter_vendor) = adapter_identity(&dxgi);
        let Ok(mf_runtime) = crate::mfrt::Runtime::open() else {
            return;
        };
        // SAFETY: `mf_runtime` keeps Media Foundation alive past `manager` drop below.
        let manager = unsafe {
            let mut reset_token = 0u32;
            let mut mgr: Option<IMFDXGIDeviceManager> = None;
            if MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr).is_err() {
                return;
            }
            let Some(mgr) = mgr else {
                return;
            };
            if mgr.ResetDevice(&device, reset_token).is_err() {
                return;
            }
            mgr
        };
        let manager_raw = manager.as_raw() as usize;

        // 1) 1280x720 4-quadrant colour pattern: TL=red, TR=green, BL=blue, BR=white.
        let (w, h) = (1280u32, 720u32);
        let mut bgra_a = vec![0u8; (w * h * 4) as usize];
        let mut bgra_b = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let px_a = match (x < w / 2, y < h / 2) {
                    (true, true) => [0, 0, 255, 255],       // red (BGRA)
                    (false, true) => [0, 255, 0, 255],      // green
                    (true, false) => [255, 0, 0, 255],      // blue
                    (false, false) => [255, 255, 255, 255], // white
                };
                // Shifted second pattern for delta + forced keyframe checks.
                let px_b = match (x < w / 2, y < h / 2) {
                    (true, true) => [255, 255, 255, 255],
                    (false, true) => [0, 0, 255, 255],
                    (true, false) => [0, 255, 0, 255],
                    (false, false) => [255, 0, 0, 255],
                };
                bgra_a[off..off + 4].copy_from_slice(&px_a);
                bgra_b[off..off + 4].copy_from_slice(&px_b);
            }
        }
        let tex_a = make_bgra_texture(&device, w, h, &bgra_a);
        let tex_b = make_bgra_texture(&device, w, h, &bgra_b);

        let cfg = crate::encode::Config {
            width: w,
            height: h,
            fps: 60,
            bitrate: 4_000_000,
            max_bytes: crate::h264::MAX_ACCESS_UNIT,
            profile: crate::encode::Profile::Main,
            content: crate::encode::Content::Screen,
        };
        let Ok(mut encoder) = crate::encode::Encoder::new_with_d3d11(
            cfg,
            Some(120),
            adapter_luid,
            adapter_vendor,
            Some(manager_raw),
        ) else {
            drop(manager);
            drop(mf_runtime);
            return;
        };
        if !encoder.uses_d3d11() {
            println!(
                "SKIP: hardware encoder did not advertise/accept D3D11 (backend={:?})",
                encoder.backend()
            );
            drop(encoder);
            drop(manager);
            drop(mf_runtime);
            return;
        }
        assert_eq!(
            encoder.d3d11_input_pool_stats(),
            Some((0, 0)),
            "input_pool must remain completely unallocated in GPU mode"
        );

        let mut pipeline = GpuNv12Pipeline::new(&device, &context, w, h).expect("GpuNv12Pipeline");
        let crop = Crop {
            x: 0,
            y: 0,
            width: w,
            height: h,
        };
        let mut units = Vec::new();
        for idx in 0..8u64 {
            let src = if idx < 4 { &tex_a } else { &tex_b };
            // SAFETY: local D3D11 textures on the same multithread-protected device.
            let gpu = unsafe {
                let frame = pipeline
                    .convert(&device, &context, src, (w, h), crop)
                    .expect("gpu convert")
                    .expect("pooled nv12 slot");
                context.Flush();
                frame
            };
            let force_kf = idx == 0 || idx == 5;
            if let Some(out) = encoder
                .encode_d3d11_at(gpu.texture(), force_kf, Duration::from_millis(idx * 16))
                .expect("encode_d3d11_at")
            {
                units.push(out);
            }
            if idx == 0 {
                // Verify tiny GPU preview helper produces a crisp downscaled RGBA picture.
                let preview = unsafe { read_nv12_preview_vpe(&device, &context, &gpu, 320, 180) }
                    .expect("vpe preview");
                assert_eq!((preview.width, preview.height, preview.layout), (320, 180, Layout::Rgba));
                let pbytes = preview.cpu_bytes().expect("preview bytes");
                let tl = (40 * 320 + 40) * 4;
                assert!(
                    pbytes[tl] > 200 && pbytes[tl + 1] < 40 && pbytes[tl + 2] < 40,
                    "expected red top-left in preview, got {:?}",
                    &pbytes[tl..tl + 4]
                );
            }
        }
        for _ in 0..8 {
            if let Some(out) = encoder.take_pending_output().expect("drain pending") {
                units.push(out);
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(
            encoder.d3d11_input_pool_stats(),
            Some((0, 0)),
            "input_pool must still be empty after encoding frames in GPU mode"
        );
        let keyframes = units.iter().filter(|u| u.keyframe).count();
        let deltas = units.iter().filter(|u| !u.keyframe).count();
        assert!(
            keyframes >= 2 && deltas >= 1,
            "expected >=2 keyframes (initial + force_keyframe) and >=1 delta, got keyframes={keyframes}, deltas={deltas}, total={}",
            units.len()
        );

        let mut decoder = crate::decode::Decoder::new().expect("Decoder::new");
        let mut decoded_first = None;
        for unit in &units {
            if let Ok(Some(pic)) = decoder.decode(&unit.data) {
                decoded_first = Some(pic);
                break;
            }
        }
        let pic = decoded_first.expect("decoded keyframe from D3D11 encoder");
        assert_eq!((pic.width, pic.height), (w, h));
        // Sample inside each quadrant of pattern A: red, green, blue, white.
        let tl = sample_decoded_yuv(&pic, w / 4, h / 4);
        let tr = sample_decoded_yuv(&pic, 3 * w / 4, h / 4);
        let bl = sample_decoded_yuv(&pic, w / 4, 3 * h / 4);
        let br = sample_decoded_yuv(&pic, 3 * w / 4, 3 * h / 4);
        assert!(
            tl.0.abs_diff(82) <= 12 && tl.1 < 110 && tl.2 > 215,
            "red quadrant mismatch: {tl:?}"
        );
        assert!(
            tr.0.abs_diff(145) <= 15 && tr.1 < 80 && tr.2 < 60,
            "green quadrant mismatch: {tr:?}"
        );
        assert!(
            bl.0.abs_diff(41) <= 12 && bl.1 > 215 && bl.2 < 125,
            "blue quadrant mismatch: {bl:?}"
        );
        assert!(
            br.0 >= 225 && br.1.abs_diff(128) <= 6 && br.2.abs_diff(128) <= 6,
            "white quadrant mismatch: {br:?}"
        );
        let amd_loaded = loaded_module("amdh264enc64.dll");
        let nvd3d9_loaded = loaded_module("nvd3dumx.dll");
        println!(
            "D3D11_GPU_ENCODE_OK backend={:?} uses_d3d11=true units={} keyframes={} deltas={} \
             red={tl:?} green={tr:?} blue={bl:?} white={br:?} amdh264enc64_loaded={amd_loaded} \
             nvd3dumx_loaded={nvd3d9_loaded} slots_allocated={}",
            encoder.backend(),
            units.len(),
            keyframes,
            deltas,
            pipeline.slots.len()
        );
        // Drop encoder strictly before pipeline, device manager, and MF runtime.
        drop(encoder);
        drop(pipeline);

        // 2) Non-16:9 480x360 -> 640x360 pillarbox round-trip check.
        let mut box_bgra = vec![0u8; 480 * 360 * 4];
        for px in box_bgra.chunks_exact_mut(4) {
            px[0] = 255; // blue
            px[1] = 255; // green -> cyan
            px[2] = 0;
            px[3] = 255;
        }
        let box_tex = make_bgra_texture(&device, 480, 360, &box_bgra);
        let mut lb_pipeline = GpuNv12Pipeline::new(&device, &context, 640, 360).expect("lb pipe");
        let lb_cfg = crate::encode::Config {
            width: 640,
            height: 360,
            fps: 30,
            bitrate: 1_500_000,
            max_bytes: crate::h264::MAX_ACCESS_UNIT,
            profile: crate::encode::Profile::Main,
            content: crate::encode::Content::Screen,
        };
        let mut lb_enc = crate::encode::Encoder::new_with_d3d11(
            lb_cfg,
            Some(30),
            adapter_luid,
            adapter_vendor,
            Some(manager_raw),
        )
        .expect("lb encoder");
        assert!(lb_enc.uses_d3d11());
        let mut lb_units = Vec::new();
        for idx in 0..4u64 {
            // SAFETY: local textures on `device`.
            let gpu = unsafe {
                let f = lb_pipeline
                    .convert(
                        &device,
                        &context,
                        &box_tex,
                        (480, 360),
                        Crop {
                            x: 0,
                            y: 0,
                            width: 480,
                            height: 360,
                        },
                    )
                    .expect("lb convert")
                    .expect("lb slot");
                context.Flush();
                f
            };
            assert_eq!(gpu.content_rect, (80, 0, 480, 360));
            if let Some(out) = lb_enc
                .encode_d3d11_at(gpu.texture(), idx == 0, Duration::from_millis(idx * 33))
                .expect("lb encode")
            {
                lb_units.push(out);
            }
        }
        let mut lb_dec = crate::decode::Decoder::new().expect("lb decoder");
        let mut lb_pic = None;
        for u in &lb_units {
            if let Ok(Some(p)) = lb_dec.decode(&u.data) {
                lb_pic = Some(p);
                break;
            }
        }
        let lb_pic = lb_pic.expect("decoded letterboxed frame");
        assert_eq!((lb_pic.width, lb_pic.height), (640, 360));
        let left_bar = sample_decoded_yuv(&lb_pic, 20, 180);
        let right_bar = sample_decoded_yuv(&lb_pic, 620, 180);
        let center = sample_decoded_yuv(&lb_pic, 320, 180);
        assert!(
            left_bar.0.abs_diff(16) <= 6
                && left_bar.1.abs_diff(128) <= 6
                && left_bar.2.abs_diff(128) <= 6,
            "left pillarbox bar not studio black (~16, 128, 128): {left_bar:?}"
        );
        assert!(
            right_bar.0.abs_diff(16) <= 6
                && right_bar.1.abs_diff(128) <= 6
                && right_bar.2.abs_diff(128) <= 6,
            "right pillarbox bar not studio black (~16, 128, 128): {right_bar:?}"
        );
        assert!(
            center.0 > 150 && center.1 > 150 && center.2 < 60,
            "center cyan mismatch: {center:?}"
        );
        println!(
            "D3D11_LETTERBOX_OK left_bar={left_bar:?} center_cyan={center:?} right_bar={right_bar:?}"
        );

        drop(lb_enc);
        drop(lb_pipeline);
        drop(manager);
        // SAFETY: clean GPU context teardown matching `Capture::drop`.
        unsafe {
            context.ClearState();
            context.Flush();
            if let Ok(dxgi3) = device.cast::<IDXGIDevice3>() {
                dxgi3.Trim();
            }
        }
        drop(mf_runtime);
    }

    #[test]
    fn create_device_sets_lowest_gpu_thread_priority_and_vpiv_cache_reuses_and_clears() {
        let Ok((device, context)) = create_device() else {
            return;
        };
        let dxgi: IDXGIDevice = device.cast().expect("IDXGIDevice");
        // SAFETY: read-only DXGI thread priority query on live device.
        let priority = unsafe { dxgi.GetGPUThreadPriority() };
        println!("GPU_THREAD_PRIORITY={priority:?}");
        if let Ok(prio) = priority {
            assert_eq!(prio, -7, "capture device should request lowest DXGI GPU priority");
        }

        let mut pipeline = GpuNv12Pipeline::new(&device, &context, 320, 180).expect("pipeline");
        if !matches!(pipeline.backend, Nv12Backend::VideoProc(_)) {
            return;
        }
        let pixels = vec![255u8; 320 * 180 * 4];
        let textures: Vec<ID3D11Texture2D> = (0..5)
            .map(|_| make_bgra_texture(&device, 320, 180, &pixels))
            .collect();
        let crop = Crop {
            x: 0,
            y: 0,
            width: 320,
            height: 180,
        };
        let cache_len = |p: &GpuNv12Pipeline| match &p.backend {
            Nv12Backend::VideoProc(vpe) => vpe.input_views.len(),
            Nv12Backend::Hlsl(_) => 0,
        };
        // Converting the same texture repeatedly caches exactly one input view.
        for _ in 0..3 {
            // SAFETY: local D3D11 textures on `device`.
            let _frame = unsafe {
                pipeline
                    .convert(&device, &context, &textures[0], (320, 180), crop)
                    .expect("convert")
                    .expect("slot")
            };
        }
        if matches!(pipeline.backend, Nv12Backend::VideoProc(_)) {
            assert_eq!(cache_len(&pipeline), 1);
            // Rotating through 5 distinct textures caps the cache at `MAX_VPIV_CACHE` (4).
            for tex in &textures {
                // SAFETY: local D3D11 textures on `device`.
                let _frame = unsafe {
                    pipeline
                        .convert(&device, &context, tex, (320, 180), crop)
                        .expect("convert")
                        .expect("slot")
                };
            }
            assert_eq!(cache_len(&pipeline), MAX_VPIV_CACHE);
            // Explicit clear drops every cached input view (matching pre-`pool.Recreate` / teardown).
            pipeline.clear_input_views();
            assert_eq!(cache_len(&pipeline), 0);
            // Source size change rebuilds the processor and clears views from the old generation.
            // SAFETY: local D3D11 textures on `device`.
            let _frame = unsafe {
                pipeline
                    .convert(&device, &context, &textures[0], (320, 180), crop)
                    .expect("convert")
                    .expect("slot")
            };
            assert_eq!(cache_len(&pipeline), 1);
            let big_pixels = vec![255u8; 640 * 360 * 4];
            let big_tex = make_bgra_texture(&device, 640, 360, &big_pixels);
            // SAFETY: local D3D11 textures on `device`.
            let _frame = unsafe {
                pipeline
                    .convert(
                        &device,
                        &context,
                        &big_tex,
                        (640, 360),
                        Crop {
                            x: 0,
                            y: 0,
                            width: 640,
                            height: 360,
                        },
                    )
                    .expect("convert resized")
                    .expect("slot")
            };
            assert_eq!(cache_len(&pipeline), 1);
        }
        // Pool exhaustion: holding all `MAX_NV12_SLOTS` reports no idle slot and `convert` returns `Ok(None)`.
        let mut held = Vec::new();
        for _ in 0..MAX_NV12_SLOTS {
            // SAFETY: local D3D11 textures on `device`.
            let frame = unsafe {
                pipeline
                    .convert(&device, &context, &textures[0], (320, 180), crop)
                    .expect("convert fill")
                    .expect("slot available")
            };
            held.push(frame);
        }
        assert!(!pipeline.has_idle_slot());
        // SAFETY: local D3D11 textures on `device`.
        let skipped = unsafe {
            pipeline
                .convert(&device, &context, &textures[0], (320, 180), crop)
                .expect("convert exhausted")
        };
        assert!(skipped.is_none());
        drop(held);
        assert!(pipeline.has_idle_slot());
    }

    #[test]
    #[ignore = "captures the primary monitor briefly via WGC without opening a window"]
    fn wgc_vpiv_cache_cycles_frame_pool_and_recreates_cleanly() {
        use windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTOPRIMARY;

        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            println!("WGC_SKIP: GraphicsCaptureSession unsupported");
            return;
        }
        // SAFETY: read-only monitor handle query returning the primary display.
        let hmon = unsafe { MonitorFromWindow(HWND::default(), MONITOR_DEFAULTTOPRIMARY) };
        if hmon.0.is_null() {
            println!("WGC_SKIP: no primary monitor");
            return;
        }
        let item = match create_item(SourceId::Display(hmon.0 as usize as u64)) {
            Ok(item) => item,
            Err(err) => {
                println!("WGC_SKIP: CreateForMonitor failed: {err}");
                return;
            }
        };
        let size = item.Size().expect("item size");
        let (device, context) = create_device().expect("create_device");
        let dxgi: IDXGIDevice = device.cast().expect("IDXGIDevice");
        // SAFETY: `dxgi` is a live DXGI device on `device`.
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|insp| insp.cast())
            .expect("IDirect3DDevice");
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &d3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            size,
        )
        .expect("CreateFreeThreaded");
        let session = pool.CreateCaptureSession(&item).expect("CreateCaptureSession");
        if session.SetIsBorderRequired(false).is_err() {
            println!("WGC_SKIP: SetIsBorderRequired(false) unsupported");
            let _ = session.Close();
            let _ = pool.Close();
            return;
        }
        let mut pipeline = GpuNv12Pipeline::new(&device, &context, 1280, 720).expect("pipeline");
        let is_vpe = matches!(pipeline.backend, Nv12Backend::VideoProc(_));
        session.StartCapture().expect("StartCapture");

        let mut converted = 0usize;
        let mut unique_ptrs = std::collections::HashSet::new();
        let mut cache_hits = 0usize;
        let deadline = Instant::now() + Duration::from_secs(3);
        while converted < 12 && Instant::now() < deadline {
            let Ok(raw_frame) = pool.TryGetNextFrame() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let mut frame = ClosingFrame(Some(raw_frame));
            let surface = frame.as_ref().unwrap().Surface().expect("surface");
            let access: IDirect3DDxgiInterfaceAccess = surface.cast().expect("access");
            // SAFETY: WGC texture belongs to `device` and `frame` closes after `Flush`.
            unsafe {
                let tex: ID3D11Texture2D = access.GetInterface().expect("tex");
                let raw = tex.as_raw() as usize;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let crop = Crop {
                    x: 0,
                    y: 0,
                    width: (size.Width as u32).min(desc.Width),
                    height: (size.Height as u32).min(desc.Height),
                };
                let seen_before = !unique_ptrs.insert(raw);
                if seen_before {
                    cache_hits += 1;
                }
                let gpu = pipeline
                    .convert(&device, &context, &tex, (desc.Width, desc.Height), crop)
                    .expect("vpe convert")
                    .expect("nv12 slot");
                context.Flush();
                drop(gpu);
                drop(tex);
                drop(access);
                drop(surface);
                frame.close_now();
            }
            converted += 1;
        }
        let cache_len_before = match &pipeline.backend {
            Nv12Backend::VideoProc(vpe) => vpe.input_views.len(),
            Nv12Backend::Hlsl(_) => 0,
        };
        pipeline.clear_input_views();
        let recreate_res = pool.Recreate(
            &d3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            POOL_BUFFERS,
            size,
        );
        let mut post_recreate = 0usize;
        let post_deadline = Instant::now() + Duration::from_secs(2);
        while post_recreate < 4 && Instant::now() < post_deadline {
            let Ok(raw_frame) = pool.TryGetNextFrame() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            let mut frame = ClosingFrame(Some(raw_frame));
            let surface = frame.as_ref().unwrap().Surface().expect("surface");
            let access: IDirect3DDxgiInterfaceAccess = surface.cast().expect("access");
            // SAFETY: same as above.
            unsafe {
                let tex: ID3D11Texture2D = access.GetInterface().expect("tex");
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                tex.GetDesc(&mut desc);
                let crop = Crop {
                    x: 0,
                    y: 0,
                    width: (size.Width as u32).min(desc.Width),
                    height: (size.Height as u32).min(desc.Height),
                };
                let gpu = pipeline
                    .convert(&device, &context, &tex, (desc.Width, desc.Height), crop)
                    .expect("post-recreate convert")
                    .expect("post-recreate slot");
                context.Flush();
                drop(gpu);
                drop(tex);
                drop(access);
                drop(surface);
                frame.close_now();
            }
            post_recreate += 1;
        }
        pipeline.clear_input_views();
        let close_start = Instant::now();
        let _ = session.Close();
        let _ = pool.Close();
        let close_ms = close_start.elapsed().as_millis();
        drop(pipeline);
        // SAFETY: teardown cleanup matching `Capture::drop`.
        unsafe {
            context.ClearState();
            context.Flush();
        }
        println!(
            "WGC_VPIV_PROBE is_vpe={is_vpe} size={}x{} converted={converted} unique_ptrs={} \
             cache_hits={cache_hits} cache_len_before={cache_len_before} \
             recreate={recreate_res:?} post_recreate={post_recreate} close_ms={close_ms}",
            size.Width,
            size.Height,
            unique_ptrs.len()
        );
        assert!(recreate_res.is_ok(), "pool.Recreate failed: {recreate_res:?}");
        assert!(converted >= 1, "expected at least 1 WGC frame");
        assert!(post_recreate >= 1, "expected at least 1 WGC frame after Recreate");
    }
}
