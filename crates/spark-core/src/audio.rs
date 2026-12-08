//! Audio commands. The game queues commands; a backend (`spark-audio`, kira) plays them at the end of
//! the frame. Without a backend (headless, tests) everything is silently ignored.

use std::path::PathBuf;

use glam::Vec3;

use crate::scene::{ObjectId, Scene};
use crate::world::World;

/// Where a 3D sound comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SoundSource {
    Point(Vec3),
    /// Follows the object; stays at its last position if the object is destroyed.
    Object(ObjectId),
}

/// How much of a sound comes through a wall.
const BEHIND_WALL: f32 = 0.3;

/// A sound whose volume and pan follow the camera (the listener).
#[derive(Clone, Copy, Debug)]
struct Spatial {
    id: SoundId,
    source: SoundSource,
    last_pos: Vec3,
    volume: f32,
    range: f32,
    /// Walls between the camera and the sound make it quieter.
    occlusion: bool,
    /// 1 = free, down to [`BEHIND_WALL`].
    open: f32,
    fresh: bool,
    sent: (f32, f32),
    hrtf: bool,
}

/// Handle to a playing sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SoundId(pub u64);

/// A managed sequence of music tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlaylistId(pub u64);

struct Playlist {
    id: PlaylistId,
    tracks: Vec<PathBuf>,
    index: usize,
    sound: Option<SoundId>,
    outgoing: Vec<SoundId>,
    params: PlayParams,
    crossfade: f32,
    repeat: bool,
    playing: bool,
    paused: bool,
    failures: usize,
}

/// A mixer bus ("music", "sfx", "ui", ...): a group of sounds with its own volume, stop and pause.
/// Created by name with [`Audio::bus`]. Sounds without a bus go straight to the master output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BusId(pub u32);

/// How to play a sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayParams {
    /// Mixer bus; `None` = master.
    pub bus: Option<BusId>,
    /// Linear volume: 0 = silent, 1 = original, >1 = louder.
    pub volume: f32,
    /// Playback speed: 1 = normal, 2 = one octave up.
    pub pitch: f32,
    /// -1 = left, 0 = center, 1 = right.
    pub pan: f32,
    pub looped: bool,
    /// Fade-in time in seconds.
    pub fade_in: f32,
    /// Use analytic binaural spatialization for a positional sound.
    pub hrtf: bool,
}

impl Default for PlayParams {
    fn default() -> Self {
        Self { bus: None, volume: 1.0, pitch: 1.0, pan: 0.0, looped: false, fade_in: 0.0, hrtf: false }
    }
}

/// A queued audio operation (`fade` values are in seconds).
#[derive(Clone, Debug, PartialEq)]
pub enum AudioCommand {
    Play {
        id: SoundId,
        path: PathBuf,
        params: PlayParams,
    },
    Stop {
        id: SoundId,
        fade: f32,
    },
    Pause {
        id: SoundId,
        paused: bool,
        fade: f32,
    },
    SetVolume {
        id: SoundId,
        volume: f32,
        fade: f32,
    },
    SetPitch {
        id: SoundId,
        pitch: f32,
        fade: f32,
    },
    SetPan {
        id: SoundId,
        pan: f32,
    },
    /// Direction from the listener to the source in listener coordinates.
    SetDirection {
        id: SoundId,
        direction: Vec3,
    },
    StopAll {
        fade: f32,
    },
    MasterVolume {
        volume: f32,
    },
    BusVolume {
        bus: BusId,
        volume: f32,
        fade: f32,
    },
    /// Stops every sound on the bus.
    StopBus {
        bus: BusId,
        fade: f32,
    },
    /// Pauses (`true`) or resumes every sound on the bus.
    PauseBus {
        bus: BusId,
        paused: bool,
        fade: f32,
    },
    /// Low-pass filter (Hz) and reverb (0..1) of a bus.
    BusEffects {
        bus: BusId,
        effects: BusEffects,
        fade: f32,
    },
    /// Forget every decoded sound (game reload): frees memory, changed files are read again.
    ClearCache,
}

/// Effects of a mixer bus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BusEffects {
    /// Frequencies above are damped (Hz; 20000 = off).
    pub lowpass: f32,
    /// Share of the reverb in the mix (0 = off).
    pub reverb: f32,
    /// Size of the room (0..1): how long the reverb rings.
    pub room: f32,
    /// Compressor threshold in dB; ratio 1 disables compression.
    pub compressor_threshold: f32,
    pub compressor_ratio: f32,
    pub compressor_attack: f32,
    pub compressor_release: f32,
    pub compressor_makeup: f32,
    /// Low shelf, mid bell and high shelf gains in decibels.
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    pub eq_low_frequency: f32,
    pub eq_mid_frequency: f32,
    pub eq_high_frequency: f32,
    pub eq_mid_q: f32,
    /// Delay time in seconds, feedback and wet mix in 0..1.
    pub delay_time: f32,
    pub delay_feedback: f32,
    pub delay_mix: f32,
}

impl Default for BusEffects {
    fn default() -> Self {
        Self {
            lowpass: 20_000.0,
            reverb: 0.0,
            room: 0.8,
            compressor_threshold: -12.0,
            compressor_ratio: 1.0,
            compressor_attack: 0.01,
            compressor_release: 0.1,
            compressor_makeup: 0.0,
            eq_low: 0.0,
            eq_mid: 0.0,
            eq_high: 0.0,
            eq_low_frequency: 200.0,
            eq_mid_frequency: 1000.0,
            eq_high_frequency: 5000.0,
            eq_mid_q: 1.0,
            delay_time: 0.5,
            delay_feedback: 0.0,
            delay_mix: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
struct BusState {
    effects: BusEffects,
    name: String,
    volume: f32,
    paused: bool,
}

/// The state of the audio output device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceStatus {
    /// An output device is open and playing.
    Active,
    /// The device disappeared; the backend is reopening it. Nothing is audible during the gap.
    Lost,
    /// The engine reopened a device after losing one: it plays again.
    Recovered,
    /// No output device is open: a headless host, no sound card, `--mute`, or every reopen failed.
    Unavailable,
}

impl DeviceStatus {
    /// Stable slug for the mixer dump and the log line (`"active"`, `"recovered"`, ...).
    pub fn code(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Lost => "lost",
            Self::Recovered => "recovered",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The last thing that happened to the output device: the coded event the log line carries too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceEvent {
    /// A device was opened.
    Opened,
    /// The OS reported an error on the output stream (unplugged, driver reset, default changed).
    StreamError,
    /// No device is open and a reopen attempt is pending.
    Lost,
    /// A lost device was reopened: the mixer was restored and the playlists resumed.
    Reopened,
    /// A reopen attempt failed; the next one is later.
    ReopenFailed,
    /// Every reopen attempt failed: audio stays off until the process makes a new backend.
    GaveUp,
    /// There was nothing to open (headless host, no default output device, muted).
    NoDevice,
    /// A device was asked for and could not be opened.
    OpenFailed,
    /// The backend cannot say what its device is doing (the default of [`AudioBackend::report`]).
    Unreported,
}

impl DeviceEvent {
    /// Stable slug for the mixer dump and the log line (`"stream-error"`, `"reopened"`, ...).
    pub fn code(self) -> &'static str {
        match self {
            Self::Opened => "opened",
            Self::StreamError => "stream-error",
            Self::Lost => "lost",
            Self::Reopened => "reopened",
            Self::ReopenFailed => "reopen-failed",
            Self::GaveUp => "gave-up",
            Self::NoDevice => "no-device",
            Self::OpenFailed => "open-failed",
            Self::Unreported => "unreported",
        }
    }
}

/// Longest device and bus name a dump keeps, so a runaway driver or game string cannot flood the document.
pub const MAX_DEVICE_NAME: usize = 96;
/// Buses a dump lists; the rest are counted in [`MixerDump::buses_omitted`].
pub const MAX_DUMP_BUSES: usize = 32;
/// A gap longer than this is reported as this (a backend cannot stall the truth beyond a minute).
pub const MAX_GAP_MS: u32 = 60_000;

/// What the audio backend knows about its output device and its own memory: the half of a
/// [`MixerDump`] the world cannot compute.
#[derive(Clone, Debug, PartialEq)]
pub struct BackendReport {
    /// Name of the open device (`""` when none is open).
    pub device: String,
    pub status: DeviceStatus,
    pub event: DeviceEvent,
    /// Device losses this backend recovered from (0 = never lost).
    pub recoveries: u32,
    /// How long the last loss was silent, in milliseconds (capped at [`MAX_GAP_MS`]).
    pub last_gap_ms: u32,
    /// Sounds playing right now, counted by the backend.
    pub active_streams: u32,
    /// Distinct decoded files this backend keeps in memory.
    pub cache_entries: u32,
}

/// One bus of a mixer dump.
#[derive(Clone, Debug, PartialEq)]
pub struct BusDump {
    pub name: String,
    /// Linear volume, as the game set it.
    pub volume: f32,
    pub paused: bool,
    pub effects: BusEffects,
}

/// The mixer as a tool reads it: sorted by name, bounded, and honest about the device.
#[derive(Clone, Debug, PartialEq)]
pub struct MixerDump {
    /// Name of the open device (`""` when none is open).
    pub device: String,
    pub status: DeviceStatus,
    pub event: DeviceEvent,
    pub recoveries: u32,
    pub last_gap_ms: u32,
    /// Linear master volume, as the game set it.
    pub master_volume: f32,
    /// Buses sorted by name (at most [`MAX_DUMP_BUSES`]).
    pub buses: Vec<BusDump>,
    /// Buses past the dump's bound.
    pub buses_omitted: usize,
    pub active_streams: u32,
    pub cache_entries: u32,
}

/// Something that can play sounds (see `spark-audio`).
/// `Send`: a world (and its backends) may be built on one thread and used on another (the editor builds its preview off
/// the UI thread).
pub trait AudioBackend: Send {
    /// Executes the queued commands of this frame (in order).
    fn apply(&mut self, commands: Vec<AudioCommand>);
    /// Is this sound still playing?
    fn is_playing(&self, id: SoundId) -> bool;
    /// Includes sounds that are currently fading out.
    fn is_active(&self, id: SoundId) -> bool {
        self.is_playing(id)
    }
    /// Playback position and full duration in source seconds, when available.
    fn progress(&self, _id: SoundId) -> Option<(f64, f64)> {
        None
    }
    /// Device and stream facts for [`Audio::mixer_dump`]. `None` (the default) is a backend that cannot say
    /// anything about its device; the dump then reports the honest [`DeviceEvent::Unreported`].
    fn report(&self) -> Option<BackendReport> {
        None
    }
    /// Changes when the backend opened a different output device. [`Audio::flush`] re-sends the mixer and resumes
    /// the playlists on a change, so a backend that never loses its device keeps returning 0.
    fn device_epoch(&self) -> u64 {
        0
    }
    /// Whether the backend can play right now: `false` while its output device is gone. A playlist is not advanced
    /// while audio is silent, so losing a device and reopening one does not skip a track.
    fn is_device_ready(&self) -> bool {
        true
    }
}

/// Audio queue + backend.
#[derive(Default)]
pub struct Audio {
    commands: Vec<AudioCommand>,
    next_id: u64,
    master_volume: f32,
    master_set: bool,
    spatial: Vec<Spatial>,
    buses: Vec<BusState>,
    backend: Option<Box<dyn AudioBackend>>,
    playlists: Vec<Playlist>,
    next_playlist: u64,
    /// The backend's device generation the mixer was last restored for (see [`Audio::flush`]).
    device_epoch: u64,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("queued", &self.commands.len())
            .field("master_volume", &self.master_volume())
            .field("backend", &self.backend.is_some())
            .finish()
    }
}

impl Audio {
    pub fn set_backend(&mut self, backend: Box<dyn AudioBackend>) {
        self.backend = Some(backend);
    }

    pub fn has_backend(&self) -> bool {
        self.backend.is_some()
    }

    /// Starts a playlist. Track paths are resolved before reaching this API.
    pub fn playlist(&mut self, tracks: Vec<PathBuf>, mut params: PlayParams, crossfade: f32, repeat: bool) -> Result<PlaylistId, String> {
        if tracks.is_empty() {
            return Err("a playlist needs at least one track".into());
        }
        if !crossfade.is_finite() || crossfade < 0.0 {
            return Err("playlist crossfade must be finite and non-negative".into());
        }
        params.looped = false;
        self.next_playlist = self.next_playlist.checked_add(1).ok_or("playlist id space exhausted")?;
        let id = PlaylistId(self.next_playlist);
        let sound = self.backend.is_some().then(|| self.play(tracks[0].clone(), params));
        self.playlists.push(Playlist {
            id,
            tracks,
            index: 0,
            sound,
            outgoing: Vec::new(),
            params,
            crossfade,
            repeat,
            playing: true,
            paused: false,
            failures: 0,
        });
        Ok(id)
    }

    pub fn playlist_status(&self, id: PlaylistId) -> Option<(usize, bool)> {
        self.playlists.iter().find(|p| p.id == id).map(|p| (p.index, p.playing))
    }

    pub fn playlist_paused(&self, id: PlaylistId) -> Option<bool> {
        self.playlists.iter().find(|p| p.id == id).map(|p| p.paused)
    }

    pub fn pause_playlist(&mut self, id: PlaylistId, paused: bool, fade: f32) -> bool {
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else { return false };
        p.paused = paused;
        if let Some(id) = p.sound {
            self.commands.push(AudioCommand::Pause { id, paused, fade });
        }
        for &id in &p.outgoing {
            self.commands.push(AudioCommand::Pause { id, paused, fade });
        }
        true
    }

    pub fn stop_playlist(&mut self, id: PlaylistId, fade: f32) -> bool {
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else { return false };
        p.playing = false;
        p.paused = false;
        let sound = p.sound.take();
        let outgoing = std::mem::take(&mut p.outgoing);
        if let Some(sound) = sound {
            self.stop(sound, fade);
        }
        for sound in outgoing {
            self.stop(sound, fade);
        }
        true
    }

    /// Restart the current track of a stopped playlist.
    pub fn play_playlist(&mut self, id: PlaylistId) -> bool {
        let Some(pos) = self.playlists.iter().position(|p| p.id == id) else { return false };
        if self.playlists[pos].playing {
            return true;
        }
        let mut p = self.playlists.remove(pos);
        p.failures = 0;
        p.playing = true;
        p.paused = false;
        p.sound = self.backend.is_some().then(|| self.play(p.tracks[p.index].clone(), p.params));
        self.playlists.insert(pos, p);
        true
    }

    pub fn remove_playlist(&mut self, id: PlaylistId, fade: f32) -> bool {
        let Some(pos) = self.playlists.iter().position(|p| p.id == id) else { return false };
        let p = self.playlists.remove(pos);
        if let Some(sound) = p.sound {
            self.stop(sound, fade);
        }
        for sound in p.outgoing {
            self.stop(sound, fade);
        }
        true
    }

    pub fn next_playlist_track(&mut self, id: PlaylistId) -> bool {
        let Some(pos) = self.playlists.iter().position(|p| p.id == id) else { return false };
        let mut p = self.playlists.remove(pos);
        self.advance_playlist(&mut p);
        self.playlists.insert(pos, p);
        true
    }

    fn advance_playlist(&mut self, playlist: &mut Playlist) {
        let next = if playlist.index + 1 < playlist.tracks.len() {
            Some(playlist.index + 1)
        } else if playlist.repeat {
            Some(0)
        } else {
            None
        };
        if let Some(sound) = playlist.sound.take() {
            self.stop(sound, playlist.crossfade);
            if playlist.crossfade > 0.0 {
                playlist.outgoing.push(sound);
            }
        }
        let Some(next) = next else {
            playlist.playing = false;
            return;
        };
        playlist.index = next;
        let mut params = playlist.params;
        params.fade_in = playlist.crossfade;
        playlist.sound = self.backend.is_some().then(|| self.play(playlist.tracks[next].clone(), params));
        playlist.playing = true;
        playlist.paused = false;
    }

    fn update_playlists(&mut self) {
        if self.backend.is_none() {
            return;
        }
        // A backend that lost its device may have reopened it: restore before the playlists notice dead handles.
        self.restore_mixer();
        // While the device is gone there is nothing to decide: the playlist resumes on its track when audio returns.
        if self.backend.as_ref().is_some_and(|b| !b.is_device_ready()) {
            return;
        }
        let playlists = std::mem::take(&mut self.playlists);
        for mut p in playlists {
            p.outgoing.retain(|sound| {
                self.commands.iter().any(|command| matches!(command, AudioCommand::Play { id, .. } if id == sound))
                    || self.backend.as_ref().is_some_and(|b| b.is_active(*sound))
            });
            if p.playing && !p.paused && p.sound.is_none() {
                p.sound = Some(self.play(p.tracks[p.index].clone(), p.params));
            }
            if p.playing
                && !p.paused
                && let Some(sound) = p.sound
            {
                let info = self.backend.as_ref().and_then(|b| b.progress(sound));
                let playing = self.is_playing(sound);
                if info.is_some() {
                    p.failures = 0;
                }
                let has_next = p.repeat || p.index + 1 < p.tracks.len();
                let transition = has_next
                    && info.is_some_and(|(position, duration)| {
                        let remaining = (duration - position).max(0.0) / f64::from(p.params.pitch.max(0.01));
                        remaining <= f64::from(p.crossfade).min(duration * 0.5)
                    });
                if transition || !playing {
                    if !playing && info.is_none() {
                        p.failures += 1;
                    }
                    if p.failures >= p.tracks.len() {
                        p.playing = false;
                        p.sound = None;
                    } else {
                        self.advance_playlist(&mut p);
                    }
                }
            }
            self.playlists.push(p);
        }
    }

    /// Queues a sound. `path` should already be resolved (see `Assets::resolve`).
    pub fn play(&mut self, path: impl Into<PathBuf>, params: PlayParams) -> SoundId {
        self.next_id += 1;
        let id = SoundId(self.next_id);
        self.commands.push(AudioCommand::Play { id, path: path.into(), params });
        id
    }

    /// Queues a 3D sound: louder near the camera, silent beyond `range` meters, panned left/right.
    pub fn play_at(&mut self, path: impl Into<PathBuf>, params: PlayParams, source: SoundSource, range: f32) -> SoundId {
        let id = self.play(path, params);
        let last_pos = match source {
            SoundSource::Point(p) => p,
            SoundSource::Object(_) => Vec3::ZERO,
        };
        self.spatial.push(Spatial {
            id,
            source,
            last_pos,
            volume: params.volume,
            range: range.max(0.01),
            occlusion: false,
            open: 1.0,
            fresh: true,
            sent: (-1.0, 0.0),
            hrtf: params.hrtf,
        });
        id
    }

    /// Turns the damping by walls of a 3D sound on or off.
    pub fn set_occlusion(&mut self, id: SoundId, on: bool) {
        if let Some(s) = self.spatial.iter_mut().find(|s| s.id == id) {
            s.occlusion = on;
        }
    }

    /// Looks for walls between the camera and the sounds that ask for it.
    fn update_occlusion(&mut self, scene: &Scene, physics: &crate::physics::Physics) {
        let cam = scene.camera.position;
        for s in self.spatial.iter_mut().filter(|s| s.occlusion) {
            let (at, ignore) = match s.source {
                SoundSource::Point(p) => (p, None),
                SoundSource::Object(o) if scene.contains(o) => (scene.world_position(o), Some(o)),
                SoundSource::Object(_) => (s.last_pos, None),
            };
            let d = at.distance(cam);
            // The last bit is the thing that makes the sound.
            let blocked = d > 0.2 && d < s.range && physics.raycast(cam, at - cam, d - 0.1, ignore).is_some();
            s.open = if blocked { BEHIND_WALL } else { 1.0 };
        }
    }

    /// Where a 3D sound is now: what it keeps when its object is gone before the next update.
    pub fn note_position(&mut self, id: SoundId, at: Vec3) {
        if let Some(s) = self.spatial.iter_mut().find(|s| s.id == id) {
            s.last_pos = at;
        }
    }

    /// Moves a 3D sound (no effect on normal sounds).
    pub fn set_source(&mut self, id: SoundId, source: SoundSource) {
        if let Some(s) = self.spatial.iter_mut().find(|s| s.id == id) {
            s.source = source;
        }
    }

    pub fn is_spatial(&self, id: SoundId) -> bool {
        self.spatial.iter().any(|s| s.id == id)
    }

    /// Recomputes volume / pan of 3D sounds from the camera. Called by `run_frame` before `flush`.
    pub fn update_spatial(&mut self, scene: &Scene) {
        if self.spatial.is_empty() {
            return;
        }
        let cam = scene.camera.position;
        let right = scene.camera.right();
        let up = scene.camera.up();
        let forward = scene.camera.forward();
        let mut spatial = std::mem::take(&mut self.spatial);
        spatial.retain(|s| s.fresh || self.is_playing(s.id));
        for s in &mut spatial {
            if let SoundSource::Object(o) = s.source {
                if scene.contains(o) {
                    s.last_pos = scene.world_position(o);
                }
            } else if let SoundSource::Point(p) = s.source {
                s.last_pos = p;
            }
            let to = s.last_pos - cam;
            let d = to.length();
            let near = (1.0 - d / s.range).clamp(0.0, 1.0);
            let gain = near * near * s.volume * s.open;
            // Close sounds are centered; far ones are panned harder.
            let pan = if d > 0.001 { to.normalize().dot(right) * 0.85 * (d / 2.0).min(1.0) } else { 0.0 };
            if s.hrtf {
                let direction = to.normalize_or_zero();
                self.commands.push(AudioCommand::SetDirection {
                    id: s.id,
                    direction: Vec3::new(direction.dot(right), direction.dot(up), direction.dot(forward)),
                });
            }
            if s.fresh {
                s.fresh = false;
                for c in self.commands.iter_mut() {
                    if let AudioCommand::Play { id, params, .. } = c
                        && *id == s.id
                    {
                        params.volume = gain;
                        params.pan = if s.hrtf { 0.0 } else { pan };
                    }
                }
                s.sent = (gain, pan);
                continue;
            }
            if (gain - s.sent.0).abs() > 0.002 {
                self.commands.push(AudioCommand::SetVolume { id: s.id, volume: gain, fade: 0.05 });
            }
            if !s.hrtf && (pan - s.sent.1).abs() > 0.01 {
                self.commands.push(AudioCommand::SetPan { id: s.id, pan });
            }
            s.sent = (gain, pan);
        }
        self.spatial = spatial;
    }

    /// Bus by name, created on first use (volume 1, playing).
    pub fn bus(&mut self, name: &str) -> BusId {
        if let Some(i) = self.buses.iter().position(|b| b.name == name) {
            return BusId(i as u32);
        }
        self.buses.push(BusState { name: name.to_string(), effects: BusEffects::default(), volume: 1.0, paused: false });
        BusId(self.buses.len() as u32 - 1)
    }

    /// Names of all buses created so far.
    pub fn bus_names(&self) -> Vec<&str> {
        self.buses.iter().map(|b| b.name.as_str()).collect()
    }

    pub fn bus_effects(&self, bus: BusId) -> BusEffects {
        self.buses.get(bus.0 as usize).map(|b| b.effects).unwrap_or_default()
    }

    pub fn set_bus_effects(&mut self, bus: BusId, effects: BusEffects, fade: f32) {
        if let Some(b) = self.buses.get_mut(bus.0 as usize) {
            let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
            let effects = BusEffects {
                lowpass: finite(effects.lowpass, b.effects.lowpass).clamp(20.0, 20_000.0),
                reverb: finite(effects.reverb, b.effects.reverb).clamp(0.0, 1.0),
                room: finite(effects.room, b.effects.room).clamp(0.0, 1.0),
                compressor_threshold: finite(effects.compressor_threshold, b.effects.compressor_threshold).clamp(-80.0, 0.0),
                compressor_ratio: finite(effects.compressor_ratio, b.effects.compressor_ratio).clamp(1.0, 100.0),
                compressor_attack: finite(effects.compressor_attack, b.effects.compressor_attack).clamp(0.001, 10.0),
                compressor_release: finite(effects.compressor_release, b.effects.compressor_release).clamp(0.001, 10.0),
                compressor_makeup: finite(effects.compressor_makeup, b.effects.compressor_makeup).clamp(-24.0, 24.0),
                eq_low: finite(effects.eq_low, b.effects.eq_low).clamp(-24.0, 24.0),
                eq_mid: finite(effects.eq_mid, b.effects.eq_mid).clamp(-24.0, 24.0),
                eq_high: finite(effects.eq_high, b.effects.eq_high).clamp(-24.0, 24.0),
                eq_low_frequency: finite(effects.eq_low_frequency, b.effects.eq_low_frequency).clamp(20.0, 20_000.0),
                eq_mid_frequency: finite(effects.eq_mid_frequency, b.effects.eq_mid_frequency).clamp(20.0, 20_000.0),
                eq_high_frequency: finite(effects.eq_high_frequency, b.effects.eq_high_frequency).clamp(20.0, 20_000.0),
                eq_mid_q: finite(effects.eq_mid_q, b.effects.eq_mid_q).clamp(0.1, 20.0),
                delay_time: finite(effects.delay_time, b.effects.delay_time).clamp(0.001, 2.0),
                delay_feedback: finite(effects.delay_feedback, b.effects.delay_feedback).clamp(0.0, 0.99),
                delay_mix: finite(effects.delay_mix, b.effects.delay_mix).clamp(0.0, 1.0),
            };
            b.effects = effects;
            self.commands.push(AudioCommand::BusEffects { bus, effects, fade: finite(fade, 0.0).max(0.0) });
        }
    }

    pub fn bus_volume(&self, bus: BusId) -> f32 {
        self.buses.get(bus.0 as usize).map_or(1.0, |b| b.volume)
    }

    pub fn set_bus_volume(&mut self, bus: BusId, volume: f32, fade: f32) {
        if let Some(b) = self.buses.get_mut(bus.0 as usize) {
            b.volume = volume.max(0.0);
            self.commands.push(AudioCommand::BusVolume { bus, volume: b.volume, fade });
        }
    }

    pub fn bus_paused(&self, bus: BusId) -> bool {
        self.buses.get(bus.0 as usize).is_some_and(|b| b.paused)
    }

    pub fn pause_bus(&mut self, bus: BusId, paused: bool, fade: f32) {
        if let Some(b) = self.buses.get_mut(bus.0 as usize) {
            b.paused = paused;
            self.commands.push(AudioCommand::PauseBus { bus, paused, fade });
        }
    }

    pub fn stop_bus(&mut self, bus: BusId, fade: f32) {
        self.commands.push(AudioCommand::StopBus { bus, fade });
    }

    pub fn stop(&mut self, id: SoundId, fade: f32) {
        self.commands.push(AudioCommand::Stop { id, fade });
    }

    pub fn set_volume(&mut self, id: SoundId, volume: f32, fade: f32) {
        if let Some(s) = self.spatial.iter_mut().find(|s| s.id == id) {
            s.volume = volume;
            return;
        }
        self.commands.push(AudioCommand::SetVolume { id, volume, fade });
    }

    pub fn set_pitch(&mut self, id: SoundId, pitch: f32, fade: f32) {
        self.commands.push(AudioCommand::SetPitch { id, pitch, fade });
    }

    pub fn set_pan(&mut self, id: SoundId, pan: f32) {
        self.commands.push(AudioCommand::SetPan { id, pan });
    }

    /// Drops the backend's decoded sounds (called on game reload).
    pub fn clear_cache(&mut self) {
        self.commands.push(AudioCommand::ClearCache);
    }

    /// The mixer as a game finds it at its start: full volume, no effects, nothing paused. Bus numbers stay valid.
    pub fn reset_mixer(&mut self) {
        for i in 0..self.buses.len() {
            let bus = BusId(i as u32);
            if self.buses[i].volume != 1.0 {
                self.set_bus_volume(bus, 1.0, 0.0);
            }
            if self.buses[i].paused {
                self.pause_bus(bus, false, 0.0);
            }
            if self.buses[i].effects != BusEffects::default() {
                self.set_bus_effects(bus, BusEffects::default(), 0.0);
            }
        }
        if self.master_volume() != 1.0 {
            self.set_master_volume(1.0);
        }
    }

    pub fn stop_all(&mut self, fade: f32) {
        self.playlists.clear();
        self.spatial.clear();
        self.commands.push(AudioCommand::StopAll { fade });
    }

    pub fn master_volume(&self) -> f32 {
        if self.master_set { self.master_volume } else { 1.0 }
    }

    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.max(0.0);
        self.master_set = true;
        self.commands.push(AudioCommand::MasterVolume { volume: self.master_volume });
    }

    /// `true` while the sound plays (also for sounds queued this frame). Always `false` without a backend
    /// once the frame that queued it has ended.
    pub fn is_playing(&self, id: SoundId) -> bool {
        let queued = self.commands.iter().rev().find_map(|c| match c {
            AudioCommand::Play { id: i, .. } if *i == id => Some(true),
            AudioCommand::Stop { id: i, .. } if *i == id => Some(false),
            AudioCommand::StopAll { .. } => Some(false),
            _ => None,
        });
        match queued {
            Some(v) => v && self.backend.is_some(),
            None => self.backend.as_ref().is_some_and(|b| b.is_playing(id)),
        }
    }

    /// Commands waiting for the end of the frame.
    pub fn pending(&self) -> &[AudioCommand] {
        &self.commands
    }

    /// Sends queued commands to the backend (or drops them). Called by `run_frame`.
    ///
    /// A backend is applied every frame even with nothing queued: that is when it looks for a lost output device.
    /// A backend that opened a new device has its mixer re-sent and its playlists resumed first
    /// (see [`Audio::restore_mixer`]).
    pub fn flush(&mut self) {
        self.restore_mixer();
        let commands = std::mem::take(&mut self.commands);
        if let Some(b) = self.backend.as_mut() {
            b.apply(commands);
        }
    }

    /// What the mixer is doing, for a tool: the buses the game configured, the master volume, and the backend's
    /// honest device and stream facts. Always available, even with no backend (a headless run), so a report can
    /// state that audio was never opened instead of staying silent about it.
    pub fn mixer_dump(&self) -> MixerDump {
        let report = self.backend.as_ref().and_then(|b| b.report());
        let mut buses: Vec<BusDump> = self
            .buses
            .iter()
            .map(|b| BusDump { name: bound_name(&b.name), volume: b.volume, paused: b.paused, effects: b.effects })
            .collect();
        // Sorted by name: a dump an agent compares between two runs cannot depend on creation order.
        buses.sort_by(|left, right| left.name.cmp(&right.name));
        let buses_omitted = buses.len().saturating_sub(MAX_DUMP_BUSES);
        buses.truncate(MAX_DUMP_BUSES);
        MixerDump {
            device: report.as_ref().map_or_else(String::new, |r| bound_name(&r.device)),
            status: report.as_ref().map_or(DeviceStatus::Unavailable, |r| r.status),
            event: report.as_ref().map_or(DeviceEvent::NoDevice, |r| r.event),
            recoveries: report.as_ref().map_or(0, |r| r.recoveries),
            last_gap_ms: report.as_ref().map_or(0, |r| r.last_gap_ms.min(MAX_GAP_MS)),
            master_volume: self.master_volume(),
            buses,
            buses_omitted,
            active_streams: report.as_ref().map_or(0, |r| r.active_streams),
            cache_entries: report.as_ref().map_or(0, |r| r.cache_entries),
        }
    }

    /// After the backend reopened its output device: the mixer the game configured is authoritative here, so the
    /// world re-sends it (buses, effects, pause, master) and resumes every playing playlist on the track it was on.
    /// A device change is not a track skip: the playlist keeps its index and only the reopened device's latency is
    /// audible. One-shot and 3D sounds are not replayed; their handle died with the old device.
    fn restore_mixer(&mut self) {
        let Some(backend) = self.backend.as_mut() else { return };
        let epoch = backend.device_epoch();
        if epoch == self.device_epoch {
            return;
        }
        self.device_epoch = epoch;
        if self.master_set {
            self.commands.push(AudioCommand::MasterVolume { volume: self.master_volume });
        }
        for index in 0..self.buses.len() {
            let bus = BusId(index as u32);
            let volume = self.buses[index].volume;
            let effects = self.buses[index].effects;
            let paused = self.buses[index].paused;
            self.commands.push(AudioCommand::BusVolume { bus, volume, fade: 0.0 });
            self.commands.push(AudioCommand::BusEffects { bus, effects, fade: 0.0 });
            self.commands.push(AudioCommand::PauseBus { bus, paused, fade: 0.0 });
        }
        let mut playlists = std::mem::take(&mut self.playlists);
        for playlist in &mut playlists {
            playlist.failures = 0;
            if !playlist.playing || playlist.paused {
                continue;
            }
            let mut params = playlist.params;
            // Fade in: the new device must not click, and a crossfading playlist keeps its gap bounded to the reopen.
            params.fade_in = playlist.crossfade;
            playlist.sound = Some(self.play(playlist.tracks[playlist.index].clone(), params));
        }
        self.playlists = playlists;
    }
}

/// A device name cut to [`MAX_DEVICE_NAME`] characters, on a character boundary.
fn bound_name(name: &str) -> String {
    match name.char_indices().nth(MAX_DEVICE_NAME) {
        Some((at, _)) => name[..at].to_string(),
        None => name.to_string(),
    }
}

/// Flushes the audio queue of `world`.
pub fn flush(world: &mut World) {
    world.audio.update_playlists();
    world.audio.update_occlusion(&world.scene, &world.physics);
    world.audio.update_spatial(&world.scene);
    world.audio.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binaural_source_sends_listener_relative_direction() {
        let mut world = World::new();
        world.scene.camera.position = Vec3::ZERO;
        let source = world.scene.camera.right() * 5.0;
        let id = world.audio.play_at("a.wav", PlayParams { hrtf: true, ..Default::default() }, SoundSource::Point(source), 10.0);
        world.audio.update_spatial(&world.scene);
        assert!(world.audio.pending().iter().any(|command| matches!(
            command, AudioCommand::Play { params, .. } if params.hrtf && params.pan == 0.0
        )));
        assert!(world.audio.pending().iter().any(|command| matches!(
            command, AudioCommand::SetDirection { id: sound, direction } if *sound == id && direction.x > 0.99
        )));
    }

    #[test]
    fn playlist_crossfades_and_pause_holds_the_current_track() {
        struct Playing;
        impl AudioBackend for Playing {
            fn apply(&mut self, _: Vec<AudioCommand>) {}
            fn is_playing(&self, _: SoundId) -> bool {
                true
            }
            fn progress(&self, _: SoundId) -> Option<(f64, f64)> {
                Some((9.0, 10.0))
            }
        }
        let mut audio = Audio::default();
        audio.set_backend(Box::new(Playing));
        let id = audio.playlist(vec!["one.ogg".into(), "two.ogg".into()], PlayParams::default(), 2.0, false).unwrap();
        audio.flush();
        audio.pause_playlist(id, true, 0.0);
        audio.update_playlists();
        assert_eq!(audio.playlist_status(id), Some((0, true)));
        audio.pause_playlist(id, false, 0.0);
        audio.update_playlists();
        assert_eq!(audio.playlist_status(id), Some((1, true)));
        assert!(audio.pending().iter().any(|c| matches!(c, AudioCommand::Stop { fade, .. } if *fade == 2.0)));
        assert!(audio.pending().iter().any(|c| matches!(c, AudioCommand::Play { params, .. } if params.fade_in == 2.0)));
    }

    /// A backend with a wall at x = 2, seen by every ray to the right.
    struct Wall;
    impl crate::physics::PhysicsBackend for Wall {
        fn step(&mut self, _: &mut World, _: f32) {}
        fn raycast(&self, o: Vec3, d: Vec3, max: f32, _: Option<ObjectId>) -> Option<crate::physics::RayHit> {
            let t = (2.0 - o.x) / d.normalize().x;
            (t > 0.0 && t < max).then(|| crate::physics::RayHit {
                object: ObjectId::from_bits(1),
                point: Vec3::ZERO,
                normal: Vec3::X,
                distance: t,
            })
        }
        fn clear(&mut self) {}
    }

    #[test]
    fn walls_damp_only_sounds_that_ask_for_it() {
        let mut w = World::new();
        w.physics.set_backend(Box::new(Wall));
        w.scene.camera.position = Vec3::ZERO;
        let mut gain = |x: f32, occlusion: bool| {
            let id = w.audio.play_at("a.wav", PlayParams::default(), SoundSource::Point(Vec3::new(x, 0.0, 0.0)), 10.0);
            w.audio.set_occlusion(id, occlusion);
            w.audio.update_occlusion(&w.scene, &w.physics);
            w.audio.update_spatial(&w.scene);
            w.audio
                .pending()
                .iter()
                .rev()
                .find_map(|c| match c {
                    AudioCommand::Play { params, .. } => Some(params.volume),
                    _ => None,
                })
                .unwrap()
        };
        let free = gain(5.0, false);
        assert!((gain(5.0, true) - free * BEHIND_WALL).abs() < 1e-4);
        assert_eq!(gain(-5.0, true), gain(-5.0, false));
    }

    #[test]
    fn a_sound_stays_where_its_object_was() {
        let mut w = World::new();
        w.scene.camera.position = Vec3::ZERO;
        let o = w.spawn_empty();
        w.scene[o].transform.position = Vec3::new(50.0, 0.0, 0.0);
        let id = w.audio.play_at("a.wav", PlayParams::default(), SoundSource::Object(o), 10.0);
        w.audio.note_position(id, w.scene.world_position(o));
        w.scene.destroy(o);
        w.audio.update_spatial(&w.scene);
        let Some(AudioCommand::Play { params, .. }) = w.audio.pending().last() else { panic!("not queued") };
        assert_eq!(params.volume, 0.0, "far away, not in the ear of the listener");
    }

    #[test]
    fn bus_effects_are_kept_and_clamped() {
        let mut a = Audio::default();
        let b = a.bus("sfx");
        assert_eq!(a.bus_effects(b), BusEffects::default());
        a.set_bus_effects(b, BusEffects { lowpass: 1.0, reverb: 2.0, room: 0.5, ..Default::default() }, 0.0);
        assert_eq!(a.bus_effects(b), BusEffects { lowpass: 20.0, reverb: 1.0, room: 0.5, ..Default::default() });
    }

    #[test]
    fn buses_are_named_and_keep_state() {
        let mut a = Audio::default();
        let music = a.bus("music");
        let sfx = a.bus("sfx");
        assert_eq!(a.bus("music"), music);
        assert_ne!(music, sfx);
        a.set_bus_volume(music, 0.25, 1.0);
        a.pause_bus(sfx, true, 0.0);
        assert_eq!(a.bus_volume(music), 0.25);
        assert_eq!(a.bus_volume(sfx), 1.0);
        assert!(a.bus_paused(sfx) && !a.bus_paused(music));
        a.play("x.wav", PlayParams { bus: Some(music), ..Default::default() });
        assert!(matches!(a.pending().last(), Some(AudioCommand::Play { params, .. }) if params.bus == Some(music)));
        assert_eq!(a.bus_names(), vec!["music", "sfx"]);
    }

    #[test]
    fn the_mixer_dump_is_sorted_bounded_and_honest_without_a_backend() {
        let mut a = Audio::default();
        // A headless host is a coded state, not silence about audio: no device, and the dump says so.
        let empty = a.mixer_dump();
        assert_eq!((empty.status, empty.event), (DeviceStatus::Unavailable, DeviceEvent::NoDevice));
        assert_eq!((empty.device.as_str(), empty.buses.len(), empty.master_volume), ("", 0, 1.0));
        assert_eq!((empty.active_streams, empty.cache_entries, empty.recoveries), (0, 0, 0));
        assert_eq!((DeviceStatus::Recovered.code(), DeviceEvent::Reopened.code()), ("recovered", "reopened"));

        // Buses are listed by name (not creation order), with the volume and effects the game set, and the list is
        // bounded: an agent comparing two dumps never depends on creation order or on a runaway bus count.
        // "zz" sorts after "music", so the bounded window keeps the one bus the test asserts on.
        let names: Vec<String> = (0..MAX_DUMP_BUSES + 2).map(|i| format!("zz{i:02}")).collect();
        for name in &names {
            let bus = a.bus(name);
            a.set_bus_volume(bus, 0.5, 0.0);
        }
        let music = a.bus("music");
        a.set_bus_volume(music, 0.25, 0.0);
        a.set_bus_effects(music, BusEffects { reverb: 0.4, ..Default::default() }, 0.0);
        a.set_master_volume(0.5);
        let dump = a.mixer_dump();
        assert_eq!(dump.buses.len(), MAX_DUMP_BUSES);
        assert_eq!(dump.buses_omitted, names.len() + 1 - MAX_DUMP_BUSES);
        assert_eq!(dump.master_volume, 0.5);
        let listed: Vec<&str> = dump.buses.iter().map(|b| b.name.as_str()).collect();
        let mut sorted = listed.clone();
        sorted.sort_unstable();
        assert_eq!(listed, sorted, "the dump is sorted by bus name");
        assert_eq!(listed.first().copied(), Some("music"), "the lowest name is listed first");
        let music_dump = dump.buses.iter().find(|b| b.name == "music").expect("music is listed");
        assert_eq!(music_dump.volume, 0.25);
        assert_eq!(music_dump.effects.reverb, 0.4);
        assert!(!music_dump.paused);
    }

    /// A backend whose output device can disappear and reopen, and which records what the world sent it.
    #[derive(Default)]
    struct FakeDevice {
        epoch: u64,
        ready: bool,
        report: Option<BackendReport>,
        seen: Vec<AudioCommand>,
    }

    struct FakeBackend(std::sync::Arc<std::sync::Mutex<FakeDevice>>);

    impl AudioBackend for FakeBackend {
        fn apply(&mut self, commands: Vec<AudioCommand>) {
            self.0.lock().unwrap().seen.extend(commands);
        }
        fn is_playing(&self, _: SoundId) -> bool {
            self.0.lock().unwrap().ready
        }
        fn report(&self) -> Option<BackendReport> {
            self.0.lock().unwrap().report.clone()
        }
        fn device_epoch(&self) -> u64 {
            self.0.lock().unwrap().epoch
        }
        fn is_device_ready(&self) -> bool {
            self.0.lock().unwrap().ready
        }
    }

    /// A lost device must not cost the game its mixer or its place in the playlist: the new device gets the same bus
    /// volumes and effects, and the playlist resumes on the track it was on instead of skipping one.
    #[test]
    fn a_device_change_keeps_the_mixer_and_resumes_the_playlist() {
        let device = std::sync::Arc::new(std::sync::Mutex::new(FakeDevice { ready: true, ..Default::default() }));
        let mut a = Audio::default();
        a.set_backend(Box::new(FakeBackend(device.clone())));
        let music = a.bus("music");
        a.set_bus_volume(music, 0.25, 0.0);
        a.set_bus_effects(music, BusEffects { reverb: 0.4, ..Default::default() }, 0.0);
        a.set_master_volume(0.5);
        let playlist = a.playlist(vec!["one.ogg".into(), "two.ogg".into()], PlayParams::default(), 0.0, false).unwrap();
        a.flush();
        assert_eq!(a.playlist_status(playlist), Some((0, true)));

        // The device disappears: the world does not know yet, and it must not advance the playlist while it is silent.
        device.lock().unwrap().ready = false;
        a.update_playlists();
        assert_eq!(a.playlist_status(playlist), Some((0, true)), "silent is not a finished track");

        // The backend reopened a different device: same mixer, same track, one new Play.
        {
            let mut d = device.lock().unwrap();
            d.ready = true;
            d.epoch = 1;
            d.report = Some(BackendReport {
                device: "USB Headset".into(),
                status: DeviceStatus::Recovered,
                event: DeviceEvent::Reopened,
                recoveries: 1,
                last_gap_ms: 42,
                active_streams: 1,
                cache_entries: 0,
            });
        }
        a.update_playlists();
        assert_eq!(a.playlist_status(playlist), Some((0, true)), "a device change is not a track skip");
        a.flush();
        let seen = device.lock().unwrap().seen.clone();
        assert!(seen.iter().any(|c| matches!(c, AudioCommand::MasterVolume { volume } if (volume - 0.5).abs() < 1e-6)));
        assert!(
            seen.iter().any(|c| matches!(c, AudioCommand::BusVolume { bus, volume, .. } if *bus == music && (volume - 0.25).abs() < 1e-6))
        );
        assert!(
            seen.iter().any(
                |c| matches!(c, AudioCommand::BusEffects { bus, effects, .. } if *bus == music && (effects.reverb - 0.4).abs() < 1e-6)
            )
        );
        assert_eq!(
            seen.iter().filter(|c| matches!(c, AudioCommand::Play { .. })).count(),
            2,
            "the track is replayed once on the new device"
        );
        assert_eq!(a.bus_volume(music), 0.25, "the mixer the game set is untouched by the device change");
        let dump = a.mixer_dump();
        assert_eq!((dump.status, dump.event), (DeviceStatus::Recovered, DeviceEvent::Reopened));
        assert_eq!((dump.device.as_str(), dump.recoveries, dump.last_gap_ms), ("USB Headset", 1, 42));
    }
}
