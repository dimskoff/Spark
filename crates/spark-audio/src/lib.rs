//! Spark Engine - Audio: kira backend for `spark_core::audio`.
//!
//! Supports wav, ogg, mp3 and flac. Sound files are decoded once and cached per path.
//!
//! ```ignore
//! if let Some(audio) = spark_audio::KiraBackend::new() {
//!     world.audio.set_backend(Box::new(audio));
//! }
//! ```
#![forbid(unsafe_code)]

mod delay;
mod hrtf;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kira::effect::compressor::{CompressorBuilder, CompressorHandle};
use kira::effect::eq_filter::{EqFilterBuilder, EqFilterHandle, EqFilterKind};
use kira::effect::filter::{FilterBuilder, FilterHandle};
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use kira::sound::streaming::{StreamingSoundData, StreamingSoundHandle};
use kira::sound::{FromFileError, PlaybackState};
use kira::track::{TrackBuilder, TrackHandle};
use kira::{AudioManager, AudioManagerSettings, Decibels, DefaultBackend, Mix, Panning, PlaybackRate, Tween};
use spark_core::{AudioBackend, AudioCommand, BusEffects, BusId, PlayParams, SoundId};

/// Distinct decoded sound files kept in memory before the cache is flushed.
const MAX_CACHED_SOUNDS: usize = 256;

/// Files larger than this (as stored, usually compressed) are streamed: decoded bit by bit on the audio thread while
/// they play, instead of whole on the frame thread (music, ambience). Smaller ones are decoded once and cached.
const STREAM_BYTES: u64 = 512 * 1024;

/// Whether a sound file of `len` bytes is streamed.
fn streams(len: u64) -> bool {
    len > STREAM_BYTES
}

/// A playing sound, decoded whole or streamed.
enum Handle {
    Static(StaticSoundHandle),
    Streaming(StreamingSoundHandle<FromFileError>),
}

impl Handle {
    fn position(&self) -> f64 {
        match self {
            Self::Static(h) => h.position(),
            Self::Streaming(h) => h.position(),
        }
    }
    fn state(&self) -> PlaybackState {
        match self {
            Self::Static(h) => h.state(),
            Self::Streaming(h) => h.state(),
        }
    }
    fn stop(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.stop(t),
            Self::Streaming(h) => h.stop(t),
        }
    }
    fn pause(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.pause(t),
            Self::Streaming(h) => h.pause(t),
        }
    }
    fn resume(&mut self, t: Tween) {
        match self {
            Self::Static(h) => h.resume(t),
            Self::Streaming(h) => h.resume(t),
        }
    }
    fn set_volume(&mut self, v: Decibels, t: Tween) {
        match self {
            Self::Static(h) => h.set_volume(v, t),
            Self::Streaming(h) => h.set_volume(v, t),
        }
    }
    fn set_playback_rate(&mut self, r: PlaybackRate, t: Tween) {
        match self {
            Self::Static(h) => h.set_playback_rate(r, t),
            Self::Streaming(h) => h.set_playback_rate(r, t),
        }
    }
    fn set_panning(&mut self, p: Panning, t: Tween) {
        match self {
            Self::Static(h) => h.set_panning(p, t),
            Self::Streaming(h) => h.set_panning(p, t),
        }
    }
}

/// Linear volume (0..) to decibels.
fn db(volume: f32) -> Decibels {
    if volume <= 0.001 { Decibels::SILENCE } else { Decibels((20.0 * volume.log10()).max(-60.0)) }
}

/// Longest fade (one hour): `Duration::from_secs_f32` panics on huge and infinite values.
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

/// Plays sounds through the default output device.
pub struct KiraBackend {
    manager: AudioManager<DefaultBackend>,
    /// Decoded sounds by path, with the file's modification time when decoded.
    cache: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<StaticSoundData>)>,
    sounds: HashMap<SoundId, (Handle, Option<BusId>)>,
    hrtf_tracks: HashMap<SoundId, (TrackHandle, hrtf::HrtfHandle)>,
    durations: HashMap<SoundId, f64>,
    /// One kira sub-track per bus, created on first use.
    buses: HashMap<BusId, Bus>,
}

impl KiraBackend {
    /// Opens the default audio device. `None` (with a warning) if there is no usable device.
    pub fn new() -> Option<Self> {
        match AudioManager::<DefaultBackend>::new(AudioManagerSettings::default()) {
            Ok(manager) => Some(Self {
                manager,
                cache: HashMap::new(),
                sounds: HashMap::new(),
                hrtf_tracks: HashMap::new(),
                durations: HashMap::new(),
                buses: HashMap::new(),
            }),
            Err(e) => {
                log::warn!("audio disabled: {e}");
                None
            }
        }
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

    fn play(&mut self, id: SoundId, path: &Path, p: PlayParams) {
        let rate = PlaybackRate(p.pitch.max(0.01) as f64);
        let pan = Panning(p.pan.clamp(-1.0, 1.0));
        let mut hrtf_track = if p.hrtf {
            let mut builder = TrackBuilder::new().sub_track_capacity(0).sound_capacity(1);
            let effect = builder.add_effect(hrtf::HrtfBuilder);
            let track = match p.bus {
                Some(bus) => self.track(bus).and_then(|bus| bus.track.add_sub_track(builder).ok()),
                None => self.manager.add_sub_track(builder).ok(),
            };
            let Some(track) = track else {
                log::error!("can't create binaural audio track for {}", path.display());
                return;
            };
            Some((track, effect))
        } else {
            None
        };
        let long = spark_core::vfs::size(path).is_some_and(streams);
        let duration;
        let played = if long {
            let Some(data) = Self::stream(path) else { return };
            duration = data.duration().as_secs_f64();
            let mut data = data.volume(db(p.volume)).playback_rate(rate).panning(pan);
            if p.looped {
                data = data.loop_region(..);
            }
            if p.fade_in > 0.0 {
                data = data.fade_in_tween(tween(p.fade_in));
            }
            match (&mut hrtf_track, p.bus) {
                (Some((track, _)), _) => track.play(data).map(Handle::Streaming).map_err(|e| e.to_string()),
                (None, None) => self.manager.play(data).map(Handle::Streaming).map_err(|e| e.to_string()),
                (None, Some(bus)) => match self.track(bus) {
                    Some(bus) => bus.track.play(data).map(Handle::Streaming).map_err(|e| e.to_string()),
                    None => return,
                },
            }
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
                (None, None) => self.manager.play(data).map(Handle::Static).map_err(|e| e.to_string()),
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
            match self.manager.add_sub_track(builder) {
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

impl AudioBackend for KiraBackend {
    fn apply(&mut self, commands: Vec<AudioCommand>) {
        self.sounds.retain(|_, (h, _)| h.state() != PlaybackState::Stopped);
        self.hrtf_tracks.retain(|id, _| self.sounds.contains_key(id));
        // Keep a bounded history to distinguish completed tracks from tracks
        // that failed to start, even after another command pruned the handle.
        while self.durations.len() > 8192 {
            let oldest = self.durations.keys().filter(|id| !self.sounds.contains_key(id)).min().copied();
            let Some(oldest) = oldest else { break };
            self.durations.remove(&oldest);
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
                    self.manager.main_track().set_volume(db(volume), tween(0.0));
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
