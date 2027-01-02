//! macOS CoreAudio output via Default Output AudioUnit.
//!
//! The Default Output AudioUnit is the simplest path to "play sound out of
//! the user's speakers". It tracks the user's selected output device
//! automatically (System Settings → Sound → Output) without us having to
//! enumerate devices. For v1 of Dub that's exactly what we want; per-device
//! selection lands when we add the audio settings UI (M11+).
//!
//! Latency: macOS lets us request a device buffer size via
//! `kAudioDevicePropertyBufferFrameSize`. The PRD targets <8 ms one-way; a
//! 256-frame buffer at 48 kHz gives ~5.3 ms, 128 gives ~2.7 ms. The device
//! always clamps to its min/max, and we read back the actual value.

use std::ffi::c_void;
use std::mem;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use coreaudio::audio_unit::audio_format::LinearPcmFlags;
use coreaudio::audio_unit::macos_helpers::{
    audio_unit_from_device_id_uninitialized, get_audio_device_ids_for_scope,
    get_audio_device_supports_scope, get_default_device_id, get_device_id_from_name,
    get_device_name, get_device_transport_type, set_device_sample_rate,
};
use coreaudio::audio_unit::render_callback::{self, data};
use coreaudio::audio_unit::stream_format::StreamFormat;
use coreaudio::audio_unit::{AudioUnit, Element, IOType, SampleFormat, Scope};
use objc2_audio_toolbox::{
    kAudioOutputUnitProperty_ChannelMap, kAudioOutputUnitProperty_CurrentDevice,
    kAudioUnitProperty_StreamFormat, AudioUnit as RawAudioUnit, AudioUnitSetProperty,
};
use objc2_core_audio::{
    kAudioDevicePropertyBufferFrameSize, kAudioDevicePropertyBufferFrameSizeRange,
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyLatency,
    kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertySafetyOffset,
    kAudioDevicePropertyStreamConfiguration, kAudioDevicePropertyStreams,
    kAudioHardwarePropertyTranslateUIDToDevice, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyElementWildcard, kAudioObjectPropertyManufacturer,
    kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyScopeInput,
    kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject, kAudioStreamPropertyLatency,
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectSetPropertyData,
};
use objc2_core_audio_types::{
    AudioBufferList, AudioTimeStamp, AudioTimeStampFlags, AudioValueRange,
};
use objc2_core_foundation::{CFRetained, CFString};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapRb};

use dub_engine::{DeckSharedState, Engine, RealtimeContext};

#[cfg(test)]
use crate::devices::DeviceCategory;
use crate::devices::{
    classify, classify_output, is_performance_interface, AudioDevice, DeviceRegistry, TransportKind,
};
use crate::{sl1, AudioError, DeviceInfo};

/// Start an `AudioUnit`, retrying briefly on a transient start failure.
///
/// Some interfaces — notably the Rane SL3 — intermittently fail the
/// initial `AudioOutputUnitStart` with a HAL "server failed to start"
/// error (OSStatus `0x73746F70`, ASCII "stop") when the device's IO
/// server is still settling after a previous start/stop cycle. A short
/// bounded retry recovers that common transient case instead of
/// hard-failing the whole session. A genuinely wedged device still
/// surfaces the error once the attempts are exhausted — the operator
/// then has to power-cycle the interface or restart `coreaudiod`.
///
/// This is the off-RT setup path (called from `start_with_options`
/// before any render callback runs), so the blocking back-off sleeps are
/// fine. Each retry first issues a best-effort `stop()` so a half-started
/// IO context is reset before the next `start()`.
fn start_audio_unit_with_retry(au: &mut AudioUnit, label: &str) -> Result<(), AudioError> {
    const ATTEMPTS: usize = 5;
    const BACKOFF: std::time::Duration = std::time::Duration::from_millis(150);
    let mut attempt = 0;
    loop {
        attempt += 1;
        match au.start() {
            Ok(()) => return Ok(()),
            Err(_) if attempt < ATTEMPTS => {
                let _ = au.stop();
                std::thread::sleep(BACKOFF);
            }
            Err(e) => {
                return Err(AudioError::Device(format!(
                    "audio_unit.start ({label}): {e} (after {ATTEMPTS} attempts — the \
                     interface refused to start; power-cycle it or restart coreaudiod)"
                )));
            }
        }
    }
}

// =============================================================
// Coherent publish-clock for the engine.
//
// The CoreAudio render callback receives `mHostTime` (mach-
// absolute ticks at which the buffer's first frame will leave
// the DAC) on every invocation. The engine's publish-side
// extrapolator (PRD §2.2.6) expects timestamps in its own
// `host_time_ns` domain (`mach_continuous_time`-based on macOS,
// identical to `mach_absolute_time` while awake). This helper
// converts mach ticks → engine ns; the offset is captured once
// at device open so the audio thread does the conversion in a
// few wait-free ALU ops with no syscall and no allocation. See
// the rationale on `dub_engine::Engine::set_block_output_host_ns`.
// =============================================================

#[repr(C)]
#[derive(Default)]
struct MachTimebaseInfo {
    numer: u32,
    denom: u32,
}

extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
}

/// Coerce the engine's `f32` sample rate into a positive Hz
/// integer for the `engine_ns_per_block` arithmetic above.
/// The engine constrains SR to standard audio rates
/// (44.1k, 48k, 88.2k, 96k …) at construction time, so the
/// cast can't truncate meaningful precision; the `max(1.0)`
/// guards against accidental zero / NaN / negative inputs
/// from a malformed `Engine`.
#[inline]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn engine_sr_to_hz_u64(engine_sr: f32) -> u64 {
    let clamped = engine_sr.max(1.0);
    u64::from(clamped as u32)
}

#[derive(Clone, Copy)]
struct MachToEngineMapping {
    timebase_numer: u64,
    timebase_denom: u64,
    offset_ns: i64,
}

impl MachToEngineMapping {
    /// Sample `mach_absolute_time` and the engine clock around
    /// a tight bracket so the captured offset is accurate to
    /// within the FFI call cost (~hundreds of ns). One-time
    /// cost at device open; afterwards the conversion is pure
    /// arithmetic.
    fn capture() -> Self {
        let mut info = MachTimebaseInfo::default();
        // Documented as deterministic per OS install; the
        // return code is `KERN_SUCCESS == 0` in practice.
        let _ = unsafe { mach_timebase_info(&raw mut info) };
        let timebase_numer = u64::from(info.numer.max(1));
        let timebase_denom = u64::from(info.denom.max(1));

        let before_ticks = unsafe { mach_absolute_time() };
        let engine_ns = DeckSharedState::host_time_now_ns();
        let after_ticks = unsafe { mach_absolute_time() };
        let mid_ticks = before_ticks + (after_ticks - before_ticks) / 2;
        let mid_ns = mid_ticks
            .saturating_mul(timebase_numer)
            .checked_div(timebase_denom)
            .unwrap_or(0);
        let offset_ns = i64::try_from(engine_ns)
            .unwrap_or(i64::MAX)
            .wrapping_sub(i64::try_from(mid_ns).unwrap_or(i64::MAX));

        Self {
            timebase_numer,
            timebase_denom,
            offset_ns,
        }
    }

    /// Convert a mach-absolute tick value (e.g.
    /// `AudioTimeStamp.mHostTime`) into the engine's
    /// `host_time_ns` domain. Saturates non-negative.
    #[inline]
    fn engine_ns_from_mach_ticks(&self, ticks: u64) -> u64 {
        let ns = ticks
            .saturating_mul(self.timebase_numer)
            .checked_div(self.timebase_denom)
            .unwrap_or(0);
        let signed = i64::try_from(ns)
            .unwrap_or(i64::MAX)
            .wrapping_add(self.offset_ns);
        if signed > 0 {
            #[allow(clippy::cast_sign_loss)]
            {
                signed as u64
            }
        } else {
            0
        }
    }
}

/// Information about a device's allowed buffer-frame-size range.
#[derive(Debug, Clone, Copy)]
pub struct BufferFrameRange {
    /// Smallest buffer the device permits (frames).
    pub min: u32,
    /// Largest buffer the device permits (frames).
    pub max: u32,
}

/// Query the system's current default output device for its sample rate,
/// channel count, current buffer-frame size, and allowed buffer range,
/// without committing to playback.
///
/// Use this to size the [`Engine`] correctly before calling
/// [`AudioOutput::start`], and to inform the user of latency tradeoffs.
///
/// # Errors
///
/// Returns [`AudioError::Device`] if the audio unit cannot be opened or
/// any property cannot be queried.
pub fn query_default_output() -> Result<DeviceInfo, AudioError> {
    let audio_unit = AudioUnit::new(IOType::DefaultOutput)?;
    let sample_rate_f64 = audio_unit.sample_rate()?;
    let device_id = device_id_from_audio_unit(&audio_unit)?;
    let buffer_frames = get_buffer_frame_size(device_id)?;
    let range = get_buffer_frame_size_range(device_id)?;
    let device_name =
        get_device_name(device_id).unwrap_or_else(|_| format!("<device {device_id}>"));
    // M5.5.2: surface the real physical channel count so the CLI's
    // known-device table can pick deck-routing offsets correctly. SL3
    // is 6 outs; built-in MacBook is 2; Traktor Audio 6 is 4 (or 6
    // depending on driver mode). Falls back to 2 if the HAL doesn't
    // answer, matching the pre-M5.5.2 behaviour.
    let channels = device_channel_count(device_id, kAudioObjectPropertyScopeOutput).unwrap_or(2);

    Ok(DeviceInfo {
        device_name,
        #[allow(clippy::cast_possible_truncation)]
        sample_rate: sample_rate_f64 as f32,
        channels,
        buffer_frames,
        buffer_frame_range: range,
    })
}

/// Per-term CoreAudio output-latency breakdown for one output device.
///
/// `None` for a term means the device does not publish that HAL property —
/// distinct from a published zero. `buffer_frames` is already reflected in
/// the engine's `mHostTime`-paired playhead (M11d.6), so only the
/// safety-offset / device / stream terms are candidates for output latency
/// left *uncompensated* beyond the buffer.
#[derive(Debug, Clone)]
pub struct OutputLatency {
    /// Resolved CoreAudio device name.
    pub device_name: String,
    /// Nominal sample rate, Hz.
    pub sample_rate: f32,
    /// Current device buffer size, frames per render callback.
    pub buffer_frames: u32,
    /// `kAudioDevicePropertySafetyOffset` (output scope), frames.
    pub safety_offset_frames: Option<u32>,
    /// `kAudioDevicePropertyLatency` (output scope), frames.
    pub device_latency_frames: Option<u32>,
    /// `kAudioStreamPropertyLatency` on the first output stream, frames.
    pub stream_latency_frames: Option<u32>,
}

impl OutputLatency {
    /// Total observable one-way output latency in frames: buffer plus every
    /// published term (unpublished terms contribute 0).
    #[must_use]
    pub fn total_frames(&self) -> u32 {
        self.buffer_frames
            + self.safety_offset_frames.unwrap_or(0)
            + self.device_latency_frames.unwrap_or(0)
            + self.stream_latency_frames.unwrap_or(0)
    }

    /// Latency beyond the buffer (safety offset + device + stream), in frames.
    /// This is what would be uncompensated *if* CoreAudio's output `mHostTime`
    /// did not already fold these terms into the presentation time.
    /// Unpublished terms contribute 0.
    #[must_use]
    pub fn beyond_buffer_frames(&self) -> u32 {
        self.safety_offset_frames.unwrap_or(0)
            + self.device_latency_frames.unwrap_or(0)
            + self.stream_latency_frames.unwrap_or(0)
    }

    /// Convert a frame count to milliseconds at this device's sample rate.
    #[must_use]
    pub fn ms(&self, frames: u32) -> f64 {
        f64::from(frames) / f64::from(self.sample_rate) * 1000.0
    }
}

/// Resolve an output device id: `Some(name)` matches by name (exact, then
/// case-insensitive substring, output-scope only); `None` is the system
/// default output.
fn resolve_output_device(device: Option<&str>) -> Result<AudioObjectID, AudioError> {
    if let Some(query) = device {
        lookup_output_device_id_by_name(query)
            .ok_or_else(|| AudioError::Device(format!("no output device matching '{query}'")))
    } else {
        let audio_unit = AudioUnit::new(IOType::DefaultOutput)?;
        device_id_from_audio_unit(&audio_unit)
    }
}

/// Query the full CoreAudio output-latency breakdown for an output device.
///
/// `device` selects by name (as the CLI's `--device` does); `None` uses the
/// system default output. Off-RT — synchronous HAL property reads, so never
/// call it from the audio thread. Diagnostic only: the engine does **not**
/// subtract these terms (M11d.6 pairs the playhead with CoreAudio's output
/// `mHostTime`, which already accounts for the buffer); see [`AudioOutput`].
///
/// # Errors
///
/// Returns [`AudioError::Device`] if the named device is not found, or the
/// device's sample rate / buffer size cannot be read.
pub fn query_output_latency(device: Option<&str>) -> Result<OutputLatency, AudioError> {
    let id = match resolve_output_device(device) {
        Err(_) if device.is_some_and(names_sl1) => return Ok(sl1_output_latency()),
        found => found?,
    };
    let device_name = get_device_name(id).unwrap_or_else(|_| format!("<device {id}>"));
    #[allow(clippy::cast_possible_truncation)]
    let sample_rate = get_device_nominal_sample_rate(id)? as f32;
    let buffer_frames = get_buffer_frame_size(id)?;
    let safety_offset_frames = read_u32_property(
        id,
        kAudioDevicePropertySafetyOffset,
        kAudioObjectPropertyScopeOutput,
    );
    let device_latency_frames = read_u32_property(
        id,
        kAudioDevicePropertyLatency,
        kAudioObjectPropertyScopeOutput,
    );
    let stream_latency_frames = first_output_stream(id).and_then(|stream| {
        read_u32_property(
            stream,
            kAudioStreamPropertyLatency,
            kAudioObjectPropertyScopeGlobal,
        )
    });
    Ok(OutputLatency {
        device_name,
        sample_rate,
        buffer_frames,
        safety_offset_frames,
        device_latency_frames,
        stream_latency_frames,
    })
}

fn sl1_output_latency() -> OutputLatency {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a few hundred
    let ahead = (sl1::output_latency_secs() * f64::from(sl1::SAMPLE_RATE)).round() as u32;
    OutputLatency {
        device_name: sl1::NAME.to_owned(),
        sample_rate: sl1::SAMPLE_RATE,
        buffer_frames: sl1::BUFFER_FRAMES,
        safety_offset_frames: Some(ahead.saturating_sub(sl1::BUFFER_FRAMES)),
        device_latency_frames: None,
        stream_latency_frames: None,
    }
}

/// The one sample rate a device can be run at, for one that leaves no
/// choice: an engine that is to play on it is built at this. `None` for
/// every CoreAudio device; they are switched to the engine's.
#[must_use]
pub fn only_sample_rate(device_uid: &str) -> Option<f32> {
    sl1::is_uid(device_uid).then_some(sl1::SAMPLE_RATE)
}

/// Read a `u32` HAL property, returning `None` when the device does not
/// publish it (so callers can tell "unsupported" from a true zero).
fn read_u32_property(object: AudioObjectID, selector: u32, scope: u32) -> Option<u32> {
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut value: u32 = 0;
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<u32>() as u32;
    // SAFETY: `address` and `size` are stack-resident for the call; `out_data`
    // points at a `u32` we own; null/0 qualifier is valid for scalar selectors.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    (status == 0).then_some(value)
}

/// The first output stream id of a device. `kAudioStreamPropertyLatency`
/// lives on the stream object, not the device, so the latency query needs
/// this hop. `None` if the device exposes no output streams.
fn first_output_stream(device: AudioObjectID) -> Option<AudioObjectID> {
    let address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreams,
        mScope: kAudioObjectPropertyScopeOutput,
        mElement: kAudioObjectPropertyElementMain,
    };
    // SAFETY: `address` is stack-resident; `size` is an out-param the call
    // fills with the byte length of the stream-id array.
    let mut size: u32 = 0;
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
        )
    };
    if status != 0 || (size as usize) < mem::size_of::<AudioObjectID>() {
        return None;
    }
    let count = size as usize / mem::size_of::<AudioObjectID>();
    let mut streams = vec![0 as AudioObjectID; count];
    #[allow(clippy::cast_possible_truncation)]
    let mut data_size: u32 = (count * mem::size_of::<AudioObjectID>()) as u32;
    // SAFETY: `streams` owns `count` contiguous `AudioObjectID`s; `data_size`
    // matches its byte length; qualifier null/0 is valid.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut data_size),
            NonNull::new(streams.as_mut_ptr())?.cast::<c_void>(),
        )
    };
    if status != 0 {
        return None;
    }
    streams.first().copied()
}

/// A live audio output: drives the engine's render method from CoreAudio's
/// real-time thread until dropped.
///
/// The engine is owned exclusively by the render callback for the lifetime
/// of this `AudioOutput`. There's no cross-thread access. To control
/// playback while it's running, send commands via a lock-free channel
/// (TBD; lands with M2 transport).
pub struct AudioOutput {
    unit: OutputUnit,
    callback_count: Arc<AtomicU64>,
    /// See [`AudioOutput::lost_frames`].
    lost_frames: Arc<AtomicU64>,
    sample_rate: f32,
    buffer_frames: u32,
    /// Number of output channels currently open on the AU. 2 for the
    /// legacy stereo path (`start` / `start_with_buffer_size`), N for
    /// the M5.5.2 multi-channel path (`start_with_options`).
    channels: u32,
    /// CoreAudio device name (e.g. `"SL 3"`). Empty for the legacy
    /// stereo path that didn't track this; populated from
    /// [`OutputOptions`] / [`query_default_output`] in the multi-channel
    /// path so the CLI can echo the routing it chose.
    device_name: String,
    /// Where the engine comes back to when the unit is closed. Only on
    /// the multi-channel path; see [`AudioOutput::into_engine`].
    engine_back: Option<mpsc::Receiver<Box<Engine>>>,
}

/// What an [`AudioOutput`] plays on.
enum OutputUnit {
    CoreAudio(AudioUnit),
    /// `None` once stopped.
    Sl1(Option<sl1::Voice>),
}

impl OutputUnit {
    fn stop(&mut self) -> Result<(), AudioError> {
        match self {
            Self::CoreAudio(unit) => unit.stop()?,
            Self::Sl1(voice) => drop(voice.take()),
        }
        Ok(())
    }
}

/// The engine while a render callback has it. The callback is freed with
/// its AudioUnit, on the thread that closes it, and nothing else can reach
/// inside: dropping this is how the engine gets out again.
struct EngineOnLoan {
    engine: Option<Box<Engine>>,
    home: mpsc::Sender<Box<Engine>>,
}

impl Drop for EngineOnLoan {
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            // Nobody waiting for it: it is dropped here, as it always was.
            let _ = self.home.send(engine);
        }
    }
}

/// Why [`AudioOutput::restart`] did not start, with the engine to try
/// again with. `None` only if CoreAudio kept the callback it refused.
pub type RestartError = (AudioError, Option<Box<Engine>>);

/// Options for opening an [`AudioOutput`] in multi-channel mode.
///
/// Mirrors [`InputOptions`]: the M5.2 input-side struct. Defaults are
/// chosen so that `start_with_options` with `OutputOptions::default()`
/// behaves like `start`: stereo, the macOS default output device,
/// device's current SR and buffer size.
///
/// **Per-device output selection (added with the device classifier).**
/// Setting [`OutputOptions::device_uid`] opens that specific device
/// instead of the macOS default output, so the app can drive the
/// SL3 (or any DJ interface) for Performance mode and the built-in
/// speakers for Prep mode without asking the user to flip the
/// default in Audio MIDI Setup. `None` keeps the historical
/// default-output behaviour.
#[derive(Debug, Clone)]
pub struct OutputOptions {
    /// Number of physical output channels to open the AU with. 2 for
    /// stereo / internal mixer; 4 for the canonical external-mixer
    /// 2-deck topology; 6 for an SL3 / Audio 6 (so we can route deck
    /// audio to its physical pair *plus* leave aux ch 1+2 untouched).
    pub channels: u32,
    /// Optional buffer size override (frames per render callback).
    /// `None` keeps the device's current setting, and so does a device that
    /// refuses; [`AudioOutput::buffer_frames`] is what it came to.
    pub buffer_frames: Option<u32>,
    /// The largest buffer to put up with: a device set to more is asked for
    /// this, one set to less is left alone.
    pub at_most_frames: Option<u32>,
    /// Optional sample rate override. `None` uses the engine's SR
    /// (matches the legacy path's behaviour).
    pub sample_rate: Option<f32>,
    /// Optional channel-map override (CoreAudio
    /// `kAudioOutputUnitProperty_ChannelMap`). One entry per logical
    /// AU output channel; the i32 names the physical hardware
    /// channel, or -1 for "unmapped". `None` is identity (logical
    /// channel N → physical channel N), which is what the user wants
    /// for SL3 / Audio 6 since those devices already expose their
    /// physical channels in order.
    pub channel_map: Option<Vec<i32>>,
    /// Open this specific output device instead of the macOS default.
    /// The string is a CoreAudio device UID
    /// (`kAudioDevicePropertyDeviceUID`) — stable across reconnects,
    /// preferred over name because two SL3s share a name but never
    /// a UID. `None` keeps the legacy "system default output"
    /// behaviour. Falls back to substring name match if UID
    /// translation fails (older drivers occasionally lose UID
    /// stability across reboots).
    pub device_uid: Option<String>,
    /// Fallback when `device_uid` is `None` or UID translation
    /// returns no device: open the first output-capable device whose
    /// name contains this substring (case-insensitive). `None` falls
    /// back to the macOS default-output AudioUnit.
    pub device_name: Option<String>,
}

impl Default for OutputOptions {
    fn default() -> Self {
        Self {
            channels: 2,
            buffer_frames: None,
            at_most_frames: None,
            sample_rate: None,
            channel_map: None,
            device_uid: None,
            device_name: None,
        }
    }
}

impl AudioOutput {
    /// Open the default output device with the device's current buffer size,
    /// configure it for interleaved f32 stereo at the engine's sample rate,
    /// install a render callback, and start playback.
    ///
    /// Convenience for callers who don't care about buffer size. Equivalent
    /// to `start_with_buffer_size(engine, None)`.
    ///
    /// # Errors
    ///
    /// See [`AudioOutput::start_with_buffer_size`].
    pub fn start(engine: Engine) -> Result<Self, AudioError> {
        Self::start_with_buffer_size(engine, None)
    }

    /// Open the default output, optionally request a specific buffer size,
    /// and start playback.
    ///
    /// `requested_buffer_frames`:
    ///
    /// - `None`: leave the device at its current buffer size.
    /// - `Some(n)`: ask the device to use `n` frames. The device clamps to
    ///   its own min/max range; check [`AudioOutput::buffer_frames`] for
    ///   the value that was actually applied.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError`] if the device cannot be opened, the stream
    /// format cannot be set, the buffer size cannot be applied, or the
    /// callback cannot be installed.
    pub fn start_with_buffer_size(
        engine: Engine,
        requested_buffer_frames: Option<u32>,
    ) -> Result<Self, AudioError> {
        let mut audio_unit = AudioUnit::new(IOType::DefaultOutput)?;
        let device_id = device_id_from_audio_unit(&audio_unit)?;
        let engine_sr = engine.sample_rate();

        // SR alignment — same gauntlet as M5.2 input. CoreAudio HAL's
        // DefaultOutput AudioUnit, when its stream-format SR differs
        // from the device's nominal SR, sometimes inserts an internal
        // converter and sometimes plays the engine's bytes literally
        // at the device clock — driver-dependent and silent either
        // way. The reliable path is to force the device to the engine
        // SR so no conversion is needed. If the device can't honor
        // it, fail loudly rather than ship audible drift.
        //
        // No-op when the caller built the engine at the device's
        // current SR (`dub play --realtime` does this), so existing
        // realtime workflows are unaffected.
        let device_sr = get_device_nominal_sample_rate(device_id)?;
        if (f64::from(engine_sr) - device_sr).abs() > 0.5 {
            set_device_sample_rate(device_id, f64::from(engine_sr)).map_err(|e| {
                AudioError::Device(format!(
                    "output device refused engine SR {engine_sr} Hz \
                     (was {device_sr} Hz): {e:?} — check Audio MIDI Setup \
                     for supported rates",
                ))
            })?;
        }

        // Force interleaved f32 stereo at the engine's sample rate.
        // After the alignment above, this matches the device clock —
        // CoreAudio doesn't insert an SRC.
        let format = StreamFormat {
            sample_rate: f64::from(engine_sr),
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels: 2,
        };
        audio_unit.set_stream_format(format, Scope::Input, Element::Output)?;

        // Apply requested buffer size *before* installing the callback so
        // the first callback already runs at the new size. The device may
        // clamp; we read back the actual value.
        if let Some(frames) = requested_buffer_frames {
            set_buffer_frame_size(device_id, frames)?;
        }
        let buffer_frames = get_buffer_frame_size(device_id)?;

        let callback_count = Arc::new(AtomicU64::new(0));
        let cb_count = callback_count.clone();
        let lost_frames = Arc::new(AtomicU64::new(0));
        let lost = lost_frames.clone();
        let mut clock = StreamClock::default();

        let mut engine = engine;
        let mut rt = RealtimeContext::new();

        // Round 17 — capture the mach↔engine clock mapping
        // BEFORE installing the callback so the very first
        // render block already publishes a coherent
        // `(position, output_host_ns)` pair. The engine SR
        // matters here: the publish refers to the playhead
        // **at end of block**, which is `num_frames /
        // engine_sr` seconds after the buffer's first frame.
        let mach_mapping = MachToEngineMapping::capture();
        let engine_sr_hz = engine_sr_to_hz_u64(engine_sr);

        audio_unit.set_render_callback(
            move |args: render_callback::Args<data::Interleaved<f32>>| {
                // RT thread. No allocation, no locks, no syscalls.
                //
                // Round 17 — pin the publish-host time for this
                // block to the CoreAudio-reported output time so
                // the FFI extrapolator can compute the playhead
                // without inheriting render-thread CPU jitter.
                // `mHostTime` is the mach-absolute tick at which
                // the buffer's **first** frame plays; add the
                // block duration to land on the last-frame
                // moment that `publish_position_secs` will
                // record. `set_block_output_host_ns` is a pair
                // of relaxed atomic stores — RT-safe.
                let buffer_start_engine_ns =
                    mach_mapping.engine_ns_from_mach_ticks(args.time_stamp.mHostTime);
                let block_duration_ns =
                    (args.num_frames as u64).saturating_mul(1_000_000_000) / engine_sr_hz;
                let buffer_end_engine_ns = buffer_start_engine_ns.saturating_add(block_duration_ns);
                engine.set_block_output_host_ns(buffer_end_engine_ns);

                // engine.render is verified alloc-free by tests; the
                // AtomicU64::fetch_add is wait-free.
                engine.render(&mut rt, args.data.buffer);
                cb_count.fetch_add(1, Ordering::Relaxed);
                lost.fetch_add(
                    clock.missed(&args.time_stamp, args.num_frames),
                    Ordering::Relaxed,
                );
                Ok(())
            },
        )?;

        audio_unit.start()?;

        Ok(Self {
            unit: OutputUnit::CoreAudio(audio_unit),
            callback_count,
            lost_frames,
            sample_rate: engine_sr,
            buffer_frames,
            channels: 2,
            device_name: get_device_name(device_id).unwrap_or_default(),
            engine_back: None,
        })
    }

    /// Open the default output in multi-channel mode and start playback
    /// with per-deck routing.
    ///
    /// `opts.channels` controls how many physical channels of the
    /// device the AU exposes; `routing[deck_idx]` is the first
    /// (0-based) output channel that deck's stereo pair lands on. See
    /// [`dub_engine::OutputRouting`] for the full semantics. SL3
    /// example: `opts.channels = 6`, `routing = [Some(2), Some(4)]`
    /// puts deck A on out 3+4 and deck B on out 5+6.
    ///
    /// Same SR-alignment guarantee as [`Self::start_with_buffer_size`]:
    /// the device is forced to the engine's nominal SR (or the call
    /// fails loudly) so CoreAudio doesn't insert a silent SRC.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError`] if the device can't be opened, the
    /// requested stream format / channel count is rejected, the
    /// channel map is invalid, the buffer size can't be applied, or
    /// the callback can't be installed.
    pub fn start_with_options(
        engine: Engine,
        opts: &OutputOptions,
        routing: dub_engine::OutputRouting,
    ) -> Result<Self, AudioError> {
        Self::restart(Box::new(engine), opts, routing).map_err(|(e, _)| e)
    }

    /// [`Self::start_with_options`] for an engine that has played before
    /// ([`Self::into_engine`]): its decks go on from where they stopped.
    ///
    /// # Errors
    ///
    /// As [`Self::start_with_options`], and the engine comes back with the
    /// error, untouched.
    pub fn restart(
        engine: Box<Engine>,
        opts: &OutputOptions,
        routing: dub_engine::OutputRouting,
    ) -> Result<Self, RestartError> {
        let (home, back) = mpsc::channel();
        let engine_sr = engine.sample_rate();
        let loan = EngineOnLoan {
            engine: Some(engine),
            home,
        };
        match Self::start_on_loan(loan, engine_sr, opts, routing) {
            Ok(mut output) => {
                output.engine_back = Some(back);
                Ok(output)
            }
            Err(e) => Err((e, back.try_recv().ok())),
        }
    }

    fn start_on_loan(
        mut loan: EngineOnLoan,
        engine_sr: f32,
        opts: &OutputOptions,
        routing: dub_engine::OutputRouting,
    ) -> Result<Self, AudioError> {
        for (deck_idx, slot) in routing.iter().enumerate() {
            if let Some(first) = slot {
                if (*first).saturating_add(2) > opts.channels {
                    return Err(AudioError::Device(format!(
                        "deck {deck_idx} routed to first channel {first} but only {} channels \
                         are open; need at least 2 channels for a stereo pair",
                        opts.channels
                    )));
                }
            }
        }
        let target_sr = opts.sample_rate.unwrap_or(engine_sr);
        if is_on_sl1(opts) {
            return Self::start_on_sl1(loan, target_sr, opts, routing);
        }
        let OpenedOutput {
            mut audio_unit,
            device_name,
            buffer_frames,
        } = open_configured_output(opts, target_sr, DeviceRate::Set)?;

        let callback_count = Arc::new(AtomicU64::new(0));
        let cb_count = callback_count.clone();
        let lost_frames = Arc::new(AtomicU64::new(0));
        let lost = lost_frames.clone();
        let mut clock = StreamClock::default();

        let mut rt = RealtimeContext::new();
        let num_channels = opts.channels as usize;
        // The routing array is Copy (it's [Option<u32>; 2]) so the
        // closure captures by value — no Arc, no allocation. The
        // engine is moved in. (No `let routing = routing` shadow
        // needed — clippy flags the no-op rebind, and routing is
        // already an owned value from the function argument.)
        //
        // Round 17 — same coherent-publish-clock fix as the
        // stereo path above; see the long comment there.
        let mach_mapping = MachToEngineMapping::capture();
        let engine_sr_hz = engine_sr_to_hz_u64(engine_sr);
        audio_unit.set_render_callback(
            move |args: render_callback::Args<data::Interleaved<f32>>| {
                // RT thread. No allocation, no locks, no syscalls.
                let Some(engine) = loan.engine.as_mut() else {
                    return Ok(());
                };
                let buffer_start_engine_ns =
                    mach_mapping.engine_ns_from_mach_ticks(args.time_stamp.mHostTime);
                let block_duration_ns =
                    (args.num_frames as u64).saturating_mul(1_000_000_000) / engine_sr_hz;
                let buffer_end_engine_ns = buffer_start_engine_ns.saturating_add(block_duration_ns);
                engine.set_block_output_host_ns(buffer_end_engine_ns);

                // engine.render_routed is verified alloc-free by the
                // M5.5.1 tests; AtomicU64::fetch_add is wait-free.
                engine.render_routed(&mut rt, args.data.buffer, num_channels, &routing);
                cb_count.fetch_add(1, Ordering::Relaxed);
                lost.fetch_add(
                    clock.missed(&args.time_stamp, args.num_frames),
                    Ordering::Relaxed,
                );
                Ok(())
            },
        )?;

        start_audio_unit_with_retry(&mut audio_unit, "output")?;

        Ok(Self {
            unit: OutputUnit::CoreAudio(audio_unit),
            callback_count,
            lost_frames,
            sample_rate: target_sr,
            buffer_frames,
            channels: opts.channels,
            device_name,
            engine_back: None,
        })
    }

    /// The engine on an SL 1, which no CoreAudio device stands for.
    fn start_on_sl1(
        mut loan: EngineOnLoan,
        target_sr: f32,
        opts: &OutputOptions,
        routing: dub_engine::OutputRouting,
    ) -> Result<Self, AudioError> {
        let channels = opts.channels as usize;
        let mapping = MachToEngineMapping::capture();
        let sr_hz = engine_sr_to_hz_u64(target_sr);
        Self::open_sl1(target_sr, opts, move |buffer, ticks| {
            let Some(engine) = loan.engine.as_mut() else {
                return buffer.fill(0.0);
            };
            let frames = (buffer.len() / channels) as u64;
            let starts = mapping.engine_ns_from_mach_ticks(ticks);
            engine.set_block_output_host_ns(starts + frames * 1_000_000_000 / sr_hz);
            // Made where it is used: it belongs to the thread it is on.
            let mut rt = RealtimeContext::new();
            engine.render_routed(&mut rt, buffer, channels, &routing);
        })
    }

    /// `render(buffer, ticks)` as [`sl1::Voice::open`] has it.
    fn open_sl1(
        sample_rate: f32,
        opts: &OutputOptions,
        render: impl FnMut(&mut [f32], u64) + Send + 'static,
    ) -> Result<Self, AudioError> {
        if (sample_rate - sl1::SAMPLE_RATE).abs() > 0.5 {
            return Err(AudioError::SampleRateMismatch {
                engine_sr: sample_rate,
                device_sr: sl1::SAMPLE_RATE,
            });
        }
        if let Some(map) = &opts.channel_map {
            check_channel_map(map, opts.channels)?;
        }
        let callback_count = Arc::new(AtomicU64::new(0));
        let lost_frames = Arc::new(AtomicU64::new(0));
        let voice = sl1::Voice::open(
            opts.channels,
            opts.channel_map.as_deref(),
            Arc::clone(&callback_count),
            Arc::clone(&lost_frames),
            render,
        )?;
        Ok(Self {
            unit: OutputUnit::Sl1(Some(voice)),
            callback_count,
            lost_frames,
            sample_rate: sl1::SAMPLE_RATE,
            buffer_frames: sl1::BUFFER_FRAMES,
            channels: opts.channels,
            device_name: sl1::NAME.to_owned(),
            engine_back: None,
        })
    }

    /// Play whatever `render` writes, with no engine in between.
    ///
    /// `render(buffer, channels)` runs on the real-time thread once per
    /// callback with an interleaved buffer `channels` wide; it must fill
    /// all of it and must not allocate, lock or block. This is what
    /// `dub loopback` plays a recorded take through: the samples reach
    /// the converter as they were recorded.
    ///
    /// Unlike [`Self::start_with_options`] this never changes the
    /// device's sample rate: the device may be the one a running Dub is
    /// playing on, so a mismatch is an error.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError`] if the device can't be opened, runs at
    /// another rate than `sample_rate`, rejects the stream format, or
    /// the callback can't be installed.
    pub fn start_with_source<F>(
        sample_rate: f32,
        opts: &OutputOptions,
        mut render: F,
    ) -> Result<Self, AudioError>
    where
        F: FnMut(&mut [f32], usize) + Send + 'static,
    {
        if is_on_sl1(opts) {
            let channels = opts.channels as usize;
            return Self::open_sl1(sample_rate, opts, move |buffer, _| render(buffer, channels));
        }
        let OpenedOutput {
            mut audio_unit,
            device_name,
            buffer_frames,
        } = open_configured_output(opts, sample_rate, DeviceRate::Require)?;

        let callback_count = Arc::new(AtomicU64::new(0));
        let cb_count = callback_count.clone();
        let lost_frames = Arc::new(AtomicU64::new(0));
        let lost = lost_frames.clone();
        let mut clock = StreamClock::default();
        let num_channels = opts.channels as usize;
        audio_unit.set_render_callback(
            move |args: render_callback::Args<data::Interleaved<f32>>| {
                render(args.data.buffer, num_channels);
                cb_count.fetch_add(1, Ordering::Relaxed);
                lost.fetch_add(
                    clock.missed(&args.time_stamp, args.num_frames),
                    Ordering::Relaxed,
                );
                Ok(())
            },
        )?;

        start_audio_unit_with_retry(&mut audio_unit, "output")?;

        Ok(Self {
            unit: OutputUnit::CoreAudio(audio_unit),
            callback_count,
            lost_frames,
            sample_rate,
            buffer_frames,
            channels: opts.channels,
            device_name,
            engine_back: None,
        })
    }

    /// The engine's configured sample rate (matches the AudioUnit's stream rate).
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Number of physical output channels currently open on the AU.
    /// 2 for the stereo paths (`start`, `start_with_buffer_size`); N
    /// for the multi-channel path (`start_with_options`) where N
    /// matches the `channels` field of [`OutputOptions`].
    #[must_use]
    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// CoreAudio device name (e.g. `"SL 3"`) for the device this
    /// AudioOutput is driving. May be empty if the legacy stereo path
    /// didn't track it; always populated for `start_with_options`.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Buffer size in frames per render callback, as accepted by the device.
    /// Multiply by 2 for the interleaved-stereo sample count.
    #[must_use]
    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }

    /// One-way output latency = `buffer_frames / sample_rate`. Does **not**
    /// include input-capture latency (Thru mode adds another buffer of
    /// it; PRD §5.1) nor any DAC/cable latency we cannot observe from
    /// software.
    #[must_use]
    pub fn latency_seconds(&self) -> f64 {
        match self.unit {
            OutputUnit::CoreAudio(_) => f64::from(self.buffer_frames) / f64::from(self.sample_rate),
            OutputUnit::Sl1(_) => sl1::output_latency_secs(),
        }
    }

    /// Number of times the render callback has fired since `start`.
    /// Useful for tests and diagnostics.
    #[must_use]
    pub fn callback_count(&self) -> u64 {
        self.callback_count.load(Ordering::Relaxed)
    }

    /// Frames the device played without us: its clock ran on between two
    /// callbacks because the Mac was too busy to give Dub its turn. Each is
    /// a hole in the music, and some interfaces come out of a large one out
    /// of step with the Mac, sounding broken until they are opened again.
    #[must_use]
    pub fn lost_frames(&self) -> u64 {
        self.lost_frames.load(Ordering::Relaxed)
    }

    /// The bound output device's current nominal sample rate (Hz), or
    /// `None` if it can't be read. A plain property read — no HAL
    /// callback, nothing on the audio thread.
    #[must_use]
    pub fn device_nominal_sample_rate(&self) -> Option<f32> {
        let unit = match &self.unit {
            OutputUnit::CoreAudio(unit) => unit,
            OutputUnit::Sl1(voice) => {
                return voice.as_ref()?.is_there().then_some(sl1::SAMPLE_RATE);
            }
        };
        let id = device_id_from_audio_unit(unit).ok()?;
        #[allow(clippy::cast_possible_truncation)]
        get_device_nominal_sample_rate(id).ok().map(|sr| sr as f32)
    }

    /// Whether the bound output device's nominal rate is no longer the
    /// one this `AudioOutput` was opened at: another app sharing the
    /// device changed it. A backed-up ring heals itself in the engine; a
    /// changed rate does not, so the app asks once a second
    /// (`DubEngine::audio_rate_change`) and tells the DJ. `false` if the
    /// rate can't be read — no false alarms.
    #[must_use]
    pub fn sample_rate_drifted(&self) -> bool {
        rate_drifted(self.sample_rate, self.device_nominal_sample_rate())
    }

    /// Close the output and hand back the engine it played, with its decks
    /// as they stand — for another connection to go on with
    /// ([`Self::restart`]) when this one's device has gone. `None` for an
    /// output that was not opened with an engine to give back.
    ///
    /// Off-RT. The device may be gone already: CoreAudio frees the
    /// callback either way.
    #[must_use]
    pub fn into_engine(mut self) -> Option<Box<Engine>> {
        let back = self.engine_back.take()?;
        drop(self);
        back.try_recv().ok()
    }

    /// Stop the AudioUnit explicitly. `Drop` does this too; calling stop
    /// directly is useful when you want to deterministically wait for the
    /// last callback to finish before tearing down the parent struct.
    ///
    /// # Errors
    ///
    /// Returns [`AudioError::Device`] if CoreAudio refuses to stop.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.unit.stop()
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        // Best-effort stop. If CoreAudio errors here it's already on its
        // way out; there's no useful recovery action and we mustn't panic
        // in Drop.
        let _ = self.unit.stop();
    }
}

// -----------------------------------------------------------------------
// Raw CoreAudio FFI helpers.
//
// These are the only `unsafe` blocks in dub-audio. They wrap two CoreAudio
// HAL calls — `AudioObjectGetPropertyData` and `AudioObjectSetPropertyData`
// — to read/write the buffer-frame-size on a device. The wrappers above
// expose only the safe interface.
//
// Soundness conditions for each call are documented inline; we hold them
// because:
//   - all `NonNull::from(&local)` references point to live stack data;
//   - `out_data` / `in_data` are correctly sized for the property's value
//     type (u32 for BufferFrameSize, AudioValueRange for the range query);
//   - `in_qualifier_data` is null and qualifier_size is 0 (this property
//     does not require qualification).
// -----------------------------------------------------------------------

fn device_id_from_audio_unit(au: &AudioUnit) -> Result<AudioObjectID, AudioError> {
    // get_property is the safe wrapper around AudioUnitGetProperty; it
    // returns the value bytes interpreted as `T`. Element::Output is the
    // I/O unit's output element; that's where the device binding lives.
    let device_id: AudioObjectID = au.get_property(
        kAudioOutputUnitProperty_CurrentDevice,
        Scope::Global,
        Element::Output,
    )?;
    Ok(device_id)
}

/// What to do when an output device isn't running at the rate we need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeviceRate {
    /// Switch the device over. Right for the engine, which owns the
    /// interface it plays on.
    Set,
    /// Refuse. Right for a player that shares the interface with a
    /// running Dub: changing the rate under it would restart its engine.
    Require,
}

/// An output unit with its stream format, channel map and buffer size
/// applied, ready for a render callback.
struct OpenedOutput {
    audio_unit: AudioUnit,
    device_name: String,
    buffer_frames: u32,
}

/// Open the output device `opts` names and configure it for interleaved
/// f32 at `target_sr`. Shared by every output path so the order of the
/// HAL calls (format and map before `initialize`, buffer size after)
/// lives in one place.
fn open_configured_output(
    opts: &OutputOptions,
    target_sr: f32,
    rate: DeviceRate,
) -> Result<OpenedOutput, AudioError> {
    if opts.channels < 2 {
        return Err(AudioError::Device(format!(
            "OutputOptions.channels = {} is invalid; need at least 2 to hold a stereo pair",
            opts.channels
        )));
    }

    // Per-device output selection (M5.7). Prefer UID — stable across
    // reconnects and unique across same-model duplicates. Fall back
    // to a name substring match for older drivers whose UIDs aren't
    // stable, then to the macOS default output AU if nothing was
    // requested.
    let (mut audio_unit, device_id, needs_init) = open_output_audio_unit(opts)?;
    let device_name = get_device_name(device_id).unwrap_or_default();

    // Same SR alignment as the legacy stereo path. See the long
    // comment in start_with_buffer_size for the full rationale.
    let device_sr = get_device_nominal_sample_rate(device_id)?;
    if (f64::from(target_sr) - device_sr).abs() > 0.5 {
        match rate {
            DeviceRate::Set => {
                set_device_sample_rate(device_id, f64::from(target_sr)).map_err(|e| {
                    AudioError::Device(format!(
                        "output device '{device_name}' refused SR {target_sr} Hz \
                         (was {device_sr} Hz): {e:?} — check Audio MIDI Setup \
                         for supported rates",
                    ))
                })?;
            }
            DeviceRate::Require => {
                return Err(AudioError::Device(format!(
                    "output device '{device_name}' runs at {device_sr} Hz and the audio \
                     is {target_sr} Hz; not changing the rate of a device another app \
                     may be playing on",
                )));
            }
        }
    }

    // Force interleaved f32 N-channel at the target SR, so CoreAudio
    // inserts no converter.
    let format = StreamFormat {
        sample_rate: f64::from(target_sr),
        sample_format: SampleFormat::F32,
        flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
        channels: opts.channels,
    };
    audio_unit.set_stream_format(format, Scope::Input, Element::Output)?;

    // Optional channel map: reorder logical AU channels to physical
    // device channels. Most users (including the SL3) don't need
    // this — the device's physical layout is already in order, so
    // logical out N == physical out N+1 (1-based). Provided for
    // future quirky devices.
    if let Some(map) = &opts.channel_map {
        check_channel_map(map, opts.channels)?;
        set_output_channel_map(&audio_unit, map)?;
    }

    // HAL units opened for a *specific* device (the `device_uid` /
    // `device_name` Performance path) come back uninitialized so the
    // stream format / channel map above can be set first. They must
    // be initialized before `start()`, exactly like the input path —
    // otherwise `AudioOutputUnitStart` returns
    // `kAudioUnitErr_Uninitialized`. The `IOType::DefaultOutput`
    // branch is already initialized by `AudioUnit::new`, so skip it
    // there (re-initializing a live default-output unit is needless).
    if needs_init {
        audio_unit
            .initialize()
            .map_err(|e| AudioError::Device(format!("audio_unit.initialize(output): {e}")))?;
    }

    if let Some(frames) = opts.buffer_frames {
        // A wish: a device that refuses plays on at its own size.
        let range = get_buffer_frame_size_range(device_id)?;
        let _ = set_buffer_frame_size(device_id, frames.clamp(range.min, range.max));
    }
    keep_buffer_small(device_id, opts.at_most_frames);
    let buffer_frames = get_buffer_frame_size(device_id)?;

    Ok(OpenedOutput {
        audio_unit,
        device_name,
        buffer_frames,
    })
}

fn check_channel_map(map: &[i32], channels: u32) -> Result<(), AudioError> {
    if map.len() == channels as usize {
        return Ok(());
    }
    Err(AudioError::Device(format!(
        "channel_map has {} entries but {channels} channels are open; it needs one for each",
        map.len()
    )))
}

/// Whether `query` means the SL 1 that is plugged in and has no driver: a
/// Mac old enough for one has a CoreAudio device of that name, asked first.
fn names_sl1(query: &str) -> bool {
    let asked = query.trim().to_lowercase();
    !asked.is_empty() && sl1::NAME.to_lowercase().contains(&asked) && sl1::plugged_in().is_some()
}

/// Whether these options mean the SL 1, in the order
/// [`open_output_audio_unit`] goes by.
fn is_on_sl1(opts: &OutputOptions) -> bool {
    if let Some(uid) = opts.device_uid.as_deref() {
        if sl1::is_uid(uid) {
            return true;
        }
        if lookup_device_id_by_uid(uid).is_some() {
            return false;
        }
    }
    opts.device_name
        .as_deref()
        .is_some_and(|name| lookup_output_device_id_by_name(name).is_none() && names_sl1(name))
}

/// Build the output AudioUnit and resolve its bound device-id, honoring
/// [`OutputOptions::device_uid`] and [`OutputOptions::device_name`].
///
/// Resolution order:
/// 1. `device_uid` -> `kAudioHardwarePropertyTranslateUIDToDevice`.
/// 2. `device_name` -> case-insensitive substring across all global
///    AudioObjectIDs that have at least one output stream.
/// 3. Macos default output AudioUnit (`IOType::DefaultOutput`).
///
/// When (1) or (2) yields a device, we build a HAL AudioUnit bound to
/// that specific device via `audio_unit_from_device_id_uninitialized`
/// (the same helper the input path uses). The `false` second arg picks
/// "output element" — mirror of the input-only path's `true`.
///
/// The returned `bool` is `needs_init`: `true` when the unit came from
/// `audio_unit_from_device_id_uninitialized` (branches 1 and 2) and the
/// caller must call `AudioUnitInitialize` before `start()`; `false` for
/// the `IOType::DefaultOutput` branch (3), where `AudioUnit::new`
/// already initialized the unit. Forgetting this is exactly the
/// `kAudioUnitErr_Uninitialized` start failure that surfaced when
/// Performance mode opened a specific output device by UID at
/// multi-channel for the first time.
fn open_output_audio_unit(
    opts: &OutputOptions,
) -> Result<(AudioUnit, AudioObjectID, bool), AudioError> {
    if let Some(uid) = opts.device_uid.as_deref() {
        if let Some(id) = lookup_device_id_by_uid(uid) {
            if get_audio_device_supports_scope(id, Scope::Output).unwrap_or(false) {
                let au = audio_unit_from_device_id_uninitialized(id, false).map_err(|e| {
                    AudioError::Device(format!("audio_unit_from_device_id(output uid={uid}): {e}"))
                })?;
                return Ok((au, id, true));
            }
            return Err(AudioError::Device(format!(
                "output device uid='{uid}' has no output stream"
            )));
        }
        eprintln!(
            "dub-audio: device_uid='{uid}' not resolvable; falling back to device_name / default"
        );
    }
    if let Some(name) = opts.device_name.as_deref() {
        if let Some(id) = lookup_output_device_id_by_name(name) {
            let au = audio_unit_from_device_id_uninitialized(id, false).map_err(|e| {
                AudioError::Device(format!(
                    "audio_unit_from_device_id(output name={name}): {e}"
                ))
            })?;
            return Ok((au, id, true));
        }
        return Err(AudioError::Device(format!(
            "no output device matching name '{name}'"
        )));
    }
    let au = AudioUnit::new(IOType::DefaultOutput)?;
    let id = device_id_from_audio_unit(&au)?;
    Ok((au, id, false))
}

/// Look up the `AudioObjectID` for a given device UID string via
/// `kAudioHardwarePropertyTranslateUIDToDevice`. Returns `None` if the
/// UID is empty, malformed, or no longer maps to a live device (e.g.
/// the user yanked the cable after the UID was cached).
fn lookup_device_id_by_uid(uid: &str) -> Option<AudioObjectID> {
    if uid.is_empty() {
        return None;
    }
    let cf_uid = CFString::from_str(uid);
    // The HAL qualifier slot wants a `CFStringRef` value, which is a
    // pointer to a CFString object. We hold the +1 retain in `cf_uid`
    // for the duration of this call; `cf_uid_ref` is a non-owning
    // raw pointer that gets boxed as the qualifier's value.
    let cf_uid_ref: *const CFString = &raw const *cf_uid;
    let mut device_id: AudioObjectID = 0;
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<AudioObjectID>() as u32;
    #[allow(clippy::cast_possible_truncation)]
    let qualifier_size: u32 = mem::size_of::<*const CFString>() as u32;
    let address = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyTranslateUIDToDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    #[allow(clippy::cast_sign_loss)]
    let system_object = kAudioObjectSystemObject as AudioObjectID;
    let qualifier_ptr: *const c_void = std::ptr::from_ref(&cf_uid_ref).cast();
    // SAFETY:
    // - `address` is a live stack value held for the call.
    // - `cf_uid_ref` points at the CFString we just retained for the
    //   duration of this function (CFRetained holds the reference;
    //   `cf_uid` outlives this unsafe block).
    // - `qualifier_ptr` points at `cf_uid_ref`, a stack slot whose
    //   content is a single `CFStringRef`-sized pointer — what this
    //   selector expects as its qualifier value.
    // - `device_id` is u32-sized, matching the property's return shape.
    // - Status 0 with device_id == 0 means `kAudioObjectUnknown`; we
    //   surface that as `None` so callers fall through to the name /
    //   default-output path.
    let status = unsafe {
        AudioObjectGetPropertyData(
            system_object,
            NonNull::from(&address),
            qualifier_size,
            qualifier_ptr,
            NonNull::from(&mut size),
            NonNull::from(&mut device_id).cast::<c_void>(),
        )
    };
    if status != 0 || device_id == 0 {
        return None;
    }
    Some(device_id)
}

/// Case-insensitive substring lookup for an output-capable device by
/// name. Mirror of [`resolve_input_device`] minus the default-input
/// fallback (callers that didn't supply `device_name` fall through to
/// `IOType::DefaultOutput` in [`open_output_audio_unit`]).
fn lookup_output_device_id_by_name(query: &str) -> Option<AudioObjectID> {
    if let Some(id) = get_device_id_from_name(query, false) {
        if get_audio_device_supports_scope(id, Scope::Output).unwrap_or(false) {
            return Some(id);
        }
    }
    let needle = query.to_lowercase();
    let ids = get_audio_device_ids_for_scope(Scope::Global).ok()?;
    for id in ids {
        if !get_audio_device_supports_scope(id, Scope::Output).unwrap_or(false) {
            continue;
        }
        if let Ok(name) = get_device_name(id) {
            if name.to_lowercase().contains(&needle) {
                return Some(id);
            }
        }
    }
    None
}

/// Read a CFString device property (UID, manufacturer, etc.) and decode
/// it to a Rust `String`. Returns `None` on any HAL error, including
/// "this device has no such property" (which is what drivers do when
/// the field is unsupported rather than e.g. an empty string).
fn get_string_property(device: AudioObjectID, selector: u32) -> Option<String> {
    let address = AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut cf_ptr: *const CFString = ptr::null();
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<*const CFString>() as u32;
    // SAFETY: address + size + cf_ptr all live on the local stack for
    // the call. The kernel writes a single CFStringRef pointer to
    // `cf_ptr` on success. We retain it as a CFRetained below so we
    // can decode it without leaking; CFRetained's drop releases the
    // CoreFoundation reference.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut cf_ptr).cast::<c_void>(),
        )
    };
    if status != 0 {
        return None;
    }
    let nn = NonNull::new(cf_ptr.cast_mut())?;
    // SAFETY: the HAL gives us a +1 retain on the CFString; CFRetained
    // takes ownership of that retain count.
    let s = unsafe { CFRetained::from_raw(nn) };
    Some(s.to_string())
}

/// Resolve a CoreAudio transport-type integer to the three-bucket
/// [`TransportKind`] the classifier reasons about.
///
/// "External" is defined as `transport ∈ {USB, Thunderbolt, FireWire,
/// PCI, AVB}` — the bus types every DVS interface we have ever seen
/// uses. "BuiltIn" is exactly the laptop's onboard mic / speakers.
/// Everything else (Aggregate, Virtual, Unknown, Bluetooth, HDMI,
/// AirPlay, Continuity) is classified as `Other` and falls through
/// the classifier's filter.
fn transport_kind_of(transport: u32) -> TransportKind {
    use objc2_core_audio::{
        kAudioDeviceTransportTypeAVB, kAudioDeviceTransportTypeBuiltIn,
        kAudioDeviceTransportTypeFireWire, kAudioDeviceTransportTypePCI,
        kAudioDeviceTransportTypeThunderbolt, kAudioDeviceTransportTypeUSB,
    };
    if transport == kAudioDeviceTransportTypeUSB
        || transport == kAudioDeviceTransportTypeThunderbolt
        || transport == kAudioDeviceTransportTypeFireWire
        || transport == kAudioDeviceTransportTypePCI
        || transport == kAudioDeviceTransportTypeAVB
    {
        TransportKind::External
    } else if transport == kAudioDeviceTransportTypeBuiltIn {
        TransportKind::BuiltIn
    } else {
        TransportKind::Other
    }
}

fn buffer_frame_size_address() -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyBufferFrameSize,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn buffer_frame_size_range_address() -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyBufferFrameSizeRange,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn get_buffer_frame_size(device: AudioObjectID) -> Result<u32, AudioError> {
    let address = buffer_frame_size_address();
    let mut value: u32 = 0;
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<u32>() as u32;
    // SAFETY: address and size live on the stack for the duration of the
    // call; out_data points at a u32 we own; the property returns exactly
    // a u32. qualifier null/0 is valid for this selector.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioObjectGetPropertyData(BufferFrameSize) failed: status {status}"
        )));
    }
    Ok(value)
}

/// Another app may have left the device at 2,048 frames, which is 43 ms
/// before a hand is heard. A wish: a device that refuses plays on as it is.
fn keep_buffer_small(device: AudioObjectID, at_most: Option<u32>) {
    let (Some(most), Ok(now), Ok(range)) = (
        at_most,
        get_buffer_frame_size(device),
        get_buffer_frame_size_range(device),
    ) else {
        return;
    };
    if now > most {
        let _ = set_buffer_frame_size(device, most.clamp(range.min, range.max));
    }
}

fn set_buffer_frame_size(device: AudioObjectID, frames: u32) -> Result<(), AudioError> {
    let address = buffer_frame_size_address();
    let frames_value: u32 = frames;
    #[allow(clippy::cast_possible_truncation)]
    let data_size: u32 = mem::size_of::<u32>() as u32;
    // SAFETY: address and frames_value are stack values held for the call;
    // in_data is exactly u32-sized; qualifier null/0 is valid for this
    // selector. The kernel returns OSStatus; non-zero means the device
    // rejected the value (out of range, or not currently writable).
    let status = unsafe {
        AudioObjectSetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            data_size,
            NonNull::from(&frames_value).cast::<c_void>(),
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioObjectSetPropertyData(BufferFrameSize={frames}) failed: status {status}"
        )));
    }
    Ok(())
}

/// Pure drift test, factored out so it is unit-testable without a
/// device: `true` iff `current` is present and differs from `opened` by
/// more than 0.5 Hz (the same tolerance the open path uses when it
/// decides whether to set a device's rate). A missing `current` (read
/// failed) is never a drift — we never raise a false alarm on a flaky
/// property read.
fn rate_drifted(opened: f32, current: Option<f32>) -> bool {
    current.is_some_and(|sr| (sr - opened).abs() > 0.5)
}

/// Read a device's *hardware* nominal sample rate.
///
/// CRITICAL: this is **not** the same as `AudioUnit::sample_rate()`. A
/// freshly-created HAL Output AudioUnit reports its own internal default
/// (e.g. 44.1 kHz) until you set the stream format on it — independent
/// of the underlying device's actual hardware SR. If the AU's stream
/// format SR doesn't equal the device's nominal SR, CoreAudio silently
/// delivers ZERO callbacks (no error from `audio_unit.start()`, no log
/// from `coreaudiod`). This was the cause of `dub capture` returning
/// 0 callbacks on a Mac whose mic was set to 48 kHz while we asked for
/// 44.1 kHz. See `crates/dub-audio/examples/probe_input.rs` for the
/// minimal repro.
fn get_device_nominal_sample_rate(device: AudioObjectID) -> Result<f64, AudioError> {
    let address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyNominalSampleRate,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut sr: f64 = 0.0;
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<f64>() as u32;
    // SAFETY: address & size on stack; out_data points at our f64;
    // property returns exactly an f64; null qualifier is valid.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut sr).cast::<c_void>(),
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioObjectGetPropertyData(NominalSampleRate) failed: status {status}"
        )));
    }
    Ok(sr)
}

fn get_buffer_frame_size_range(device: AudioObjectID) -> Result<BufferFrameRange, AudioError> {
    let address = buffer_frame_size_range_address();
    let mut range = AudioValueRange {
        mMinimum: 0.0,
        mMaximum: 0.0,
    };
    #[allow(clippy::cast_possible_truncation)]
    let mut size: u32 = mem::size_of::<AudioValueRange>() as u32;
    // SAFETY: same conditions as get_buffer_frame_size, but the property
    // returns an AudioValueRange (two f64s) rather than a u32.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::from(&mut range).cast::<c_void>(),
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioObjectGetPropertyData(BufferFrameSizeRange) failed: status {status}"
        )));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Ok(BufferFrameRange {
        min: range.mMinimum as u32,
        max: range.mMaximum as u32,
    })
}

// =========================================================================
//                       Audio INPUT — M5.2
// =========================================================================

/// Type alias for the input-callback argument pack. Hoisted to module
/// scope to satisfy clippy::items_after_statements (the alias was
/// previously defined inside `start_with_options`).
type InputCallbackArgs = render_callback::Args<data::Interleaved<f32>>;
//
// CoreAudio HAL input mirrors the output side: an AudioUnit per device
// drives a callback with newly-arrived samples. Differences vs output:
//
// 1. The HAL convention for an input-only unit is: enable input on
//    Element::Input, disable output on Element::Output, set the stream
//    format on the *Output* scope of the *Input* element (the "output"
//    of the input element is what flows to your callback).
//    `coreaudio::audio_unit::macos_helpers::audio_unit_from_device_id`
//    handles all the EnableIO / device-binding bookkeeping for us.
//
// 2. Selectors for the default device differ:
//      output → `kAudioHardwarePropertyDefaultOutputDevice`
//      input  → `kAudioHardwarePropertyDefaultInputDevice`
//    The macos_helpers `get_default_device_id(true)` wraps that.
//
// 3. The callback runs on the input device's IOProc thread. Like the
//    output side, it MUST be alloc-free, lock-free, and bounded —
//    we push samples through a ringbuf to a consumer thread that does
//    everything else (file write, level meter, timecode decode).

/// Information about an audio input device.
#[derive(Debug, Clone)]
pub struct InputDeviceInfo {
    /// Human-readable device name, e.g. "MacBook Pro Microphone",
    /// "Scratch Live SL3", "Traktor Audio 6".
    pub name: String,
    /// Sample rate the device is currently configured at.
    pub sample_rate: f32,
    /// Channel count on the input bus.
    pub channels: u32,
    /// Current device buffer size, in frames per IOProc callback.
    pub buffer_frames: u32,
    /// Allowed buffer-size range.
    pub buffer_frame_range: BufferFrameRange,
}

/// List every audio device that exposes input streams (i.e. has at
/// least one input channel). Used by `dub list-inputs` to help the
/// user pick the right SL3 / Audio 6 input pair.
///
/// # Errors
/// Returns [`AudioError::Device`] if HAL enumeration fails.
pub fn list_input_devices() -> Result<Vec<InputDeviceInfo>, AudioError> {
    // Implementation note: `get_audio_device_ids_for_scope(Scope::Input)`
    // in coreaudio-rs 0.14 does NOT actually filter by scope — it
    // returns every device on the system regardless. On output-only
    // devices, instantiating an input AudioUnit hangs CoreAudio
    // indefinitely. We therefore enumerate Global and explicitly filter
    // with `get_audio_device_supports_scope(id, Scope::Input)` BEFORE
    // any AudioUnit construction.
    //
    // We also report the device's **hardware nominal SR** (not the
    // AudioUnit's default 44.1 kHz), because that's the only rate at
    // which input callbacks will actually fire. Reporting the AU's
    // default would be a lie that misled `dub capture` for a day.
    let ids = get_audio_device_ids_for_scope(Scope::Global)
        .map_err(|e| AudioError::Device(format!("enumerating audio devices: {e}")))?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if !get_audio_device_supports_scope(id, Scope::Input).unwrap_or(false) {
            continue;
        }
        let name = get_device_name(id).unwrap_or_else(|_| format!("<device {id}>"));
        let Ok(buffer_frames) = get_buffer_frame_size(id) else {
            continue;
        };
        let Ok(buffer_frame_range) = get_buffer_frame_size_range(id) else {
            continue;
        };
        let Ok(sr) = get_device_nominal_sample_rate(id) else {
            continue;
        };
        if sr <= 0.0 {
            continue;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        out.push(InputDeviceInfo {
            name,
            sample_rate: sr as f32,
            channels: device_channel_count(id, kAudioObjectPropertyScopeInput).unwrap_or(0),
            buffer_frames,
            buffer_frame_range,
        });
    }
    if out.iter().all(|d| d.name != sl1::NAME) && sl1::plugged_in().is_some() {
        out.push(InputDeviceInfo {
            name: sl1::NAME.to_owned(),
            sample_rate: sl1::SAMPLE_RATE,
            channels: sl1::CHANNELS,
            buffer_frames: sl1::BUFFER_FRAMES,
            buffer_frame_range: BufferFrameRange {
                min: sl1::BUFFER_FRAMES,
                max: sl1::BUFFER_FRAMES,
            },
        });
    }
    Ok(out)
}

/// Add the SL 1 if one is plugged in and macOS does not have it itself.
fn add_sl1(devices: &mut Vec<AudioDevice>, input_channels: u32) {
    if devices.iter().any(|d| d.name == sl1::NAME) {
        return;
    }
    if let Some(uid) = sl1::plugged_in() {
        devices.push(AudioDevice {
            uid,
            name: sl1::NAME.to_owned(),
            manufacturer: Some(sl1::MANUFACTURER.to_owned()),
            input_channels,
            output_channels: sl1::CHANNELS,
            category: crate::DeviceCategory::PerformanceInterface,
        });
    }
}

/// Return `true` iff at least one **DJ-grade audio interface** is
/// currently attached to the system. Used by the Apple shell's auto-
/// detect (PRD §3.1) to decide whether to boot into Performance /
/// Timecode mode (DJ interface present) or Track Preparation /
/// output-only mode (none present).
///
/// **The whole point of this helper is to keep the app off the
/// microphone-permission path when no DJ interface is plugged in.**
/// macOS Sonoma / Sequoia surfaces the mic-permission prompt at the
/// first input-related interaction with the audio HAL when the app
/// declares `NSMicrophoneUsageDescription`. Reading a device's
/// *input*-scope `kAudioDevicePropertyStreamConfiguration` is exactly
/// such an interaction. This probe therefore reads **only** transport
/// type, OUTPUT-scope channel counts, and (for external devices) the
/// device name — never any input-scope property — so it stays strictly
/// off the TCC path. The mic prompt fires only later, when Performance
/// mode actually opens an input AudioUnit on a real DJ rig (the
/// Serato-style behaviour we want).
///
/// "DJ-grade" is defined as **external transport ∈ {USB, Thunderbolt,
/// FireWire, PCI, AVB} AND >= 4 output channels**, OR an entry in the
/// `[[interface]]` allowlist of `devices.toml`. The output-count gate
/// isolates DJ interfaces from USB headsets / podcast mics / stereo
/// DACs just as cleanly as the old 4-in/4-out rule, without the
/// input-scope read. See [`crate::devices`] for the full classifier.
///
/// Because we read names only on external-transport devices, the
/// built-in mic and every virtual / Bluetooth / HDMI device is skipped
/// before any name read — and the registry allowlist is now honoured
/// here too (an allowlisted external interface auto-detects into
/// Performance mode).
///
/// Returns `false` on any HAL enumeration error (logged via
/// `eprintln!`); the conservative fallback is "no external
/// interface", which routes the app into Prep mode and avoids the
/// permission prompt.
#[must_use]
pub fn has_external_audio_interface() -> bool {
    let ids = match get_audio_device_ids_for_scope(Scope::Global) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("dub-audio: has_external_audio_interface: enumerate failed: {e}");
            return false;
        }
    };
    let registry = DeviceRegistry::embedded();
    for id in ids {
        // Transport type is a device-level property, TCC-safe. Read it
        // first and skip the built-in devices, which are never DJ
        // interfaces, so we never touch the name / channel-count of the
        // built-in mic. Not every other bus: Pioneer's DJM-250MK2 driver
        // presents the mixer as Virtual, and with only external buses
        // let through, its registry entry was never read and PERF stayed
        // greyed out with the mixer plugged in (2026-11-28).
        let Ok(transport) = get_device_transport_type(id) else {
            continue;
        };
        let kind = transport_kind_of(transport);
        if kind == TransportKind::BuiltIn {
            continue;
        }
        // OUTPUT-scope channel count + device name are both TCC-safe
        // (output-scope reads never wake the mic permission). The
        // classifier accepts on `external + out>=4` OR registry match —
        // the same rule `list_output_devices` applies.
        let out_ch = device_channel_count(id, kAudioObjectPropertyScopeOutput).unwrap_or(0);
        let name = get_device_name(id).unwrap_or_default();
        if is_performance_interface(&name, kind, out_ch, registry) {
            return true;
        }
    }
    sl1::plugged_in().is_some()
}

/// Enumerate every CoreAudio device that classifies into one of the
/// two categories Dub cares about (PRD §3): a Performance interface
/// or the built-in output.
///
/// Hard-filtered. Devices that fail the classifier (built-in mic,
/// iPhone Continuity mic, Camo / Teams / Loopback virtual devices,
/// Bluetooth headphones, aggregates, etc.) are dropped entirely.
/// Anything in `devices.toml`'s `[[denylist]]` is also dropped even
/// when the heuristic would otherwise accept it.
///
/// This is the unified source the CLI's `list-inputs` / `list-outputs`,
/// the FFI's `list_audio_devices`, and the Swift picker should consume.
/// The legacy [`list_input_devices`] still exists for backward
/// compatibility with the M5.2 input-only callers but is otherwise
/// superseded by this function.
///
/// # Errors
/// Returns [`AudioError::Device`] only when CoreAudio enumeration
/// itself fails. Per-device property errors are silently skipped so a
/// single misbehaving driver does not blank the whole list.
pub fn list_audio_devices() -> Result<Vec<AudioDevice>, AudioError> {
    let ids = get_audio_device_ids_for_scope(Scope::Global)
        .map_err(|e| AudioError::Device(format!("enumerating audio devices: {e}")))?;
    let registry = DeviceRegistry::embedded();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let Ok(name) = get_device_name(id) else {
            continue;
        };
        let Ok(transport) = get_device_transport_type(id) else {
            continue;
        };
        let kind = transport_kind_of(transport);
        let in_ch = device_channel_count(id, kAudioObjectPropertyScopeInput).unwrap_or(0);
        let out_ch = device_channel_count(id, kAudioObjectPropertyScopeOutput).unwrap_or(0);
        let Some(category) = classify(&name, kind, out_ch, registry) else {
            continue;
        };
        let uid = get_string_property(id, kAudioDevicePropertyDeviceUID).unwrap_or_default();
        let manufacturer = get_string_property(id, kAudioObjectPropertyManufacturer)
            .filter(|s| !s.is_empty() && s != "Unknown Manufacturer");
        out.push(AudioDevice {
            uid,
            name,
            manufacturer,
            input_channels: in_ch,
            output_channels: out_ch,
            category,
        });
    }
    add_sl1(&mut out, sl1::CHANNELS);
    Ok(out)
}

/// Enumerate classified devices **without ever reading input-scope
/// HAL properties**, so it is safe to call in Prep mode and from the
/// device-hot-plug listener without waking the microphone-permission
/// (TCC) prompt.
///
/// This is the Prep-mode and auto-detect sibling of [`list_audio_devices`].
/// It probes transport type, OUTPUT-scope channel count, device name,
/// UID, and manufacturer — none of which touch the mic-permission path
/// — and classifies on `(name, transport, output_channels)`. Devices
/// with zero output channels (the built-in mic, the iPhone Continuity
/// mic, pure-input aggregates) are skipped before their name is even
/// read, so the built-in mic never enters the probe.
///
/// Every other output with a stereo pair is in the list too, as
/// [`DeviceCategory::OtherOutput`](crate::DeviceCategory::OtherOutput).
///
/// The returned [`AudioDevice`] values always report `input_channels =
/// 0`: this function deliberately does not know a device's input
/// width. Performance-mode callers that need the real input layout use
/// the registry routing ([`DeviceRegistry::performance_routing`]) or
/// the full [`list_audio_devices`] (acceptable there because Performance
/// mode has already requested mic permission).
///
/// # Errors
/// Returns [`AudioError::Device`] only when CoreAudio enumeration
/// itself fails. Per-device property errors are silently skipped.
pub fn list_output_devices() -> Result<Vec<AudioDevice>, AudioError> {
    let ids = get_audio_device_ids_for_scope(Scope::Global)
        .map_err(|e| AudioError::Device(format!("enumerating audio devices: {e}")))?;
    let registry = DeviceRegistry::embedded();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let Ok(transport) = get_device_transport_type(id) else {
            continue;
        };
        let kind = transport_kind_of(transport);
        // OUTPUT-scope read only. A 0-output device cannot be an output
        // target nor a DJ interface, and skipping it here means we
        // never read the built-in mic's name.
        let out_ch = device_channel_count(id, kAudioObjectPropertyScopeOutput).unwrap_or(0);
        if out_ch == 0 {
            continue;
        }
        let Ok(name) = get_device_name(id) else {
            continue;
        };
        let Some(category) = classify_output(&name, kind, out_ch, registry) else {
            continue;
        };
        let uid = get_string_property(id, kAudioDevicePropertyDeviceUID).unwrap_or_default();
        let manufacturer = get_string_property(id, kAudioObjectPropertyManufacturer)
            .filter(|s| !s.is_empty() && s != "Unknown Manufacturer");
        out.push(AudioDevice {
            uid,
            name,
            manufacturer,
            input_channels: 0,
            output_channels: out_ch,
            category,
        });
    }
    add_sl1(&mut out, 0);
    Ok(out)
}

/// Query the system's current default *input* device (System Settings
/// → Sound → Input). Mirror of [`query_default_output`].
///
/// # Errors
/// Returns [`AudioError::Device`] if no default input is configured or
/// any HAL property cannot be queried.
pub fn query_default_input() -> Result<InputDeviceInfo, AudioError> {
    let id = get_default_device_id(true)
        .ok_or_else(|| AudioError::Device("no default input device configured".to_string()))?;
    device_info_for_input(id)
}

fn device_info_for_input(id: AudioObjectID) -> Result<InputDeviceInfo, AudioError> {
    let name = get_device_name(id)
        .map_err(|e| AudioError::Device(format!("get_device_name({id}): {e}")))?;
    let buffer_frames = get_buffer_frame_size(id)?;
    let buffer_frame_range = get_buffer_frame_size_range(id)?;
    // Hardware nominal SR — the only rate input callbacks will fire at.
    // (Querying via the AU returns the AU's internal default of 44.1 kHz,
    // not the device's actual rate. See `get_device_nominal_sample_rate`.)
    let sr = get_device_nominal_sample_rate(id)?;
    let channels = device_channel_count(id, kAudioObjectPropertyScopeInput).unwrap_or(2);
    #[allow(clippy::cast_possible_truncation)]
    Ok(InputDeviceInfo {
        name,
        sample_rate: sr as f32,
        channels,
        buffer_frames,
        buffer_frame_range,
    })
}

/// Configuration for opening an [`AudioInput`].
#[derive(Debug, Clone)]
pub struct InputOptions {
    /// Pick the device by name (substring match, case-insensitive).
    /// `None` → use the system's current default input.
    pub device_name: Option<String>,
    /// Number of channels to open. Defaults to 2 — the natural fit
    /// for stereo timecode (Serato CV02, Traktor MK2). Devices with
    /// more channels (SL3 has 6) will hand us the first `channels`
    /// of them.
    pub channels: u32,
    /// Request a specific device buffer size, or `None` to use the
    /// device's current value.
    pub buffer_frames: Option<u32>,
    /// As [`OutputOptions::at_most_frames`].
    pub at_most_frames: Option<u32>,
    /// Override the sample rate the input AudioUnit is opened at.
    /// `None` → use the device's current SR. Mismatches between this
    /// and the device's native SR will cause CoreAudio to insert a
    /// sample-rate converter; for timecode work we want exact device
    /// SR (no SRC) so leave this `None` in v1.
    pub sample_rate: Option<f32>,
    /// Capacity of the internal audio→consumer ringbuf, in **frames**
    /// (one frame = `channels` interleaved samples). The default of
    /// 0.5 s of stereo at 96 kHz = 48 000 frames is enough that a
    /// reasonably-scheduled consumer thread won't drop samples.
    pub ringbuf_frames: usize,
    /// Optional **device → output** channel mapping (0-based device
    /// channel indices). When `Some`, exactly `channels` entries are
    /// expected; entry `i` selects which physical input channel of
    /// the device feeds slot `i` of our interleaved output buffer.
    /// `-1` silences a slot.
    ///
    /// Real-world need: the Serato SL3 is a 6-input device with the
    /// turntable A pair on channels 3-4 (1-based) and turntable B on
    /// 5-6. Without this map, `dub capture` would record the unused
    /// aux/mic pair on channels 1-2. With `channel_map = Some(vec![2, 3])`
    /// (0-based for ch 3-4) the AU delivers exactly turntable A as a
    /// stereo pair, which is what the timecode decoder expects.
    ///
    /// `None` keeps the device's default identity mapping, where AU
    /// output channels [0..channels) are taken straight from device
    /// input channels [0..channels) — fine for a 2-channel mic.
    pub channel_map: Option<Vec<i32>>,
    /// **M5.6**: split the incoming interleaved-`channels` stream
    /// into N independent stereo ringbuffers, one per `(l, r)` pair.
    /// Each entry names the 0-based logical AU channels that form
    /// that pair's L and R; the IOProc demuxes per-frame and pushes
    /// 2 samples per pair into separate SPSC rings.
    ///
    /// Required for two-deck timecode (M5.6): SL3 input is opened
    /// 4-channel via `channel_map = [2,3,4,5]` (= device ch 3..6),
    /// then `output_pairs = [(0, 1), (2, 3)]` gives deck A pair 0
    /// and deck B pair 1. Each pair's consumer goes to its own
    /// `Engine::attach_timecode_input(deck_idx, ...)`.
    ///
    /// `None` and `Some(vec![(0, 1)])` are equivalent: a single
    /// stereo pair from the first two channels (= the M5.2 / M5.3
    /// behaviour). Constraints: `l != r`, both `< channels`.
    pub output_pairs: Option<Vec<(u32, u32)>>,
    /// Go on counting in here what never arrived
    /// ([`AudioInput::lost_frames`]): a recording outlives the interface
    /// being opened again, and keeps reading the one count.
    pub lost_frames: Option<Arc<AtomicU64>>,
}

impl Default for InputOptions {
    fn default() -> Self {
        Self {
            device_name: None,
            channels: 2,
            buffer_frames: None,
            at_most_frames: None,
            sample_rate: None,
            ringbuf_frames: 48_000,
            channel_map: None,
            output_pairs: None,
            lost_frames: None,
        }
    }
}

/// What an [`AudioInput`] listens to.
enum InputUnit {
    CoreAudio(AudioUnit),
    /// `None` once stopped.
    Sl1(Option<sl1::Ears>),
}

impl InputUnit {
    fn stop(&mut self) -> Result<(), coreaudio::Error> {
        match self {
            Self::CoreAudio(unit) => unit.stop()?,
            Self::Sl1(ears) => drop(ears.take()),
        }
        Ok(())
    }
}

/// The consumer ends of an input's rings, one per pair.
type PairRings = Vec<Option<HeapCons<f32>>>;

/// A live audio input: pulls samples from CoreAudio's input IOProc into
/// a ringbuf consumed by [`AudioInput::read_into`]. Mirror of
/// [`AudioOutput`] in design and lifetime semantics — dropping the
/// `AudioInput` stops the unit and reclaims the resources.
///
/// The audio thread is sacred: the IOProc callback only `try_push`es
/// into the ringbuf and increments two atomic counters. No allocation,
/// no locks, no transcendentals.
pub struct AudioInput {
    unit: InputUnit,
    /// Per-pair consumer ends of the IOProc → consumer ringbufs. One
    /// stereo SPSC ring per `output_pairs` entry; the IOProc demuxes
    /// the interleaved-`channels` device stream into these rings.
    /// Each `Some` until the caller takes it via
    /// [`AudioInput::take_consumer`] / [`AudioInput::take_consumer_pair`]
    /// (used to plumb the input into the engine for M5.3 / M5.6
    /// timecode wiring). After taking, the corresponding
    /// `read_into_pair` returns 0. Dropping the `AudioInput` always
    /// stops the AudioUnit, regardless of which consumers were taken.
    ///
    /// Single-pair mode (M5.2 / M5.3 / M5.4 backward compat): `rxs`
    /// has length 1; `rxs[0]` is the legacy stereo consumer and
    /// `take_consumer()` / `read_into()` / `available()` operate on
    /// it without the caller ever needing to know about pair indices.
    rxs: PairRings,
    callback_count: Arc<AtomicU64>,
    overflow_count: Arc<AtomicU64>,
    /// See [`AudioInput::lost_frames`].
    lost_frames: Arc<AtomicU64>,
    /// Frames the callbacks were handed.
    frames: Arc<AtomicU64>,
    /// See [`AudioInput::openings`].
    openings: u32,
    sample_rate: f32,
    channels: u32,
    buffer_frames: u32,
    device_name: String,
}

impl AudioInput {
    /// Open the default input device with default options.
    ///
    /// # Errors
    /// See [`AudioInput::start_with_options`].
    pub fn start() -> Result<Self, AudioError> {
        Self::start_with_options(&InputOptions::default())
    }

    /// Open an input device with explicit options.
    ///
    /// Blocks for a moment after the device has started, to see that it
    /// brings sound at the speed it is played, and opens it again if not
    /// (see `in_step`). Everything else on the same device shares its
    /// clock, so open the input before the output.
    ///
    /// # Errors
    /// Returns [`AudioError::Device`] if the device cannot be opened,
    /// the requested format cannot be set, the buffer size cannot be
    /// applied, or the input callback cannot be installed.
    pub fn start_with_options(opts: &InputOptions) -> Result<Self, AudioError> {
        let on_sl1 = opts
            .device_name
            .as_deref()
            .is_some_and(|name| resolve_input_device(Some(name)).is_err() && names_sl1(name));
        if on_sl1 {
            return Self::open_sl1(opts);
        }
        let mut openings = 1;
        loop {
            let started = Instant::now();
            let mut input = Self::open(opts)?;
            input.openings = openings;
            if openings == MOST_OPENINGS || input.comes_in_step() {
                return Ok(input);
            }
            openings += 1;
            // Its driver has told the time once more by then, and the next
            // opening starts from a time that is right.
            std::thread::sleep(CLOCK_TOLD.saturating_sub(started.elapsed()));
        }
    }

    /// Watch the stream for a moment. One that has not brought anything yet
    /// has nothing to judge and passes.
    fn comes_in_step(&self) -> bool {
        const LOOK: Duration = Duration::from_millis(5);
        let opened = Instant::now();
        while self.callback_count() == 0 {
            if opened.elapsed() > FIRST_SOUND {
                return true;
            }
            std::thread::sleep(LOOK);
        }
        let so_far = || {
            (
                self.frames.load(Ordering::Relaxed),
                self.lost_frames.load(Ordering::Relaxed),
            )
        };
        let (watched, (frames, lost)) = (Instant::now(), so_far());
        let blocks = f64::from(CLOCK_BLOCKS * self.buffer_frames) / f64::from(self.sample_rate);
        std::thread::sleep(CLOCK_WATCHED.max(Duration::from_secs_f64(blocks)));
        let (frames_now, lost_now) = so_far();
        in_step(
            frames_now - frames,
            lost_now - lost,
            watched.elapsed(),
            self.sample_rate,
        )
    }

    /// How often the device was opened before it ran in step: 1 as a rule.
    #[must_use]
    pub fn openings(&self) -> u32 {
        self.openings
    }

    /// One opening of [`Self::start_with_options`].
    // Linear HAL setup pipeline: resolve device → set format → set
    // channel map → initialize → set buffer → build N stereo rings →
    // install IOProc → start. Splitting it would just hide the
    // ordering invariants (e.g. channel_map must be applied *before*
    // initialize, the IOProc closure must capture the producers
    // *after* they're built). M5.6 added ~30 lines for the multi-pair
    // ringbuf creation and validation; the function is still a
    // straight-line setup, not a tangle.
    #[allow(clippy::too_many_lines)]
    fn open(opts: &InputOptions) -> Result<Self, AudioError> {
        let device_id = resolve_input_device(opts.device_name.as_deref())?;
        let device_name =
            get_device_name(device_id).unwrap_or_else(|_| format!("<device {device_id}>"));

        // Sample-rate gauntlet — the load-bearing fix for "0 callbacks
        // and no error" on macOS HAL input. CoreAudio will silently
        // refuse to deliver any input data if the AudioUnit's stream
        // format SR ≠ the device's hardware nominal SR. So:
        //
        //   1. Query the device's actual hardware SR (NOT the AU's
        //      internal default, which a freshly-created HALOutput
        //      reports as 44.1 kHz regardless of hardware).
        //   2. If the caller requested a specific SR that differs,
        //      tell the device to switch via `set_device_sample_rate`
        //      (synchronous — blocks until the rate listener fires).
        //   3. Use the device's now-actual SR as the AU stream format
        //      SR. They're guaranteed equal at this point.
        //
        // We do this BEFORE creating the input AudioUnit so the AU
        // is born already in sync with the device.
        let device_sr = get_device_nominal_sample_rate(device_id)?;
        if let Some(requested) = opts.sample_rate {
            if (f64::from(requested) - device_sr).abs() > 0.5 {
                set_device_sample_rate(device_id, f64::from(requested)).map_err(|e| {
                    AudioError::Device(format!(
                        "set_device_sample_rate({device_name} -> {requested} Hz): {e:?}"
                    ))
                })?;
            }
        }
        let device_sr = get_device_nominal_sample_rate(device_id)?;
        #[allow(clippy::cast_possible_truncation)]
        let sample_rate = device_sr as f32;

        // Use the *uninitialized* helper so we can set the stream
        // format before `AudioUnitInitialize`. Setting the format on
        // an already-initialized unit appears to succeed but doesn't
        // always re-arm the IOProc; the safe sequence is set-then-init.
        let mut audio_unit = audio_unit_from_device_id_uninitialized(device_id, true)
            .map_err(|e| AudioError::Device(format!("audio_unit_from_device_id: {e}")))?;

        let channels = opts.channels.max(1);
        let format = StreamFormat {
            sample_rate: f64::from(sample_rate),
            sample_format: SampleFormat::F32,
            flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            channels,
        };
        // For an input-only HAL unit, the stream format goes on the
        // *Output* scope of the *Input* element (see comment block at
        // the top of this section).
        let asbd = format.to_asbd();
        audio_unit
            .set_property(
                kAudioUnitProperty_StreamFormat,
                Scope::Output,
                Element::Input,
                Some(&asbd),
            )
            .map_err(|e| AudioError::Device(format!("set_stream_format(input): {e}")))?;

        // Optional channel map: tell the AU which physical device input
        // channels feed each slot of our interleaved output buffer.
        // Required to capture turntable A from an SL3 (channels 3-4)
        // instead of the unused mic/aux pair on channels 1-2. Must be
        // set BEFORE `initialize()` — the property is honoured by the
        // input element's reformatter at init time.
        if let Some(map) = &opts.channel_map {
            if map.len() != channels as usize {
                return Err(AudioError::Device(format!(
                    "channel_map has {} entries but format has {channels} channels",
                    map.len(),
                )));
            }
            set_input_channel_map(&audio_unit, map)?;
        }

        audio_unit
            .initialize()
            .map_err(|e| AudioError::Device(format!("audio_unit.initialize(input): {e}")))?;

        if let Some(req) = opts.buffer_frames {
            set_buffer_frame_size(device_id, req)?;
        }
        keep_buffer_small(device_id, opts.at_most_frames);
        let buffer_frames = get_buffer_frame_size(device_id)?;

        let pairs = output_pairs(opts, channels)?;
        let (mut txs, rxs) = pair_rings(pairs.len(), opts.ringbuf_frames);

        let callback_count = Arc::new(AtomicU64::new(0));
        let overflow_count = Arc::new(AtomicU64::new(0));
        let cb_count = callback_count.clone();
        let of_count = overflow_count.clone();
        let lost_frames = opts.lost_frames.clone().unwrap_or_default();
        let lost = lost_frames.clone();
        let mut clock = StreamClock::default();
        let frames = Arc::new(AtomicU64::new(0));
        let brought = frames.clone();

        // Capture into the closure: the producers (one per pair),
        // the channels-per-frame (= AU's logical interleave width),
        // and the pair offsets. All `Copy` or `Send` enough to live
        // in the IOProc closure.
        let channels_us = channels as usize;
        let pairs_for_cb = pairs.clone();

        audio_unit
            .set_input_callback(move |args: InputCallbackArgs| {
                cb_count.fetch_add(1, Ordering::Relaxed);
                brought.fetch_add(args.num_frames as u64, Ordering::Relaxed);
                let missed = clock.missed(&args.time_stamp, args.num_frames);
                if missed > 0 {
                    lost.fetch_add(missed, Ordering::Relaxed);
                }
                let overflow =
                    push_demuxed_frames(args.data.buffer, channels_us, &pairs_for_cb, &mut txs);
                if overflow {
                    of_count.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            })
            .map_err(|e| AudioError::Device(format!("set_input_callback: {e}")))?;

        start_audio_unit_with_retry(&mut audio_unit, "input")?;

        Ok(Self {
            unit: InputUnit::CoreAudio(audio_unit),
            rxs,
            callback_count,
            overflow_count,
            lost_frames,
            frames,
            openings: 1,
            sample_rate,
            channels,
            buffer_frames,
            device_name,
        })
    }

    /// The same from an SL 1, which no CoreAudio device stands for. Its
    /// buffer and its rate are what they are.
    fn open_sl1(opts: &InputOptions) -> Result<Self, AudioError> {
        if let Some(rate) = opts.sample_rate {
            if (rate - sl1::SAMPLE_RATE).abs() > 0.5 {
                return Err(AudioError::SampleRateMismatch {
                    engine_sr: rate,
                    device_sr: sl1::SAMPLE_RATE,
                });
            }
        }
        let channels = opts.channels.max(1);
        if let Some(map) = &opts.channel_map {
            check_channel_map(map, channels)?;
        }
        let socket = |channel: u32| match &opts.channel_map {
            Some(map) => u32::try_from(map[channel as usize]).unwrap_or(u32::MAX),
            None => channel,
        };
        let pairs: Vec<(u32, u32)> = output_pairs(opts, channels)?
            .into_iter()
            .map(|(l, r)| (socket(l), socket(r)))
            .collect();
        let (txs, rxs) = pair_rings(pairs.len(), opts.ringbuf_frames);
        let callback_count = Arc::new(AtomicU64::new(0));
        let overflow_count = Arc::new(AtomicU64::new(0));
        let frames = Arc::new(AtomicU64::new(0));
        let lost_frames = opts.lost_frames.clone().unwrap_or_default();
        let ears = sl1::Ears::open(
            pairs.into_iter().zip(txs).collect(),
            sl1::InputCounts {
                callbacks: Arc::clone(&callback_count),
                frames: Arc::clone(&frames),
                lost: Arc::clone(&lost_frames),
                overflows: Arc::clone(&overflow_count),
            },
        )?;
        Ok(Self {
            unit: InputUnit::Sl1(Some(ears)),
            rxs,
            callback_count,
            overflow_count,
            lost_frames,
            frames,
            openings: 1,
            sample_rate: sl1::SAMPLE_RATE,
            channels,
            buffer_frames: sl1::BUFFER_FRAMES,
            device_name: sl1::NAME.to_owned(),
        })
    }

    /// Drain available samples from pair 0 (legacy single-pair) into
    /// `dst` (interleaved stereo). Returns the number of samples
    /// actually copied (≤ `dst.len()`); a partial fill simply means
    /// the device hasn't produced enough data yet, not an error.
    ///
    /// `dst.len()` should be a multiple of 2 for the caller's life
    /// to be easy (each pair is stereo). Returns 0 if pair 0's
    /// consumer was previously moved out via [`Self::take_consumer`]
    /// or [`Self::take_consumer_pair`].
    ///
    /// Equivalent to `read_into_pair(0, dst)`. Use the indexed form
    /// for M5.6 two-deck mode where pair 1 is deck B's input.
    pub fn read_into(&mut self, dst: &mut [f32]) -> usize {
        self.read_into_pair(0, dst)
    }

    /// Drain available stereo samples from pair `idx` into `dst`.
    /// Returns 0 if `idx` is out of range or that pair's consumer
    /// has been taken.
    pub fn read_into_pair(&mut self, idx: usize, dst: &mut [f32]) -> usize {
        self.rxs
            .get_mut(idx)
            .and_then(|slot| slot.as_mut().map(|rx| rx.pop_slice(dst)))
            .unwrap_or(0)
    }

    /// Number of stereo pairs configured via
    /// [`InputOptions::output_pairs`]. Single-pair mode (the M5.2 /
    /// M5.3 / M5.4 default) returns 1; M5.6 two-deck mode returns 2.
    #[must_use]
    pub fn pair_count(&self) -> usize {
        self.rxs.len()
    }

    /// Move pair 0's consumer out of this `AudioInput`. Used by the
    /// M5.3 timecode-deck wiring to hand the consumer to
    /// `dub_engine::Engine::attach_timecode_input`, which then runs
    /// the decoder on the audio thread directly.
    ///
    /// After this, [`Self::read_into`] returns 0 forever (the
    /// engine owns the consumer; only one reader is sound on an
    /// SPSC ring). The `AudioInput` itself stays alive on the main
    /// thread to keep the AudioUnit running and to surface
    /// `callback_count` / `overflow_count` to the UI; dropping it
    /// stops the device.
    ///
    /// Equivalent to `take_consumer_pair(0)`. For M5.6 two-deck
    /// mode, call `take_consumer_pair(1)` to get deck B's consumer.
    pub fn take_consumer(&mut self) -> Option<HeapCons<f32>> {
        self.take_consumer_pair(0)
    }

    /// Move pair `idx`'s consumer out of this `AudioInput`. Returns
    /// `None` if `idx` is out of range or that pair was already
    /// taken. Used by M5.6 two-deck timecode to attach pair 0 to
    /// engine deck 0 and pair 1 to engine deck 1.
    pub fn take_consumer_pair(&mut self, idx: usize) -> Option<HeapCons<f32>> {
        self.rxs.get_mut(idx).and_then(Option::take)
    }

    /// Number of interleaved stereo samples currently buffered
    /// between the audio thread and pair 0's consumer. Divide by 2
    /// to get frames. Returns 0 if pair 0's consumer was taken.
    #[must_use]
    pub fn available(&self) -> usize {
        self.available_pair(0)
    }

    /// Per-pair version of [`Self::available`].
    #[must_use]
    pub fn available_pair(&self, idx: usize) -> usize {
        self.rxs
            .get(idx)
            .and_then(|slot| slot.as_ref().map(Observer::occupied_len))
            .unwrap_or(0)
    }

    /// IOProc callback count since [`AudioInput::start`]. Used by
    /// the CLI to verify the device actually started.
    #[must_use]
    pub fn callback_count(&self) -> u64 {
        self.callback_count.load(Ordering::Relaxed)
    }

    /// Total number of callbacks where the audio→consumer ringbuf
    /// ran out of headroom and dropped samples. **Should always be
    /// zero in correct usage.** Non-zero means the consumer thread
    /// is too slow or the ringbuf is too small.
    #[must_use]
    pub fn overflow_count(&self) -> u64 {
        self.overflow_count.load(Ordering::Relaxed)
    }

    /// Frames the device played past us: the driver's clock ran on between
    /// two callbacks because the Mac was too busy to take a buffer. A
    /// shared counter, so a rip can add its own losses to it and mark
    /// where it moves.
    #[must_use]
    pub fn lost_frames(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.lost_frames)
    }

    /// Sample rate of the input stream as configured (Hz).
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Number of interleaved channels arriving from the device.
    #[must_use]
    pub fn channels(&self) -> u32 {
        self.channels
    }

    /// Device buffer size in frames per IOProc callback.
    #[must_use]
    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }

    /// Human-readable name of the bound device.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// One-way capture latency = `buffer_frames / sample_rate`. Does
    /// not include cable/ADC latency that's invisible to software.
    #[must_use]
    pub fn latency_seconds(&self) -> f64 {
        f64::from(self.buffer_frames) / f64::from(self.sample_rate)
    }

    /// Stop the AudioUnit explicitly. `Drop` does this too.
    ///
    /// # Errors
    /// Returns [`AudioError::Device`] if CoreAudio refuses to stop.
    pub fn stop(&mut self) -> Result<(), AudioError> {
        self.unit
            .stop()
            .map_err(|e| AudioError::Device(format!("audio_unit.stop (input): {e}")))
    }
}

impl Drop for AudioInput {
    fn drop(&mut self) {
        let _ = self.unit.stop();
    }
}

/// The stereo pairs an input hands out (M5.6). `None` and
/// `Some(vec![(0, 1)])` are equivalent: one pair from the first two
/// channels, the single-deck case.
fn output_pairs(opts: &InputOptions, channels: u32) -> Result<Vec<(u32, u32)>, AudioError> {
    let pairs: Vec<(u32, u32)> = match opts.output_pairs.as_ref() {
        None => vec![(0, 1)],
        Some(p) if p.is_empty() => {
            return Err(AudioError::Device(
                "InputOptions.output_pairs is Some([]); use None for the default \
                 single stereo pair, or pass at least one (l, r) pair"
                    .to_string(),
            ))
        }
        Some(p) => p.clone(),
    };
    for (idx, &(l, r)) in pairs.iter().enumerate() {
        if l >= channels || r >= channels {
            return Err(AudioError::Device(format!(
                "output_pairs[{idx}] = ({l}, {r}) but only {channels} channels are open"
            )));
        }
        if l == r {
            return Err(AudioError::Device(format!(
                "output_pairs[{idx}] = ({l}, {r}): L and R must be different channels \
                 (a stereo pair from the same mono channel is almost always a bug)"
            )));
        }
    }
    Ok(pairs)
}

/// A ring for each pair, from the audio thread to whoever reads. Each holds
/// `frames` stereo frames, whatever the device's channel count.
fn pair_rings(pairs: usize, frames: usize) -> (Vec<ringbuf::HeapProd<f32>>, PairRings) {
    let capacity = frames.saturating_mul(2).max(1);
    (0..pairs)
        .map(|_| {
            let (tx, rx) = HeapRb::<f32>::new(capacity).split();
            (tx, Some(rx))
        })
        .unzip()
}

/// Resolve a user-supplied device specifier to an input-capable
/// `AudioObjectID`.
///
/// `None` → system's default input. `Some(query)` → exact match first
/// (via `coreaudio-rs::get_device_id_from_name`), then case-insensitive
/// substring across input-capable devices only. We do the substring
/// search ourselves because `Scope::Input` filtering in coreaudio-rs
/// 0.14 does not actually filter by scope; see `list_input_devices`.
fn resolve_input_device(query: Option<&str>) -> Result<AudioObjectID, AudioError> {
    let Some(query) = query else {
        return get_default_device_id(true)
            .ok_or_else(|| AudioError::Device("no default input device configured".to_string()));
    };
    if let Some(id) = get_device_id_from_name(query, true) {
        return Ok(id);
    }
    let needle = query.to_lowercase();
    let ids = get_audio_device_ids_for_scope(Scope::Global)
        .map_err(|e| AudioError::Device(format!("enumerating audio devices: {e}")))?;
    for id in ids {
        if !get_audio_device_supports_scope(id, Scope::Input).unwrap_or(false) {
            continue;
        }
        if let Ok(name) = get_device_name(id) {
            if name.to_lowercase().contains(&needle) {
                return Ok(id);
            }
        }
    }
    Err(AudioError::Device(format!(
        "no input device matching '{query}'"
    )))
}

/// Apply an input channel map to an open AudioUnit.
///
/// `coreaudio_rs::AudioUnit::set_property::<T>` requires `T: Sized`, so
/// it can't carry a slice payload — we drop into the FFI directly.
/// The map must be sized exactly to the AU's input-element output
/// channel count (i.e. the `channels` field of the stream format we
/// just installed). Each entry is a 0-based device input channel index
/// or `-1` to mute that slot.
fn set_input_channel_map(au: &AudioUnit, map: &[i32]) -> Result<(), AudioError> {
    let inner: RawAudioUnit = *au.as_ref();
    #[allow(clippy::cast_possible_truncation)]
    let size = std::mem::size_of_val(map) as u32;
    // SAFETY: `inner` is a live AudioComponentInstance owned by `au`
    // for the lifetime of this call (we hold a `&AudioUnit`); `map`
    // is a borrowed slice we don't outlive; the property writes
    // exactly `size` bytes from `in_data`. Returns OSStatus; non-zero
    // means CoreAudio rejected the map (wrong size, channel out of
    // range, or unit state didn't permit the change).
    let status = unsafe {
        AudioUnitSetProperty(
            inner,
            kAudioOutputUnitProperty_ChannelMap,
            Scope::Output as u32,
            Element::Input as u32,
            map.as_ptr().cast::<c_void>(),
            size,
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioUnitSetProperty(ChannelMap, len={}) failed: status {status}",
            map.len(),
        )));
    }
    Ok(())
}

/// Where a stream's own sample clock should be at the next callback.
#[derive(Debug, Default)]
struct StreamClock {
    next: Option<f64>,
}

impl StreamClock {
    /// Frames that never reached a callback between the last one and this.
    /// A clock that jumps back, or by more than a minute, has started over
    /// (the device changed underneath us) and says nothing. RT-safe.
    fn missed(&mut self, at: &AudioTimeStamp, frames: usize) -> u64 {
        const LONGEST: f64 = 192_000.0 * 60.0;
        if !at.mFlags.contains(AudioTimeStampFlags::SampleTimeValid) {
            self.next = None;
            return 0;
        }
        let gap = self.next.map_or(0.0, |next| at.mSampleTime - next);
        #[allow(clippy::cast_precision_loss)] // a buffer's worth
        let next = at.mSampleTime + frames as f64;
        self.next = Some(next);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        if (0.5..LONGEST).contains(&gap) {
            gap.round() as u64
        } else {
            0
        }
    }
}

/// An input is opened this often before Dub takes it as it comes.
const MOST_OPENINGS: u32 = 4;
/// How long a freshly opened input is watched: at least this, and at least
/// so many of its buffers.
const CLOCK_WATCHED: Duration = Duration::from_millis(100);
const CLOCK_BLOCKS: u32 = 8;
/// A driver that has brought nothing after this is judged later, by the app.
const FIRST_SOUND: Duration = Duration::from_millis(500);
/// An interface tells the Mac the time once per round of its buffer in the
/// driver, 0.34 s on an SL 3.
const CLOCK_TOLD: Duration = Duration::from_millis(450);

/// Whether a stream runs at the speed of the sound in it: `frames` arrived
/// and `lost` were skipped by its clock in `elapsed`.
///
/// The SL 3's driver starts its buffer where it last stopped. Stopped just
/// before the end, it tells the Mac of a full round after a few
/// milliseconds. The Mac takes the interface to be that much too fast, runs
/// ahead, and everything written is thrown away until real time has caught
/// up: 14.5 s without a sound on 2026-12-27, the meters moving.
fn in_step(frames: u64, lost: u64, elapsed: Duration, sample_rate: f32) -> bool {
    /// Wide, because a few buffers more or less are the timer's doing.
    const PACE: std::ops::Range<f64> = 0.5..2.0;
    const MOST_LOST: f64 = 0.2;
    let due = elapsed.as_secs_f64() * f64::from(sample_rate);
    #[allow(clippy::cast_precision_loss)] // a tenth of a second's worth
    let (frames, lost) = (frames as f64, lost as f64);
    PACE.contains(&((frames + lost) / due)) && lost < MOST_LOST * due
}

/// Demultiplex an interleaved-N IOProc frame buffer into per-pair
/// stereo SPSC ringbufs (M5.6 two-deck input).
///
/// `buf` is interleaved-`channels`. For each frame (= `channels`
/// samples), push (L, R) into each `pair`'s ringbuf, where the
/// L/R indices are 0-based logical AU channels (i.e., post
/// `kAudioOutputUnitProperty_ChannelMap`).
///
/// Returns `true` if any pair's ring was unable to accept both
/// samples — overflow is signalled once per callback (not per
/// pair, not per sample), keeping the `overflow_count` counter
/// meaningful as "how many callbacks lost data" rather than a
/// sample-loss tally. Same convention as the M5.2 single-pair
/// path so existing rt-audit traces stay comparable.
///
/// **RT-safety**: `push_slice` on `HeapProd` is lock-free (atomic
/// CAS on the head index). The inner loop is bounded by
/// `pairs.len()` (1 in single-pair mode, 2 in M5.6 two-deck mode);
/// on a typical 256-frame CoreAudio callback with 2 pairs that's
/// 512 push_slice calls of 2 samples each — measured well under
/// 50 µs / callback, comfortably inside the 5 ms budget at 256/48k.
///
/// Extracted from `AudioInput::start_with_options` so the demux
/// logic is unit-testable without standing up an audio device —
/// the IOProc is otherwise too coupled to CoreAudio to exercise
/// from a test.
fn push_demuxed_frames(
    buf: &[f32],
    channels: usize,
    pairs: &[(u32, u32)],
    txs: &mut [ringbuf::HeapProd<f32>],
) -> bool {
    let mut overflow = false;
    for frame in buf.chunks_exact(channels) {
        for (p_idx, &(l, r)) in pairs.iter().enumerate() {
            let pair_samples = [frame[l as usize], frame[r as usize]];
            let pushed = txs[p_idx].push_slice(&pair_samples);
            if pushed < 2 {
                overflow = true;
            }
        }
    }
    overflow
}

/// Install a channel map on the output AU (M5.5.2). Writes
/// `kAudioOutputUnitProperty_ChannelMap` with `Scope::Input,
/// Element::Output` (the AU's *input* scope is what receives our
/// render-callback samples; the *output* element is what sends them
/// to the device). Each entry is a 0-based device output channel
/// index, or `-1` to mute that slot.
///
/// Note the scope/element flip vs. [`set_input_channel_map`] — for
/// the input AU the channel map sits on `Scope::Output, Element::Input`
/// (data comes *from* the device's input element and is *output* by the
/// AU). For the output AU it's the mirror image.
fn set_output_channel_map(au: &AudioUnit, map: &[i32]) -> Result<(), AudioError> {
    let inner: RawAudioUnit = *au.as_ref();
    #[allow(clippy::cast_possible_truncation)]
    let size = std::mem::size_of_val(map) as u32;
    // SAFETY: `inner` is a live AudioComponentInstance owned by `au`
    // for this call; `map` is a borrowed slice; the property writes
    // exactly `size` bytes from `in_data`. Returns OSStatus; non-zero
    // means CoreAudio rejected the map.
    let status = unsafe {
        AudioUnitSetProperty(
            inner,
            kAudioOutputUnitProperty_ChannelMap,
            Scope::Input as u32,
            Element::Output as u32,
            map.as_ptr().cast::<c_void>(),
            size,
        )
    };
    if status != 0 {
        return Err(AudioError::Device(format!(
            "AudioUnitSetProperty(ChannelMap, output, len={}) failed: status {status}",
            map.len(),
        )));
    }
    Ok(())
}

/// Total channel count of a device on a given scope (input or output),
/// queried via the HAL property `kAudioDevicePropertyStreamConfiguration`.
///
/// This is the **physical** channel count of the device for the given
/// scope: 6 for an SL3 (both in and out), 4 for a Traktor Audio 6 (or
/// 6 in some driver modes), 2 for a built-in MacBook mic / speakers.
/// It is **not** the same as `AudioUnit::input_stream_format().channels`,
/// which reports the AU's own (configurable) output count and defaults
/// to 2 regardless of hardware. We need the physical count so the user
/// can see "SL 3 outputs=6" in `dub list-outputs` (M5.5.2) and
/// confidently route deck audio to physical pairs.
///
/// Implementation: the property returns an `AudioBufferList`. We sum
/// `mNumberChannels` across all of its `mBuffers[]` entries.
///
/// `scope` is `kAudioObjectPropertyScopeInput` for input channels,
/// `kAudioObjectPropertyScopeOutput` for output channels.
fn device_channel_count(device: AudioObjectID, scope: u32) -> Option<u32> {
    let address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreamConfiguration,
        mScope: scope,
        mElement: kAudioObjectPropertyElementWildcard,
    };
    let mut data_size: u32 = 0;
    // SAFETY: address lives on the stack; we only read into data_size,
    // which we own; null qualifier is valid for this selector.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut data_size),
        )
    };
    if status != 0 || data_size == 0 {
        return None;
    }
    // Allocate as `Vec<u64>` to guarantee 8-byte alignment for the
    // AudioBufferList cast (mNumberBuffers is u32, mBuffers contains
    // pointers — natural alignment 8 on 64-bit). We round up to the
    // next u64 worth of bytes.
    let n_u64 = (data_size as usize).div_ceil(std::mem::size_of::<u64>());
    let mut buf: Vec<u64> = vec![0_u64; n_u64];
    let buf_ptr = buf.as_mut_ptr().cast::<c_void>();
    // SAFETY: buf is at least `data_size` bytes (rounded up) and
    // 8-byte aligned, satisfying AudioBufferList layout.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            NonNull::from(&address),
            0,
            ptr::null(),
            NonNull::from(&mut data_size),
            NonNull::new(buf_ptr).unwrap(),
        )
    };
    if status != 0 {
        return None;
    }
    let list = buf.as_ptr().cast::<AudioBufferList>();
    // SAFETY: the kernel populated `*list` with a valid AudioBufferList
    // whose `mNumberBuffers` and trailing `mBuffers[]` fit within the
    // bytes we passed (CoreAudio decreases data_size to the actual
    // size, which we don't shrink past — buf still owns enough memory).
    let total = unsafe {
        let n_buffers = (*list).mNumberBuffers as usize;
        // `mBuffers` is declared as length-1 in the C header but the
        // kernel writes a flexible array past it; index by raw pointer
        // arithmetic from mBuffers[0].
        let first = (*list).mBuffers.as_ptr();
        let mut total: u32 = 0;
        for i in 0..n_buffers {
            total += (*first.add(i)).mNumberChannels;
        }
        total
    };
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_audio::{
        kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeAirPlay,
        kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBuiltIn,
        kAudioDeviceTransportTypeFireWire, kAudioDeviceTransportTypeHDMI,
        kAudioDeviceTransportTypePCI, kAudioDeviceTransportTypeThunderbolt,
        kAudioDeviceTransportTypeUSB, kAudioDeviceTransportTypeUnknown,
        kAudioDeviceTransportTypeVirtual,
    };
    use ringbuf::traits::{Consumer, Split};
    use ringbuf::HeapRb;

    /// A block the Mac was too busy to take shows only as a jump in the
    /// driver's own clock; a clock that starts over is not one.
    #[test]
    fn frames_the_device_played_past_us_are_counted() {
        fn at(sample: f64) -> AudioTimeStamp {
            // SAFETY: a plain C struct of numbers, valid as all zeros.
            let mut t: AudioTimeStamp = unsafe { mem::zeroed() };
            t.mSampleTime = sample;
            t.mFlags = AudioTimeStampFlags::SampleTimeValid;
            t
        }
        let mut clock = StreamClock::default();
        assert_eq!(clock.missed(&at(5_000.0), 512), 0, "the first says nothing");
        assert_eq!(clock.missed(&at(5_512.0), 512), 0);
        assert_eq!(clock.missed(&at(7_048.0), 512), 1_024);
        assert_eq!(clock.missed(&at(7_560.0), 512), 0, "counted once");
        assert_eq!(clock.missed(&at(0.0), 512), 0, "the clock started over");
        assert_eq!(clock.missed(&at(512.0), 512), 0);
        assert_eq!(clock.missed(&at(1.0e9), 512), 0, "a new clock, not a loss");
        let mut unmarked = at(2.0e9);
        unmarked.mFlags = AudioTimeStampFlags::NothingValid;
        assert_eq!(clock.missed(&unmarked, 512), 0);
        assert_eq!(clock.missed(&at(9_000.0), 512), 0);
    }

    #[test]
    fn a_stream_that_runs_away_or_falls_apart_is_out_of_step() {
        let tenth = Duration::from_millis(100);
        assert!(in_step(4_800, 0, tenth, 48_000.0));
        assert!(in_step(3_584, 0, tenth, 48_000.0), "two buffers late");
        assert!(in_step(4_608, 512, tenth, 48_000.0), "one buffer lost");
        // The SL 3 on 2026-12-27: 42.7 times too fast, heard or skipped.
        assert!(!in_step(204_800, 0, tenth, 48_000.0));
        assert!(!in_step(2_048, 202_752, tenth, 48_000.0));
        // And after it: at the right speed, half of it thrown away.
        assert!(!in_step(2_560, 2_560, tenth, 48_000.0));
        assert!(!in_step(0, 0, tenth, 48_000.0), "it brought nothing");
    }

    #[test]
    fn an_engine_comes_home_when_its_callback_is_freed() {
        let (home, back) = mpsc::channel();
        let loan = EngineOnLoan {
            engine: Some(Box::new(Engine::new(48_000.0, 256))),
            home,
        };
        let callback: Box<dyn FnMut() -> bool> = Box::new(move || loan.engine.is_some());
        assert!(back.try_recv().is_err(), "the callback still has it");
        drop(callback);
        assert!(back.try_recv().is_ok(), "lost with the callback");
    }

    #[test]
    fn rate_drift_only_fires_past_half_a_hz_and_never_on_a_missing_read() {
        // Exact match and sub-0.5 Hz jitter are not drift.
        assert!(!rate_drifted(48_000.0, Some(48_000.0)));
        assert!(!rate_drifted(48_000.0, Some(48_000.4)));
        assert!(!rate_drifted(48_000.0, Some(47_999.6)));
        // A real rate change (the browser bumped a shared device to
        // 44.1 kHz) is drift.
        assert!(rate_drifted(48_000.0, Some(44_100.0)));
        assert!(rate_drifted(44_100.0, Some(48_000.0)));
        // A failed property read is never a false alarm.
        assert!(!rate_drifted(48_000.0, None));
    }

    /// USB / Thunderbolt / FireWire / PCI / AVB all map to `External`.
    /// AVB has a separate constant we don't import to keep the test
    /// list compact; the other four cover every DVS-interface bus in
    /// real use.
    #[test]
    fn transport_kind_of_external_buses() {
        for t in [
            kAudioDeviceTransportTypeUSB,
            kAudioDeviceTransportTypeThunderbolt,
            kAudioDeviceTransportTypeFireWire,
            kAudioDeviceTransportTypePCI,
        ] {
            assert_eq!(
                transport_kind_of(t),
                TransportKind::External,
                "transport 0x{t:08x} should be External"
            );
        }
    }

    #[test]
    fn transport_kind_of_built_in() {
        assert_eq!(
            transport_kind_of(kAudioDeviceTransportTypeBuiltIn),
            TransportKind::BuiltIn
        );
    }

    #[test]
    fn transport_kind_of_other_buckets() {
        // Bluetooth, HDMI, AirPlay, Aggregate, Virtual, Unknown all
        // collapse to `Other`. The classifier drops these regardless
        // of channel count.
        for t in [
            kAudioDeviceTransportTypeBluetooth,
            kAudioDeviceTransportTypeHDMI,
            kAudioDeviceTransportTypeAirPlay,
            kAudioDeviceTransportTypeAggregate,
            kAudioDeviceTransportTypeVirtual,
            kAudioDeviceTransportTypeUnknown,
        ] {
            assert_eq!(
                transport_kind_of(t),
                TransportKind::Other,
                "transport 0x{t:08x} should be Other"
            );
        }
    }

    /// Mirrors the unit-fixture in `devices.rs` for the user's machine
    /// at plan time, but goes through `transport_kind_of()` -> classify
    /// to confirm the macOS-side mapping aligns with the classifier's
    /// expectations end-to-end. Pure logic — no HAL call needed.
    #[test]
    fn user_machine_fixture_passes_through_macos_transport_mapping() {
        let r = DeviceRegistry::embedded();
        let cases: &[(&str, u32, u32, u32, Option<DeviceCategory>)] = &[
            (
                "iPhone 16 Pro Microphone",
                kAudioDeviceTransportTypeUnknown,
                1,
                0,
                None,
            ),
            (
                "MacBook Pro Microphone",
                kAudioDeviceTransportTypeBuiltIn,
                1,
                0,
                None,
            ),
            (
                "MacBook Pro Speakers",
                kAudioDeviceTransportTypeBuiltIn,
                0,
                2,
                Some(DeviceCategory::BuiltInOutput),
            ),
            (
                "Camo Microphone",
                kAudioDeviceTransportTypeVirtual,
                2,
                2,
                None,
            ),
            (
                "Microsoft Teams Audio",
                kAudioDeviceTransportTypeVirtual,
                1,
                1,
                None,
            ),
            (
                "SL 3",
                kAudioDeviceTransportTypeUSB,
                6,
                6,
                Some(DeviceCategory::PerformanceInterface),
            ),
        ];
        for (name, transport, _in_ch, out_ch, want) in cases.iter().copied() {
            let kind = transport_kind_of(transport);
            assert_eq!(classify(name, kind, out_ch, r), want, "{name}");
        }
    }

    /// Build N HeapProds + HeapCons of the given capacity for the
    /// pure-logic demux tests. Mirrors what `start_with_options`
    /// builds at runtime, just without the AudioUnit.
    fn make_pair_rings(n: usize, cap: usize) -> (Vec<ringbuf::HeapProd<f32>>, Vec<HeapCons<f32>>) {
        let mut txs = Vec::with_capacity(n);
        let mut rxs = Vec::with_capacity(n);
        for _ in 0..n {
            let rb = HeapRb::<f32>::new(cap);
            let (tx, rx) = rb.split();
            txs.push(tx);
            rxs.push(rx);
        }
        (txs, rxs)
    }

    #[test]
    fn demux_single_pair_passes_through_stereo() {
        // M5.2 / M5.3 / M5.4 backward-compat path: 2 channels in, 1
        // pair out, identity mapping. The output must equal the
        // input byte-for-byte (same frame layout, same pair).
        let buf = [10.0, 11.0, 20.0, 21.0, 30.0, 31.0]; // 3 stereo frames
        let pairs = [(0u32, 1u32)];
        let (mut txs, mut rxs) = make_pair_rings(1, 64);
        let overflow = push_demuxed_frames(&buf, 2, &pairs, &mut txs);
        assert!(
            !overflow,
            "ringbuf with cap 64 should not overflow on 6 samples"
        );
        let mut out = vec![0.0_f32; buf.len()];
        let n = rxs[0].pop_slice(&mut out);
        assert_eq!(n, buf.len());
        assert_eq!(out, buf, "single-pair demux must be identity");
    }

    #[test]
    fn demux_two_pairs_from_4ch_isolates() {
        // M5.6 case: 4-channel device frame, deck A on logical
        // channels 0+1, deck B on logical channels 2+3. Each pair
        // gets its own stream with the right samples.
        // Frame 0: A=10,11 B=12,13.  Frame 1: A=20,21 B=22,23.
        let buf = [10.0, 11.0, 12.0, 13.0, 20.0, 21.0, 22.0, 23.0];
        let pairs = [(0u32, 1u32), (2u32, 3u32)];
        let (mut txs, mut rxs) = make_pair_rings(2, 64);
        let overflow = push_demuxed_frames(&buf, 4, &pairs, &mut txs);
        assert!(!overflow);

        let mut a = vec![0.0_f32; 4];
        let mut b = vec![0.0_f32; 4];
        let na = rxs[0].pop_slice(&mut a);
        let nb = rxs[1].pop_slice(&mut b);
        assert_eq!(na, 4);
        assert_eq!(nb, 4);
        assert_eq!(
            a,
            vec![10.0, 11.0, 20.0, 21.0],
            "deck A should get ch 0+1 only"
        );
        assert_eq!(
            b,
            vec![12.0, 13.0, 22.0, 23.0],
            "deck B should get ch 2+3 only"
        );
    }

    #[test]
    fn demux_swapped_pair_indices_swap_lr() {
        // Pair = (1, 0) means "L is logical channel 1, R is logical
        // channel 0" — swaps the stereo image. Documents the semantic
        // and confirms the indices are honoured (not just the
        // ordering of `pairs`). Useful when a user's interface wires
        // the cartridge L/R inverted.
        let buf = [1.0, 2.0]; // one frame: ch0=1, ch1=2
        let pairs = [(1u32, 0u32)];
        let (mut txs, mut rxs) = make_pair_rings(1, 32);
        let _ = push_demuxed_frames(&buf, 2, &pairs, &mut txs);
        let mut out = vec![0.0_f32; 2];
        rxs[0].pop_slice(&mut out);
        assert_eq!(out, vec![2.0, 1.0], "(1, 0) must swap L and R");
    }

    #[test]
    fn demux_overflow_is_signalled() {
        // Tiny ring (2 samples = 1 frame); push 3 frames; the second
        // and third frame's pushes will partially fail. The function
        // must return `true` once.
        let buf = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let pairs = [(0u32, 1u32)];
        let (mut txs, _rxs) = make_pair_rings(1, 2);
        let overflow = push_demuxed_frames(&buf, 2, &pairs, &mut txs);
        assert!(
            overflow,
            "ring with capacity 2 should overflow on 6 samples"
        );
    }

    #[test]
    fn demux_partial_frame_at_tail_is_ignored() {
        // `chunks_exact` drops a tail that isn't a full frame. This
        // is the right behaviour because CoreAudio only ever delivers
        // complete frames (the contract of an AU); a partial frame in
        // the test buffer represents a malformed input. Document the
        // behaviour by pinning it.
        let buf = [10.0, 11.0, 12.0, 13.0, 99.0]; // 1 full 4-ch frame + 1 stray sample
        let pairs = [(0u32, 1u32), (2u32, 3u32)];
        let (mut txs, mut rxs) = make_pair_rings(2, 64);
        push_demuxed_frames(&buf, 4, &pairs, &mut txs);
        let mut a = vec![0.0_f32; 8];
        let mut b = vec![0.0_f32; 8];
        let na = rxs[0].pop_slice(&mut a);
        let nb = rxs[1].pop_slice(&mut b);
        assert_eq!(na, 2, "exactly one frame's worth (the stray 99.0 ignored)");
        assert_eq!(nb, 2);
        assert_eq!(&a[..2], &[10.0, 11.0]);
        assert_eq!(&b[..2], &[12.0, 13.0]);
    }
}
