//! Go Live capture device pipeline: reads frames from a capture device (`mf:`, `dshow:`, `v4l2:`) via the existing
//! camera backends at the stream's chosen resolution and frame rate, skips call-only virtual backgrounds, and encodes
//! into the Go Live stream format with local preview, thumbnail capture, rate control, and clean unplug handling.

use super::format::Target;
use super::{NOT_FOUND, OPEN_TIMEOUT, parse_device_id};
use crate::convert::{PixelOrder, Raw, downscale_rgba, to_yuv420};
use crate::encode::{Backend, Config, Content, Encoder, Profile};
use crate::screen::{
    BITRATE_HIGH, BITRATE_MIN, BITRATE_OVERRIDE_MAX, BITRATE_OVERRIDE_MIN, LocalSink, MAX_FPS,
    MAX_HEIGHT, MAX_WIDTH, Overrides, Resolution, max_bitrate, preset_box, required_quality,
};
use crate::{EncodedFrame, Error, Picture, Result, VideoCodec, h264, rtp_ticks};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
    mpsc,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Preview thumbnail bounds matching `screen::worker` (`PREVIEW_WIDTH` x 360).
const PREVIEW_MAX_WIDTH: u32 = 640;
const PREVIEW_MAX_HEIGHT: u32 = 360;
/// Produce new thumbnails while callers are polling `take_preview`.
const PREVIEW_ACTIVE: Duration = Duration::from_secs(2);
const PREVIEW_INTERVAL: Duration = Duration::from_millis(66);
/// Bounded thread join on Drop so a wedged capture driver cannot block shutdown.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// One Go Live capture device stream configuration (official modules 742527, 754712, 31595).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceStreamSettings {
    /// Device id from [`super::devices`] (`mf:...`, `dshow:...`, `v4l2:...`).
    pub device_id: String,
    /// Encoded frame dimensions. Even, bounded by [`MAX_WIDTH`] x [`MAX_HEIGHT`].
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Top encoder bitrate in bits per second (`BITRATE_STANDARD` or `BITRATE_HIGH`).
    pub bitrate: u32,
    /// `maxResolution` announced in voice signaling op 12 (`setGoLiveSource`, module 31595).
    pub max_resolution: Option<(u32, u32)>,
    /// Initial video codec (`VideoCodec::H264`; switched live if the SFU picks HEVC or AV1).
    pub codec: VideoCodec,
    pub overrides: Overrides,
}

impl DeviceStreamSettings {
    /// Settings for an official Devices-tab choice. `Resolution::Source` is not offered on Devices
    /// (`tv` of module 742527) and returns `None`.
    pub fn new(device_id: String, resolution: Resolution, fps: u32) -> Option<Self> {
        if device_id.is_empty() || resolution == Resolution::Source {
            return None;
        }
        required_quality(resolution, fps)?;
        let (width, height) = preset_box(resolution)?;
        if width < 2
            || height < 2
            || width > MAX_WIDTH
            || height > MAX_HEIGHT
            || !width.is_multiple_of(2)
            || !height.is_multiple_of(2)
        {
            return None;
        }
        Some(Self {
            device_id,
            width,
            height,
            fps,
            bitrate: max_bitrate(resolution, fps),
            max_resolution: Some((width, height)),
            codec: VideoCodec::H264,
            overrides: Overrides::default(),
        })
    }

    /// Unlocked settings for plugin overrides (e.g. LimitlessScreenshare), accepting custom heights
    /// and frame rates up to 4K / [`MAX_FPS`] while still rejecting `Resolution::Source`.
    pub fn unlocked(device_id: String, resolution: Resolution, fps: u32) -> Option<Self> {
        if device_id.is_empty() || resolution == Resolution::Source || !(1..=MAX_FPS).contains(&fps)
        {
            return None;
        }
        let (raw_w, raw_h) = preset_box(resolution)?;
        let width = raw_w.min(MAX_WIDTH) & !1;
        let height = raw_h.min(MAX_HEIGHT) & !1;
        if width < 2 || height < 2 {
            return None;
        }
        Some(Self {
            device_id,
            width,
            height,
            fps,
            bitrate: max_bitrate(resolution, fps),
            max_resolution: Some((width, height)),
            codec: VideoCodec::H264,
            overrides: Overrides::default(),
        })
    }

    /// Capture target handed to the native camera backend's mode selector and software scaler.
    pub fn target(&self) -> Target {
        Target {
            width: self.width as usize,
            height: self.height as usize,
            fps: self.fps,
        }
    }

    pub fn effective_min_bitrate(&self) -> u32 {
        self.overrides.min_bitrate.map_or(BITRATE_MIN, |bps| {
            bps.clamp(BITRATE_OVERRIDE_MIN, BITRATE_OVERRIDE_MAX)
        })
    }

    pub fn validate_dimensions(&self) -> Result<()> {
        let bad = |what: &str| Err(Error::invalid(format!("capture device stream {what}")));
        if self.width < 2
            || self.height < 2
            || self.width > MAX_WIDTH
            || self.height > MAX_HEIGHT
            || !self.width.is_multiple_of(2)
            || !self.height.is_multiple_of(2)
        {
            return bad("size must be even and between 2x2 and 3840x2160");
        }
        if !(1..=MAX_FPS).contains(&self.fps) {
            return bad("frame rate must be between 1 and 240");
        }
        let floor = self.effective_min_bitrate().min(BITRATE_MIN);
        let ceiling = self.overrides.max_bitrate.map_or(BITRATE_HIGH, |cap| {
            cap.clamp(BITRATE_HIGH, BITRATE_OVERRIDE_MAX)
        });
        if !(floor..=ceiling).contains(&self.bitrate) {
            return bad("bitrate out of bounds");
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        parse_device_id(&self.device_id)?;
        self.validate_dimensions()
    }
}

fn codec_to_u8(codec: VideoCodec) -> u8 {
    match codec {
        VideoCodec::Hevc => 1,
        VideoCodec::Av1 => 2,
        _ => 0,
    }
}

fn u8_to_codec(raw: u8) -> VideoCodec {
    match raw {
        1 => VideoCodec::Hevc,
        2 => VideoCodec::Av1,
        _ => VideoCodec::H264,
    }
}

fn micros(origin: Instant) -> u64 {
    origin.elapsed().as_micros() as u64
}

fn gop_override_for(settings: &DeviceStreamSettings) -> Option<u32> {
    settings.overrides.keyframe_interval_ms.map(|ms| {
        if ms == 0 {
            0
        } else {
            ((u64::from(settings.fps) * ms + 500) / 1000).clamp(1, u64::from(u32::MAX)) as u32
        }
    })
}

fn out_time(at: Duration, last: &mut Option<Duration>) -> Duration {
    let at = match *last {
        Some(prev) if at <= prev => prev + Duration::from_micros(1),
        _ => at,
    };
    *last = Some(at);
    at
}

struct State {
    stop: AtomicBool,
    finished: AtomicBool,
    unplugged: AtomicBool,
    keyframe: AtomicBool,
    bitrate: AtomicU32,
    min_bitrate: u32,
    max_bitrate: u32,
    backend: AtomicU8,
    requested_codec: AtomicU8,
    active_codec: AtomicU8,
    codec_failure: AtomicU8,
    captured: AtomicU64,
    delivered: AtomicU64,
    encoded: AtomicU64,
    held: AtomicBool,
    drop_every: AtomicU32,
    error: Mutex<Option<String>>,
    preview: Mutex<Option<Picture>>,
    preview_taken: AtomicU64,
    local: Mutex<Option<LocalSink>>,
    local_preview_enabled: AtomicBool,
    origin: Instant,
}

impl State {
    fn new(settings: &DeviceStreamSettings, start_bitrate: u32) -> Self {
        let min_bitrate = settings.effective_min_bitrate().min(settings.bitrate);
        let max_bitrate = settings.bitrate.max(min_bitrate);
        let initial = start_bitrate.clamp(min_bitrate, max_bitrate);
        Self {
            stop: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            unplugged: AtomicBool::new(false),
            keyframe: AtomicBool::new(true),
            bitrate: AtomicU32::new(initial),
            min_bitrate,
            max_bitrate,
            backend: AtomicU8::new(0),
            requested_codec: AtomicU8::new(codec_to_u8(settings.codec)),
            active_codec: AtomicU8::new(codec_to_u8(settings.codec)),
            codec_failure: AtomicU8::new(0),
            captured: AtomicU64::new(0),
            delivered: AtomicU64::new(0),
            encoded: AtomicU64::new(0),
            held: AtomicBool::new(false),
            drop_every: AtomicU32::new(0),
            error: Mutex::new(None),
            preview: Mutex::new(None),
            preview_taken: AtomicU64::new(0),
            local: Mutex::new(None),
            local_preview_enabled: AtomicBool::new(true),
            origin: Instant::now(),
        }
    }
}

/// Active capture-device Go Live worker: owns the capture + encode thread.
pub struct StreamWorker {
    state: Arc<State>,
    thread: Option<JoinHandle<()>>,
}

impl StreamWorker {
    /// Opens the real OS capture device named in `settings.device_id` and streams encoded frames to `video`.
    pub fn start_at(
        settings: DeviceStreamSettings,
        start_bitrate: u32,
        video: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        settings.validate()?;
        if !cfg!(any(windows, target_os = "linux")) {
            return Err(Error::Unsupported("capture device streaming"));
        }
        let device_id = settings.device_id.clone();
        Self::start_with_source(
            settings,
            start_bitrate,
            move |stop, target, opened, emit| {
                run_os_device(stop, &device_id, target, opened, emit)
            },
            video,
        )
    }

    /// Starts the capture-device Go Live pipeline driven by a custom RGBA frame producer (used both
    /// internally by [`Self::start_at`] and by tests without touching real hardware).
    pub fn start_with_source(
        settings: DeviceStreamSettings,
        start_bitrate: u32,
        driver: impl FnOnce(
            &AtomicBool,
            Target,
            &mut dyn FnMut(),
            &mut dyn FnMut(Vec<u8>) -> Result<()>,
        ) -> Result<()>
            + Send
            + 'static,
        video: impl FnMut(EncodedFrame) + Send + 'static,
    ) -> Result<Self> {
        settings.validate_dimensions()?;
        let state = Arc::new(State::new(&settings, start_bitrate));
        let worker = state.clone();
        let (opened_send, opened) = mpsc::sync_channel::<Result<()>>(1);
        let thread = std::thread::Builder::new()
            .name("dc-media-device-stream".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_pipeline(&worker, settings, start_bitrate, driver, video, &opened_send)
                }))
                .unwrap_or_else(|_| Err(Error::failed("capture device worker panicked")));
                if let Err(error) = result {
                    if !worker.stop.load(Ordering::Acquire) {
                        let text = error.to_string();
                        if text == NOT_FOUND {
                            worker.unplugged.store(true, Ordering::Release);
                        }
                        *worker.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
                    }
                    let _ = opened_send.try_send(Err(error));
                }
                worker.finished.store(true, Ordering::Release);
            })
            .map_err(|e| Error::failed(format!("capture device worker could not start: {e}")))?;
        let handle = Self {
            state,
            thread: Some(thread),
        };
        match opened.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => Ok(handle),
            Ok(Err(error)) => Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::unavailable(
                "the capture device did not open in time",
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(Error::failed("capture device worker ended"))
            }
        }
    }

    pub fn set_bitrate(&self, bitrate: u32) {
        self.state.bitrate.store(
            bitrate.clamp(self.state.min_bitrate, self.state.max_bitrate),
            Ordering::Release,
        );
    }

    pub fn force_keyframe(&self) {
        self.state.keyframe.store(true, Ordering::Release);
    }

    pub fn hold(&self, held: bool) {
        self.state.held.store(held, Ordering::Release);
    }

    pub fn drop_every(&self, interval: Option<u32>) {
        self.state
            .drop_every
            .store(interval.unwrap_or(0), Ordering::Release);
    }

    pub fn set_codec(&self, codec: VideoCodec) {
        self.state
            .requested_codec
            .store(codec_to_u8(codec), Ordering::Release);
    }

    pub fn take_codec_failure(&self) -> Option<VideoCodec> {
        match self.state.codec_failure.swap(0, Ordering::AcqRel) {
            1 => Some(VideoCodec::H264),
            2 => Some(VideoCodec::Hevc),
            3 => Some(VideoCodec::Av1),
            _ => None,
        }
    }

    pub fn set_local_sink(&self, sink: Option<LocalSink>) {
        *self.state.local.lock().unwrap_or_else(|e| e.into_inner()) = sink;
    }

    pub fn set_local_preview_enabled(&self, enabled: bool) {
        self.state
            .local_preview_enabled
            .store(enabled, Ordering::Release);
    }

    pub fn take_preview(&self) -> Option<Picture> {
        self.state
            .preview_taken
            .store(micros(self.state.origin).max(1), Ordering::Release);
        self.state
            .preview
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn backend(&self) -> Option<Backend> {
        match self.state.backend.load(Ordering::Acquire) {
            1 => Some(Backend::Hardware),
            2 => Some(Backend::Software),
            _ => None,
        }
    }

    pub fn captured(&self) -> u64 {
        self.state.captured.load(Ordering::Acquire)
    }

    pub fn delivered(&self) -> u64 {
        self.state.delivered.load(Ordering::Acquire)
    }

    pub fn encoded(&self) -> u64 {
        self.state.encoded.load(Ordering::Acquire)
    }

    pub fn finished(&self) -> bool {
        self.state.finished.load(Ordering::Acquire)
    }

    pub fn unplugged(&self) -> bool {
        self.state.unplugged.load(Ordering::Acquire)
    }

    pub fn error(&self) -> Option<String> {
        self.state
            .error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Stops capture and waits up to `timeout` for the thread and hardware device handle to release.
    pub fn stop_for_replacement(mut self, timeout: Duration) -> bool {
        self.shutdown(timeout)
    }

    fn shutdown(&mut self, timeout: Duration) -> bool {
        let Some(thread) = self.thread.take() else {
            return true;
        };
        self.state.stop.store(true, Ordering::Release);
        let deadline = Instant::now() + timeout;
        while !thread.is_finished() {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        thread.join().is_ok()
    }
}

impl Drop for StreamWorker {
    fn drop(&mut self) {
        let _ = self.shutdown(STOP_TIMEOUT);
    }
}

#[cfg(windows)]
fn run_os_device(
    stop: &AtomicBool,
    device_id: &str,
    target: Target,
    opened: &mut dyn FnMut(),
    emit: &mut dyn FnMut(Vec<u8>) -> Result<()>,
) -> Result<()> {
    let device = parse_device_id(device_id)?;
    super::windows::run(stop, Some(device), target, opened, emit)
}

#[cfg(target_os = "linux")]
fn run_os_device(
    stop: &AtomicBool,
    device_id: &str,
    target: Target,
    opened: &mut dyn FnMut(),
    emit: &mut dyn FnMut(Vec<u8>) -> Result<()>,
) -> Result<()> {
    let path = match parse_device_id(device_id)? {
        super::DeviceRef::V4l2(path) => path,
        _ => return Err(Error::invalid("not a Linux camera id")),
    };
    super::linux::run(stop, Some(path), target, opened, emit)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn run_os_device(
    _stop: &AtomicBool,
    _device_id: &str,
    _target: Target,
    _opened: &mut dyn FnMut(),
    _emit: &mut dyn FnMut(Vec<u8>) -> Result<()>,
) -> Result<()> {
    Err(Error::Unsupported("capture device streaming"))
}

fn open_stream_encoder(
    config: Config,
    gop_override: Option<u32>,
) -> Result<Encoder> {
    Encoder::new_with_gop(config, gop_override)
}

fn run_pipeline(
    state: &Arc<State>,
    settings: DeviceStreamSettings,
    start_bitrate: u32,
    driver: impl FnOnce(
        &AtomicBool,
        Target,
        &mut dyn FnMut(),
        &mut dyn FnMut(Vec<u8>) -> Result<()>,
    ) -> Result<()>,
    mut video: impl FnMut(EncodedFrame),
    opened: &mpsc::SyncSender<Result<()>>,
) -> Result<()> {
    let _unthrottled = crate::throttle::Guard::acquire();
    let target = settings.target();
    let width = settings.width as usize;
    let height = settings.height as usize;
    let gop_override = gop_override_for(&settings);
    let mut active_codec = u8_to_codec(state.requested_codec.load(Ordering::Acquire));
    state
        .active_codec
        .store(codec_to_u8(active_codec), Ordering::Release);
    let initial_bitrate = start_bitrate.clamp(state.min_bitrate, state.max_bitrate);
    let make_config = |codec: VideoCodec, bitrate: u32| Config {
        codec,
        width: settings.width,
        height: settings.height,
        fps: settings.fps,
        bitrate,
        max_bytes: h264::MAX_ACCESS_UNIT,
        profile: Profile::Main,
        content: Content::Screen,
    };
    let mut encoder = match open_stream_encoder(make_config(active_codec, initial_bitrate), gop_override) {
        Ok(encoder) => encoder,
        Err(_) if active_codec != VideoCodec::H264 => {
            state
                .codec_failure
                .store(codec_to_u8(active_codec) + 1, Ordering::Release);
            active_codec = VideoCodec::H264;
            state
                .requested_codec
                .store(codec_to_u8(VideoCodec::H264), Ordering::Release);
            state
                .active_codec
                .store(codec_to_u8(VideoCodec::H264), Ordering::Release);
            open_stream_encoder(make_config(VideoCodec::H264, initial_bitrate), gop_override)?
        }
        Err(error) => return Err(error),
    };
    let mut yuv = vec![0u8; width * height * 3 / 2];
    let mut last_out: Option<Duration> = None;
    let mut last_preview_at: Option<Instant> = None;
    let mut drop_counter = 0u32;

    driver(
        &state.stop,
        target,
        &mut || {
            let _ = opened.try_send(Ok(()));
        },
        &mut |rgba| {
            if state.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if rgba.len() != width * height * 4 {
                return Err(Error::failed(format!(
                    "capture device did not provide a {width}x{height} picture"
                )));
            }
            state.captured.fetch_add(1, Ordering::AcqRel);
            state.delivered.fetch_add(1, Ordering::AcqRel);

            // Keep a downscaled preview thumbnail ready for initial upload and whenever polled.
            let now_us = micros(state.origin);
            let taken = state.preview_taken.load(Ordering::Acquire);
            let preview_needed = last_preview_at.is_none()
                || (taken != 0
                    && now_us.saturating_sub(taken) <= PREVIEW_ACTIVE.as_micros() as u64
                    && last_preview_at
                        .is_none_or(|at| at.elapsed() >= PREVIEW_INTERVAL));
            if preview_needed
                && let Ok(thumb) = downscale_rgba(
                    Raw {
                        width,
                        height,
                        stride: width * 4,
                        order: PixelOrder::Rgba,
                        data: &rgba,
                    },
                    PREVIEW_MAX_WIDTH,
                    PREVIEW_MAX_HEIGHT,
                )
            {
                *state.preview.lock().unwrap_or_else(|e| e.into_inner()) = Some(thumb);
                last_preview_at = Some(Instant::now());
            }

            // Deliver local preview frames to the streamer's own tile when visible.
            if state.local_preview_enabled.load(Ordering::Acquire) {
                let sink = state.local.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(sink) = sink
                    && let Some(picture) = Picture::rgba(settings.width, settings.height, rgba.clone())
                {
                    sink(picture);
                }
            }

            if state.held.load(Ordering::Acquire) {
                return Ok(());
            }
            let drop_every = state.drop_every.load(Ordering::Acquire);
            if drop_every > 0 {
                drop_counter = drop_counter.wrapping_add(1);
                if drop_counter.is_multiple_of(drop_every) {
                    return Ok(());
                }
            }

            let wanted_codec = u8_to_codec(state.requested_codec.load(Ordering::Acquire));
            if wanted_codec != active_codec {
                let rate = state.bitrate.load(Ordering::Acquire).max(state.min_bitrate);
                match open_stream_encoder(make_config(wanted_codec, rate), gop_override) {
                    Ok(switched) => {
                        encoder = switched;
                        active_codec = wanted_codec;
                        state
                            .active_codec
                            .store(codec_to_u8(active_codec), Ordering::Release);
                        state.keyframe.store(true, Ordering::Release);
                    }
                    Err(_) if wanted_codec != VideoCodec::H264 => {
                        state
                            .codec_failure
                            .store(codec_to_u8(wanted_codec) + 1, Ordering::Release);
                        state
                            .requested_codec
                            .store(codec_to_u8(VideoCodec::H264), Ordering::Release);
                    }
                    Err(_) => {}
                }
            }

            let chroma = encoder.chroma();
            to_yuv420(
                Raw {
                    width,
                    height,
                    stride: width * 4,
                    order: PixelOrder::Rgba,
                    data: &rgba,
                },
                width,
                height,
                chroma,
                &mut yuv,
            )?;

            let rate = state.bitrate.load(Ordering::Acquire);
            if rate != 0 {
                let _ = encoder.set_bitrate(rate);
            }
            let force = state.keyframe.swap(false, Ordering::AcqRel);
            let captured_at = state.origin.elapsed();
            let output = match encoder.encode_at(&yuv, chroma, force, captured_at) {
                Ok(output) => output,
                Err(_) if active_codec != VideoCodec::H264 => {
                    state
                        .codec_failure
                        .store(codec_to_u8(active_codec) + 1, Ordering::Release);
                    active_codec = VideoCodec::H264;
                    state
                        .requested_codec
                        .store(codec_to_u8(VideoCodec::H264), Ordering::Release);
                    state
                        .active_codec
                        .store(codec_to_u8(VideoCodec::H264), Ordering::Release);
                    let rate = state.bitrate.load(Ordering::Acquire).max(state.min_bitrate);
                    encoder = open_stream_encoder(make_config(VideoCodec::H264, rate), gop_override)?;
                    let chroma = encoder.chroma();
                    to_yuv420(
                        Raw {
                            width,
                            height,
                            stride: width * 4,
                            order: PixelOrder::Rgba,
                            data: &rgba,
                        },
                        width,
                        height,
                        chroma,
                        &mut yuv,
                    )?;
                    encoder.encode_at(&yuv, chroma, true, captured_at)?
                }
                Err(error) => return Err(error),
            };
            state.backend.store(
                match encoder.backend() {
                    Backend::Hardware => 1,
                    Backend::Software => 2,
                },
                Ordering::Release,
            );
            let mut got_keyframe = false;
            if let Some(out) = output {
                got_keyframe |= out.keyframe;
                state.encoded.fetch_add(1, Ordering::AcqRel);
                video(EncodedFrame {
                    timestamp: rtp_ticks(out_time(out.at, &mut last_out)),
                    keyframe: out.keyframe,
                    data: out.data,
                    codec: encoder.codec(),
                });
            }
            while let Some(out) = encoder.take_pending_output()? {
                got_keyframe |= out.keyframe;
                state.encoded.fetch_add(1, Ordering::AcqRel);
                video(EncodedFrame {
                    timestamp: rtp_ticks(out_time(out.at, &mut last_out)),
                    keyframe: out.keyframe,
                    data: out.data,
                    codec: encoder.codec(),
                });
            }
            if force && !got_keyframe {
                state.keyframe.store(true, Ordering::Release);
            }
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::format::{Mode, PixelFormat, select_mode};
    use crate::screen::{BITRATE_HIGH, BITRATE_STANDARD};

    #[test]
    fn device_stream_settings_follow_official_presets_and_reject_source_resolution() {
        // Source resolution is not offered on the Devices tab (742527.js `tv`).
        assert!(DeviceStreamSettings::new("mf:card".into(), Resolution::Source, 30).is_none());
        assert!(DeviceStreamSettings::new(String::new(), Resolution::P720, 30).is_none());

        let s720 = DeviceStreamSettings::new("mf:card".into(), Resolution::P720, 30).unwrap();
        assert_eq!((s720.width, s720.height, s720.fps), (1280, 720, 30));
        assert_eq!(s720.bitrate, BITRATE_STANDARD);
        assert_eq!(s720.max_resolution, Some((1280, 720)));

        let s1080 = DeviceStreamSettings::new("mf:card".into(), Resolution::P1080, 60).unwrap();
        assert_eq!((s1080.width, s1080.height, s1080.fps), (1920, 1080, 60));
        assert_eq!(s1080.bitrate, BITRATE_HIGH);
        assert_eq!(s1080.max_resolution, Some((1920, 1080)));

        let s1440 = DeviceStreamSettings::new("mf:card".into(), Resolution::P1440, 30).unwrap();
        assert_eq!((s1440.width, s1440.height, s1440.fps), (2560, 1440, 30));
        assert_eq!(s1440.bitrate, BITRATE_HIGH);

        let s480 = DeviceStreamSettings::new("mf:card".into(), Resolution::P480, 30).unwrap();
        assert_eq!((s480.width, s480.height, s480.fps), (640, 480, 30));
        assert_eq!(s480.bitrate, BITRATE_STANDARD);

        // Capture card native mode selection picks the closest resolution and frame rate to the target.
        let card_modes = [
            Mode { width: 1280, height: 720, fps: Some(60.0), format: PixelFormat::Yuy2 },
            Mode { width: 1920, height: 1080, fps: Some(30.0), format: PixelFormat::Nv12 },
            Mode { width: 1920, height: 1080, fps: Some(60.0), format: PixelFormat::Mjpeg },
        ];
        assert_eq!(select_mode(&card_modes, s1080.target()), Some(2));
        assert_eq!(select_mode(&card_modes, s720.target()), Some(0));
    }

    #[test]
    fn fake_device_worker_encodes_frames_delivers_previews_and_stops_cleanly() {
        let settings = DeviceStreamSettings::new("mf:fake".into(), Resolution::P480, 30).unwrap();
        let (tx, rx) = mpsc::channel();
        let local_frames = Arc::new(AtomicU64::new(0));
        let local_count = local_frames.clone();

        let worker = StreamWorker::start_with_source(
            settings,
            BITRATE_STANDARD,
            |stop, target, opened, emit| {
                opened();
                let mut tick = 0u8;
                while !stop.load(Ordering::Acquire) {
                    let mut rgba = vec![tick; target.width * target.height * 4];
                    for pixel in rgba.chunks_exact_mut(4).take(target.width) {
                        pixel[3] = 255;
                    }
                    emit(rgba)?;
                    tick = tick.wrapping_add(17);
                    std::thread::sleep(Duration::from_millis(15));
                }
                Ok(())
            },
            move |frame| {
                let _ = tx.send(frame);
            },
        )
        .expect("fake device stream started");

        worker.set_local_sink(Some(Arc::new(move |picture| {
            assert_eq!((picture.width, picture.height), (640, 480));
            local_count.fetch_add(1, Ordering::Relaxed);
        })));

        let first = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("first encoded frame");
        assert!(first.keyframe, "first stream frame must be a keyframe");
        assert!(!first.data.is_empty());

        let second = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("second encoded frame");
        assert!(second.timestamp > first.timestamp);

        let thumb = worker.take_preview().expect("preview thumbnail captured");
        assert!(thumb.width <= PREVIEW_MAX_WIDTH && thumb.height <= PREVIEW_MAX_HEIGHT);
        assert!(local_frames.load(Ordering::Relaxed) >= 1);
        assert!(!worker.finished());
        assert!(!worker.unplugged());

        assert!(worker.stop_for_replacement(Duration::from_secs(2)));
    }

    #[test]
    fn fake_device_unplug_mid_stream_marks_unplugged_without_hanging() {
        let settings = DeviceStreamSettings::new("mf:fake".into(), Resolution::P480, 30).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = StreamWorker::start_with_source(
            settings,
            BITRATE_STANDARD,
            |_stop, target, opened, emit| {
                opened();
                let rgba = vec![128u8; target.width * target.height * 4];
                emit(rgba)?;
                Err(Error::unavailable(NOT_FOUND))
            },
            move |frame| {
                let _ = tx.send(frame);
            },
        )
        .expect("fake device opened before unplug");

        let _ = rx.recv_timeout(Duration::from_secs(5)).expect("one frame");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !worker.finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.finished(), "worker ended cleanly on unplug");
        assert!(worker.unplugged(), "NOT_FOUND error flagged as unplugged");
        assert_eq!(worker.error().as_deref(), Some(NOT_FOUND));
        assert!(worker.stop_for_replacement(Duration::from_secs(2)));
    }
}
