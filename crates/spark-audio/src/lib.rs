//! Spark Engine - Audio: kira backend for spark_core::audio.
//!
//! Supports wav, ogg, mp3 and flac. Sound files are decoded once and cached per path.
//!
//! The output device is opened through a [DeviceHost]: [CpalHost] on a real machine. When the OS reports
//! that the stream died (a headset unplugged, a driver reset, the default output device changed) the kira
//! manager is dropped - every sound, binaural track and bus handle dies with it - and the host is asked
//! for the default device again with a bounded backoff, so one unplug does not end the session's audio.
//! [SilentDevice] is the fake device that lets that recovery run in a test on a machine with no speaker.
//!
//! ```ignore
//! if let Some(audio) = spark_audio::KiraBackend::new() {
//!     world.audio.set_backend(Box::new(audio));
//! }
//! ```
#![forbid(unsafe_code)]

mod delay;
mod device;
mod hrtf;

pub use device::{
    CpalHost, DeviceHost, DeviceProbe, GAVE_UP_PROBE_MS, MAX_BACKOFF_MS, MAX_RECOVERY_ATTEMPTS, NoDevice, RECOVERY_BACKOFF_MS,
    SilentBackend, SilentControl, SilentDevice, SilentSettings,
};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kira::effect::compressor::{CompressorBuilder, CompressorHandle};
use kira::effect::eq_filter::{EqFilterBuilder, EqFilterHandle, EqFilterKind};
use kira::effect::filter::{FilterBuilder, FilterHandle};
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
#[cfg(not(target_arch = "wasm32"))]
use kira::sound::FromFileError;
use kira::sound::PlaybackState;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
#[cfg(not(target_arch = "wasm32"))]
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, Decibels, Mix, Panning, PlaybackRate, Tween};
use spark_core::audio::{BackendReport, DeviceEvent, DeviceStatus, MAX_GAP_MS};
use spark_core::{AudioBackend, AudioCommand, BusEffects, BusId, PlayParams, SoundId};

/// Distinct decoded sound files kept in memory before the cache is flushed.
const MAX_CACHED_SOUNDS: usize = 256;

/// Files larger than this (as stored, usually compressed) are streamed: decoded bit by bit on the audio thread while
/// they play, instead of whole on the frame thread (music, ambience). Smaller ones are decoded once and cached.
const STREAM_BYTES: u64 = 512 * 1024;

/// Whether a sound file of len bytes is streamed.
fn streams(len: u64) -> bool {
    len > STREAM_BYTES
}

/// A playing sound, decoded whole or streamed.
enum Handle {
    Static(StaticSoundHandle),
    #[cfg(not(target_arch = "wasm32"))]
    Streaming(StreamingSoundHandle<FromFileError>),
}

impl Handle {
    fn position(&self) -> f64 {
        match self {
            Self::Static(h) => h.position(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.position(),
        }
    }
    fn state(&self) -> PlaybackState {
        match self {
            Self::Static(h) => h.state(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.state(),
        }
    }
    fn stop(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.stop(t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.stop(t),
        }
    }
    fn pause(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.pause(t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.pause(t),
        }
    }
    fn resume(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.resume(t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.resume(t),
        }
    }
    fn set_volume(&mut self, v: Decibels, t: Tween) {
        match self {
            Self::Static(h) => h.set_volume(v, t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.set_volume(v, t),
        }
    }
    fn set_playback_rate(&mut self, r: PlaybackRate, t: Tween) {
        match self {
            Self::Static(h) => h.set_playback_rate(r, t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.set_playback_rate(r, t),
        }
    }
    fn set_panning(&mut self, p: Panning, t: Tween) {
        match self {
            Self::Static(h) => h.set_panning(p, t),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Streaming(h) => h.set_panning(p, t),
        }
    }
}

/// Linear volume (0..) to decibels.
fn db(volume: f32) -> Decibels {
    if volume <= 0.001 { Decibels::SILENCE } else { Decibels((20.0 * volume.log10()).max(-60.0)) }
}

/// Longest fade (one hour): Duration::from_secs_f32 panics on huge and infinite values.
const MAX_FADE: f32 = 3600.0;

fn tween(seconds: f32) -> Tween {
    // NaN and negative values are no fade, anything huge is the longest one.
    let s = if seconds > 0.0 { seconds.min(MAX_FADE) } else { 0.0 };
    Tween { duration: Duration::from_secs_f32(s), ..Default::default() }
}

/// A bus: its track and the handles of its effects.
struct Bus {
    track: TrackHandle,
    lowpass: FilterHandle,
    reverb: ReverbHandle,
    compressor: CompressorHandle,
    eq_low: EqFilterHandle,
    eq_mid: EqFilterHandle,
    eq_high: EqFilterHandle,
    delay: delay::DelayHandle,
}

/// Plays sounds through the default output device, and reopens it when it disappears.
///
/// H is the [DeviceHost] that opens the device: [CpalHost] on a real machine, [SilentDevice] (or a test's
/// own host) where there is no speaker.
pub struct KiraBackend<H: DeviceHost = CpalHost> {
    /// Opens, and reopens, the output device.
    host: H,
    /// The open device. None while the device is gone: its kira handles died with the old manager.
    manager: Option<AudioManager<H::Backend>>,
    /// Name of the device last opened, for the lifecycle log lines. A report names a device only while
    /// one is open, so this is not what a lost backend reports.
    device: String,
    status: DeviceStatus,
    event: DeviceEvent,
    /// Device losses this backend recovered from.
    recoveries: u32,
    /// Silent milliseconds of the last loss, capped at [MAX_GAP_MS].
    last_gap_ms: u32,
    /// Bumped on every open after a loss: the world re-sends the mixer and resumes the playlists on a change.
    epoch: u64,
    /// Reopen attempts spent in the current loss episode.
    attempts: u32,
    /// When the current loss began, while it lasts (the gap is measured from here).
    lost_at: Option<Instant>,
    /// Earliest instant of the next reopen attempt.
    retry_at: Option<Instant>,
    /// Decoded sounds by path, with the file's modification time when decoded.
    cache: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<StaticSoundData>)>,
    sounds: HashMap<SoundId, (Handle, Option<BusId>)>,
    hrtf_tracks: HashMap<SoundId, (TrackHandle, hrtf::HrtfHandle)>,
    durations: HashMap<SoundId, f64>,
    /// One kira sub-track per bus, created on first use.
    buses: HashMap<BusId, Bus>,
}

impl KiraBackend<CpalHost> {
    /// Opens the default audio device. None (with a warning) if there is no usable device.
    pub fn new() -> Option<Self> {
        Self::open().ok()
    }

    /// Opens the default audio device, or says (coded) why this machine has none.
    pub fn open() -> Result<Self, NoDevice> {
        Self::open_on(CpalHost)
    }
}

impl<H: DeviceHost> KiraBackend<H> {
    /// Opens a device through host: the real one, or a test's fake.
    pub fn open_on(mut host: H) -> Result<Self, NoDevice> {
        let manager = host.open().inspect_err(|no_device| {
            log::warn!("audio unavailable: code={} detail={}", no_device.code, no_device.detail);
        })?;
        let mut backend = Self {
            host,
            manager: None,
            device: String::new(),
            status: DeviceStatus::Unavailable,
            event: DeviceEvent::NoDevice,
            recoveries: 0,
            last_gap_ms: 0,
            epoch: 0,
            attempts: 0,
            lost_at: None,
            retry_at: None,
            cache: HashMap::new(),
            sounds: HashMap::new(),
            hrtf_tracks: HashMap::new(),
            durations: HashMap::new(),
            buses: HashMap::new(),
        };
        backend.adopt(manager, false);
        Ok(backend)
    }

    /// Takes a freshly opened manager: the device name, the status, and - after a loss - the epoch, the
    /// recovery count and the measured gap.
    fn adopt(&mut self, manager: AudioManager<H::Backend>, reopened: bool) {
        let mut manager = manager;
        let name = manager.backend_mut().device_name();
        if !name.is_empty() {
            self.device = name;
        }
        self.manager = Some(manager);
        self.attempts = 0;
        self.retry_at = None;
        if reopened {
            self.epoch = self.epoch.wrapping_add(1);
            self.recoveries = self.recoveries.saturating_add(1);
            let gap = self.lost_at.take().map_or(0, |lost| device::gap_ms(lost.elapsed()));
            self.last_gap_ms = gap;
            self.status = DeviceStatus::Recovered;
            self.event = DeviceEvent::Reopened;
            let code = DeviceEvent::Reopened.code();
            log::info!("audio device reopened: code={code} device={} gap_ms={gap} recoveries={}", self.device, self.recoveries);
        } else {
            self.status = DeviceStatus::Active;
            self.event = DeviceEvent::Opened;
            let code = DeviceEvent::Opened.code();
            log::info!("audio device opened: code={code} device={}", self.device);
        }
    }

    /// The output stream died: drop the manager, which takes every kira handle with it, and start a loss
    /// episode. The decoded cache is memory, not stream state, and survives.
    fn lose_stream(&mut self, error: &str) {
        self.manager = None;
        self.sounds.clear();
        self.hrtf_tracks.clear();
        self.buses.clear();
        self.durations.clear();
        self.status = DeviceStatus::Lost;
        self.event = DeviceEvent::StreamError;
        self.lost_at = Some(Instant::now());
        self.attempts = 0;
        self.retry_at = None;
        let code = DeviceEvent::StreamError.code();
        log::warn!("audio device lost: code={code} device={} error={error}", self.device);
    }

    /// Watches the output stream and runs the reopen policy. Runs on every apply, including one with no
    /// commands: the world flushes audio every frame, and that is the only heartbeat a lost device is
    /// noticed on.
    fn poll_device(&mut self) {
        let stream_error = self.manager.as_mut().and_then(|manager| manager.backend_mut().stream_error());
        if let Some(error) = stream_error {
            self.lose_stream(&error);
        }
        if self.manager.is_none() {
            self.reopen();
        }
    }

    /// One reopen attempt, when the episode has attempts left and the backoff is over.
    fn reopen(&mut self) {
        if self.lost_at.is_none() {
            return;
        }
        if let Some(at) = self.retry_at
            && Instant::now() < at
        {
            return;
        }
        self.attempts = self.attempts.saturating_add(1);
        match self.host.open() {
            Ok(manager) => self.adopt(manager, true),
            Err(no_device) => {
                let code = DeviceEvent::ReopenFailed.code();
                if device::attempts_left(self.attempts) {
                    let wait = device::backoff_ms(self.attempts);
                    self.retry_at = Some(Instant::now() + Duration::from_millis(wait));
                    self.status = DeviceStatus::Lost;
                    self.event = DeviceEvent::ReopenFailed;
                    log::warn!(
                        "audio device reopen failed: code={code} device={} attempt={}/{} retry_ms={wait} error_code={} error={}",
                        self.device,
                        self.attempts,
                        MAX_RECOVERY_ATTEMPTS,
                        no_device.code,
                        no_device.detail
                    );
                } else {
                    // The fast attempts are spent: report it once, then keep a slow probe going.
                    self.retry_at = Some(Instant::now() + Duration::from_millis(device::GAVE_UP_PROBE_MS));
                    if self.event == DeviceEvent::GaveUp {
                        return;
                    }
                    self.status = DeviceStatus::Unavailable;
                    self.event = DeviceEvent::GaveUp;
                    let gave_up = DeviceEvent::GaveUp.code();
                    log::error!(
                        "audio device unavailable: code={gave_up} device={} attempts={} error_code={} error={}",
                        self.device,
                        self.attempts,
                        no_device.code,
                        no_device.detail
                    );
                }
            }
        }
    }

    /// Handles whose kira stream is still running, as a report counts them.
    fn active_streams(&self) -> u32 {
        let playing = self.sounds.values().filter(|(handle, _)| handle.state() != PlaybackState::Stopped).count();
        u32::try_from(playing).unwrap_or(u32::MAX)
    }

    /// Distinct decoded files held in memory, as a report counts them.
    fn cache_entries(&self) -> u32 {
        let decoded = self.cache.values().filter(|(_, data)| data.is_some()).count();
        u32::try_from(decoded).unwrap_or(u32::MAX)
    }

    fn load(&mut self, path: &Path) -> Option<StaticSoundData> {
        // A changed file (edited while the game runs) is decoded again; packed games have no mtime.
        let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if let Some((t, data)) = self.cache.get(path)
            && *t == mtime
        {
            return data.clone();
        }
        if self.cache.len() >= MAX_CACHED_SOUNDS {
            // Bound memory: flush the whole cache (rare; playing sounds keep their own data).
            self.cache.clear();
        }
        let data = match spark_core::vfs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|b| StaticSoundData::from_cursor(std::io::Cursor::new(b)).map_err(|e| e.to_string()))
        {
            Ok(data) => Some(data),
            Err(e) => {
                log::error!("can't load sound {}: {e}", path.display());
                None
            }
        };
        self.cache.insert(path.to_path_buf(), (mtime, data.clone()));
        data
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// A long file as a stream (its bytes are read now; decoding happens on the audio thread while it plays).
    fn stream(path: &Path) -> Option<StreamingSoundData<FromFileError>> {
        match spark_core::vfs::read(path).and_then(|b| StreamingSoundData::from_cursor(std::io::Cursor::new(b)).map_err(|e| e.to_string()))
        {
            Ok(s) => Some(s),
            Err(e) => {
                log::error!("can't load sound {}: {e}", path.display());
                None
            }
        }
    }

    /// Plays on the main track of the open manager: Err (never a panic) when there is no device.
    fn play_static_on_main(&mut self, data: StaticSoundData) -> Result<StaticSoundHandle, String> {
        match self.manager.as_mut() {
            Some(manager) => manager.play(data).map_err(|e| e.to_string()),
            None => Err(NO_DEVICE.to_string()),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Plays a stream on the main track of the open manager.
    fn play_streaming_on_main(&mut self, data: StreamingSoundData<FromFileError>) -> Result<StreamingSoundHandle<FromFileError>, String> {
        match self.manager.as_mut() {
            Some(manager) => manager.play(data).map_err(|e| e.to_string()),
            None => Err(NO_DEVICE.to_string()),
        }
    }

    /// Plays a long file as a stream; `None` when it cannot load or its bus is gone. The web build of kira has no
    /// streaming sounds, so there `play` decodes every file whole instead.
    #[cfg(not(target_arch = "wasm32"))]
    fn play_stream(
        &mut self,
        path: &Path,
        p: &PlayParams,
        rate: PlaybackRate,
        pan: Panning,
        hrtf_track: &mut Option<(TrackHandle, hrtf::HrtfHandle)>,
    ) -> Option<(Result<Handle, String>, f64)> {
        let data = Self::stream(path)?;
        let duration = data.duration().as_secs_f64();
        let mut data = data.volume(db(p.volume)).playback_rate(rate).panning(pan);
        if p.looped {
            data = data.loop_region(..);
        }
        if p.fade_in > 0.0 {
            data = data.fade_in_tween(tween(p.fade_in));
        }
        let played = match (hrtf_track, p.bus) {
            (Some((track, _)), _) => track.play(data).map(Handle::Streaming).map_err(|e| e.to_string()),
            (None, None) => self.play_streaming_on_main(data).map(Handle::Streaming),
            (None, Some(bus)) => self.track(bus)?.track.play(data).map(Handle::Streaming).map_err(|e| e.to_string()),
        };
        Some((played, duration))
    }

    /// The web build never streams (`long` is false there): this keeps `play` one function on every target.
    #[cfg(target_arch = "wasm32")]
    fn play_stream(
        &mut self,
        _path: &Path,
        _p: &PlayParams,
        _rate: PlaybackRate,
        _pan: Panning,
        _hrtf_track: &mut Option<(TrackHandle, hrtf::HrtfHandle)>,
    ) -> Option<(Result<Handle, String>, f64)> {
        None
    }

    fn play(&mut self, id: SoundId, path: &Path, p: PlayParams) {
        if self.manager.is_none() {
            return;
        }
        let rate = PlaybackRate(p.pitch.max(0.01) as f64);
        let pan = Panning(p.pan.clamp(-1.0, 1.0));
        let mut hrtf_track = if p.hrtf {
            let mut builder = TrackBuilder::new().sub_track_capacity(0).sound_capacity(1);
            let effect = builder.add_effect(hrtf::HrtfBuilder);
            let track = match p.bus {
                Some(bus) => self.track(bus).and_then(|bus| bus.track.add_sub_track(builder).ok()),
                None => match self.manager.as_mut() {
                    Some(manager) => manager.add_sub_track(builder).ok(),
                    None => None,
                },
            };
            let Some(track) = track else {
                log::error!("can't create binaural audio track for {}", path.display());
                return;
            };
            Some((track, effect))
        } else {
            None
        };
        // The web build of kira has no streaming sounds: a long file is decoded whole there.
        let long = !cfg!(target_arch = "wasm32") && spark_core::vfs::size(path).is_some_and(streams);
        let duration;
        let played = if long {
            let Some((played, d)) = self.play_stream(path, &p, rate, pan, &mut hrtf_track) else { return };
            duration = d;
            played
        } else {
            let Some(data) = self.load(path) else { return };
            duration = data.duration().as_secs_f64();
            let mut data = data.volume(db(p.volume)).playback_rate(rate).panning(pan);
            if p.looped {
                data = data.loop_region(..);
            }
            if p.fade_in > 0.0 {
                data = data.fade_in_tween(tween(p.fade_in));
            }
            match (&mut hrtf_track, p.bus) {
                (Some((track, _)), _) => track.play(data).map(Handle::Static).map_err(|e| e.to_string()),
                (None, None) => self.play_static_on_main(data).map(Handle::Static),
                (None, Some(bus)) => match self.track(bus) {
                    Some(bus) => bus.track.play(data).map(Handle::Static).map_err(|e| e.to_string()),
                    None => return,
                },
            }
        };
        match played {
            Ok(handle) => {
                self.sounds.insert(id, (handle, p.bus));
                if let Some(track) = hrtf_track {
                    self.hrtf_tracks.insert(id, track);
                }
                self.durations.insert(id, duration);
            }
            Err(e) => log::error!("can't play sound {}: {e}", path.display()),
        }
    }

    fn track(&mut self, bus: BusId) -> Option<&mut Bus> {
        if !self.buses.contains_key(&bus) {
            let off = BusEffects::default();
            let mut builder = TrackBuilder::new();
            let lowpass = builder.add_effect(FilterBuilder::new().cutoff(f64::from(off.lowpass)).mix(Mix::DRY));
            let eq_low =
                builder.add_effect(EqFilterBuilder::new(EqFilterKind::LowShelf, f64::from(off.eq_low_frequency), Decibels(0.0), 0.707));
            let eq_mid = builder.add_effect(EqFilterBuilder::new(EqFilterKind::Bell, f64::from(off.eq_mid_frequency), Decibels(0.0), 1.0));
            let eq_high =
                builder.add_effect(EqFilterBuilder::new(EqFilterKind::HighShelf, f64::from(off.eq_high_frequency), Decibels(0.0), 0.707));
            let compressor = builder.add_effect(CompressorBuilder::new().threshold(f64::from(off.compressor_threshold)).ratio(1.0));
            let delay = builder.add_effect(delay::DelayBuilder);
            let reverb = builder.add_effect(ReverbBuilder::new().feedback(f64::from(off.room)).mix(Mix::DRY));
            let created = self.manager.as_mut()?.add_sub_track(builder);
            match created {
                Ok(track) => {
                    self.buses.insert(bus, Bus { track, lowpass, reverb, compressor, eq_low, eq_mid, eq_high, delay });
                }
                Err(e) => {
                    log::error!("can't create audio bus: {e}");
                    return None;
                }
            }
        }
        self.buses.get_mut(&bus)
    }
}

/// What a command that needs an open device is told when there is none.
const NO_DEVICE: &str = "no audio device";

impl<H: DeviceHost> AudioBackend for KiraBackend<H>
where
    H::Backend: Send,
{
    fn apply(&mut self, commands: Vec<AudioCommand>) {
        // Before the commands: a device that died this frame must not be played to, and one that can be
        // reopened must be reopened before the world's restored mixer arrives.
        self.poll_device();
        self.sounds.retain(|_, (h, _)| h.state() != PlaybackState::Stopped);
        self.hrtf_tracks.retain(|id, _| self.sounds.contains_key(id));
        // Keep a bounded history to distinguish completed tracks from tracks
        // that failed to start, even after another command pruned the handle.
        while self.durations.len() > 8192 {
            let oldest = self.durations.keys().filter(|id| !self.sounds.contains_key(id)).min().copied();
            let Some(oldest) = oldest else { break };
            self.durations.remove(&oldest);
        }
        if self.manager.is_none() {
            // No device: a command has nothing to act on, and per-sound errors would flood the log for the
            // whole gap (one line per episode is logged by the lifecycle). The world re-sends the mixer and
            // resumes its playlists when the epoch changes, so nothing the game asked for is lost.
            if commands.iter().any(|command| matches!(command, AudioCommand::ClearCache)) {
                self.cache.clear();
            }
            return;
        }
        for command in commands {
            match command {
                AudioCommand::Play { id, path, params } => self.play(id, &path, params),
                AudioCommand::Stop { id, fade } => {
                    if let Some((h, _)) = self.sounds.get_mut(&id) {
                        h.stop(tween(fade));
                    }
                }
                AudioCommand::Pause { id, paused, fade } => {
                    if let Some((h, _)) = self.sounds.get_mut(&id) {
                        if paused {
                            h.pause(tween(fade));
                        } else {
                            h.resume(tween(fade));
                        }
                    }
                }
                AudioCommand::SetVolume { id, volume, fade } => {
                    if let Some((h, _)) = self.sounds.get_mut(&id) {
                        h.set_volume(db(volume), tween(fade));
                    }
                }
                AudioCommand::SetPitch { id, pitch, fade } => {
                    if let Some((h, _)) = self.sounds.get_mut(&id) {
                        h.set_playback_rate(PlaybackRate(pitch.max(0.01) as f64), tween(fade));
                    }
                }
                AudioCommand::SetPan { id, pan } => {
                    if let Some((h, _)) = self.sounds.get_mut(&id) {
                        h.set_panning(Panning(pan.clamp(-1.0, 1.0)), tween(0.0));
                    }
                }
                AudioCommand::SetDirection { id, direction } => {
                    if let Some((_, effect)) = self.hrtf_tracks.get(&id) {
                        effect.set(direction.x, direction.y, direction.z);
                    }
                }
                AudioCommand::StopAll { fade } => {
                    for (h, _) in self.sounds.values_mut() {
                        h.stop(tween(fade));
                    }
                }
                AudioCommand::BusVolume { bus, volume, fade } => {
                    if let Some(t) = self.track(bus) {
                        t.track.set_volume(db(volume), tween(fade));
                    }
                }
                AudioCommand::BusEffects { bus, effects, fade } => {
                    if let Some(b) = self.track(bus) {
                        b.lowpass.set_cutoff(f64::from(effects.lowpass), tween(fade));
                        // The filter lets nothing through unchanged: without a cutoff it is out of the mix.
                        b.lowpass.set_mix(if effects.lowpass >= 20_000.0 { Mix::DRY } else { Mix::WET }, tween(fade));
                        b.reverb.set_feedback(f64::from(effects.room) * 0.95, tween(fade));
                        b.reverb.set_mix(Mix(effects.reverb), tween(fade));
                        b.compressor.set_threshold(f64::from(effects.compressor_threshold), tween(fade));
                        b.compressor.set_ratio(f64::from(effects.compressor_ratio), tween(fade));
                        b.compressor.set_attack_duration(Duration::from_secs_f32(effects.compressor_attack), tween(fade));
                        b.compressor.set_release_duration(Duration::from_secs_f32(effects.compressor_release), tween(fade));
                        b.compressor.set_makeup_gain(Decibels(effects.compressor_makeup), tween(fade));
                        b.eq_low.set_frequency(f64::from(effects.eq_low_frequency), tween(fade));
                        b.eq_mid.set_frequency(f64::from(effects.eq_mid_frequency), tween(fade));
                        b.eq_high.set_frequency(f64::from(effects.eq_high_frequency), tween(fade));
                        b.eq_low.set_gain(Decibels(effects.eq_low), tween(fade));
                        b.eq_mid.set_gain(Decibels(effects.eq_mid), tween(fade));
                        b.eq_high.set_gain(Decibels(effects.eq_high), tween(fade));
                        b.eq_mid.set_q(f64::from(effects.eq_mid_q), tween(fade));
                        b.delay.set(effects.delay_time, effects.delay_feedback, effects.delay_mix, fade);
                    }
                }
                AudioCommand::StopBus { bus, fade } => {
                    for (h, b) in self.sounds.values_mut() {
                        if *b == Some(bus) {
                            h.stop(tween(fade));
                        }
                    }
                }
                AudioCommand::PauseBus { bus, paused, fade } => {
                    if let Some(t) = self.track(bus) {
                        if paused { t.track.pause(tween(fade)) } else { t.track.resume(tween(fade)) }
                    }
                }
                AudioCommand::ClearCache => self.cache.clear(),
                AudioCommand::MasterVolume { volume } => {
                    if let Some(manager) = self.manager.as_mut() {
                        manager.main_track().set_volume(db(volume), tween(0.0));
                    }
                }
            }
        }
    }

    fn is_playing(&self, id: SoundId) -> bool {
        self.sounds.get(&id).is_some_and(|(h, _)| !matches!(h.state(), PlaybackState::Stopped | PlaybackState::Stopping))
    }

    fn is_active(&self, id: SoundId) -> bool {
        self.sounds.get(&id).is_some_and(|(h, _)| h.state() != PlaybackState::Stopped)
    }

    fn progress(&self, id: SoundId) -> Option<(f64, f64)> {
        let duration = *self.durations.get(&id)?;
        Some((self.sounds.get(&id).map_or(duration, |sound| sound.0.position()), duration))
    }

    fn report(&self) -> Option<BackendReport> {
        Some(BackendReport {
            // A report names a device only while one is open; the last name is for the log lines.
            device: if self.manager.is_some() { self.device.clone() } else { String::new() },
            status: self.status,
            event: self.event,
            recoveries: self.recoveries,
            last_gap_ms: self.last_gap_ms.min(MAX_GAP_MS),
            active_streams: self.active_streams(),
            cache_entries: self.cache_entries(),
        })
    }

    fn device_epoch(&self) -> u64 {
        self.epoch
    }

    fn is_device_ready(&self) -> bool {
        self.manager.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host with no output device at all: the machine has no speaker, and says so by code.
    struct NoSpeakerHost;

    impl DeviceHost for NoSpeakerHost {
        type Backend = SilentBackend;

        fn open(&mut self) -> Result<AudioManager<SilentBackend>, NoDevice> {
            Err(NoDevice::new("no-default-device", "this host has no speaker"))
        }
    }

    /// A silent device that is plugged in, with the control that unplugs it.
    fn silent(name: &str) -> (KiraBackend<SilentDevice>, SilentControl) {
        let device = SilentDevice::new(name);
        let control = device.control();
        let backend = KiraBackend::open_on(device).expect("a silent device opens");
        (backend, control)
    }

    #[test]
    fn any_fade_length_is_a_tween() {
        for s in [f32::INFINITY, f32::MAX, 1e30, f32::NAN, -1.0, f32::NEG_INFINITY] {
            let t = tween(s);
            assert!(t.duration <= Duration::from_secs(3600), "{s}");
        }
        assert_eq!(tween(0.5).duration, Duration::from_millis(500));
    }

    #[test]
    fn long_files_are_streamed_short_ones_decoded() {
        assert!(!streams(40 * 1024), "a shot");
        assert!(streams(4 * 1024 * 1024), "a song");
    }

    #[test]
    fn the_existing_constructor_keeps_its_signature() {
        // The game loop and the editor call spark_audio::KiraBackend::new() with no type argument
        // (crates/spark/src/app.rs, crates/spark-editor/src/workspace/viewport.rs): the default host has
        // to keep that expression compiling. Taking the function items, rather than calling them, needs
        // no device.
        let _new: fn() -> Option<KiraBackend> = KiraBackend::new;
        let _open: fn() -> Result<KiraBackend, NoDevice> = KiraBackend::open;
    }

    #[test]
    fn a_host_with_no_speaker_is_an_error_not_a_panic() {
        let error = KiraBackend::open_on(NoSpeakerHost).err().expect("no device is an error, not a panic");
        assert_eq!(error.code, "no-default-device");
        assert_eq!(error.detail, "this host has no speaker");
    }

    #[test]
    fn the_first_open_is_active_and_keeps_epoch_zero() {
        let (mut backend, control) = silent("test-speaker");
        backend.apply(Vec::new());
        let report = backend.report().expect("a silent backend reports");
        assert_eq!((report.status, report.event), (DeviceStatus::Active, DeviceEvent::Opened));
        assert_eq!((report.device.as_str(), report.recoveries, report.last_gap_ms), ("test-speaker", 0, 0));
        assert_eq!(backend.device_epoch(), 0, "the world must not restore anything on the first device");
        assert!(backend.is_device_ready());
        assert_eq!(control.opens(), 1);
    }

    #[test]
    fn a_dead_stream_is_lost_then_recovered_on_the_device_that_comes_back() {
        let (mut backend, control) = silent("test-speaker");
        backend.apply(Vec::new());
        control.lose();

        // The frame that notices the dead stream: the manager is dropped and the immediate reopen has
        // nothing to open, so the episode continues on a backoff.
        backend.apply(Vec::new());
        let lost = backend.report().expect("a silent backend reports");
        assert_eq!((lost.status, lost.event), (DeviceStatus::Lost, DeviceEvent::ReopenFailed));
        assert!(lost.device.is_empty(), "nothing is open, so no device is named: {lost:?}");
        assert_eq!((lost.recoveries, lost.last_gap_ms), (0, 0));
        assert!(!backend.is_device_ready());
        assert_eq!(backend.device_epoch(), 0, "no device was opened");
        assert_eq!(control.opens(), 1, "a failed attempt is not an open");

        // The device comes back under a new name, and the policy reopens it after the backoff.
        control.restore("test-speaker-2");
        let deadline = Instant::now() + Duration::from_millis(RECOVERY_BACKOFF_MS * 4);
        while Instant::now() < deadline && !backend.is_device_ready() {
            backend.apply(Vec::new());
            std::thread::sleep(Duration::from_millis(5));
        }
        let recovered = backend.report().expect("a silent backend reports");
        assert_eq!((recovered.status, recovered.event), (DeviceStatus::Recovered, DeviceEvent::Reopened));
        assert_eq!(recovered.device, "test-speaker-2", "the report names the device that plays now");
        assert_eq!(recovered.recoveries, 1, "one loss, one recovery");
        assert!(recovered.last_gap_ms > 0, "the silence was measured: {recovered:?}");
        assert!(recovered.last_gap_ms <= MAX_GAP_MS);
        assert_eq!(backend.device_epoch(), 1, "the world re-sends the mixer on this change");
        assert_eq!(control.opens(), 2);
    }

    #[test]
    fn a_device_that_stays_away_gives_up_then_is_found_by_the_slow_probe() {
        let (mut backend, control) = silent("test-speaker");
        backend.apply(Vec::new());
        control.lose();
        // One frame is one attempt. The policy waits between attempts and a unit test cannot spend 20
        // backoffs, so the wait is skipped here; the waits themselves are tested in the device module.
        for _ in 0..MAX_RECOVERY_ATTEMPTS {
            backend.retry_at = None;
            backend.apply(Vec::new());
        }
        let report = backend.report().expect("a silent backend reports");
        assert_eq!((report.status, report.event), (DeviceStatus::Unavailable, DeviceEvent::GaveUp));
        assert!(report.device.is_empty());
        assert_eq!(report.recoveries, 0);
        assert!(!backend.is_device_ready());

        // Given up is not dead: the slow probe is scheduled, makes no attempt before it is due, and still
        // gives up quietly while nothing is there.
        let probe = backend.retry_at.expect("a given-up backend keeps a slow probe");
        assert!(probe > Instant::now() + Duration::from_millis(GAVE_UP_PROBE_MS / 2), "the probe is slow, not a busy retry");
        backend.retry_at = None;
        backend.apply(Vec::new());
        assert_eq!(backend.report().expect("a silent backend reports").event, DeviceEvent::GaveUp);

        // A device plugged back in later is picked up by the next probe.
        control.restore("test-speaker");
        let opens = control.opens();
        backend.apply(Vec::new());
        assert_eq!(control.opens(), opens, "no attempt before the probe is due");
        backend.retry_at = None;
        backend.apply(Vec::new());
        assert_eq!(control.opens(), opens + 1, "the due probe opens the returning device");
        let report = backend.report().expect("a silent backend reports");
        assert_eq!((report.status, report.event), (DeviceStatus::Recovered, DeviceEvent::Reopened));
        assert!(backend.is_device_ready());
    }
}
