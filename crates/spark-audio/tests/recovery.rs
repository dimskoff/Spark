//! W5-AUDIO: a device that disappears mid-session.
//!
//! The output device is `spark_audio::SilentDevice`: a real backend with no hardware behind it, so this test runs on a
//! machine with no speaker, and when the device goes away is decided here instead of by the machine.
//!
//! Frames are driven through `spark_core::audio::flush` on a bare [`World::new`]: that is the audio step a game frame
//! runs (playlists, occlusion, spatial positions, then `Audio::flush`), with no window, no GPU and no output device.

use std::path::PathBuf;

use spark_audio::{KiraBackend, SilentDevice};
use spark_core::audio::{DeviceEvent, DeviceStatus, flush};
use spark_core::{Audio, BusEffects, PlayParams, World};

/// Longest audible gap the test accepts. The gap is measured by the backend, so this is the honest upper bound, not a
/// measurement of this machine.
const MAX_GAP_MS: u32 = 5_000;

/// Wall-clock budget for the reopen. The policy retries on a bounded backoff (a failed attempt waits and doubles), so the
/// test waits for it instead of guessing a frame count, and never hangs on a slow machine.
const RETRY_BUDGET: std::time::Duration = std::time::Duration::from_secs(5);

/// How often the test runs a frame while the reopen is pending.
const RETRY_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// A valid 16-bit PCM mono RIFF wav: `seconds` of a quiet 440 Hz tone at 8 kHz, hand-built so the test needs no audio
/// file and no dev-dependency. spark-audio decodes it with symphonia, so the header has to be a real RIFF one.
fn wav(seconds: f32) -> Vec<u8> {
    const RATE: u32 = 8_000;
    let samples = (RATE as f32 * seconds) as u32;
    let data_bytes = samples * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..samples {
        let t = i as f32 / RATE as f32;
        let value = (t * 2.0 * std::f32::consts::PI * 440.0).sin() * 0.1 * f32::from(i16::MAX);
        out.extend_from_slice(&(value as i16).to_le_bytes());
    }
    out
}

/// The wav files of one test, in a directory of their own that is removed again when the test ends.
struct Tracks(PathBuf);

impl Tracks {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let dir = std::env::temp_dir().join(format!("spark-audio-recovery-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory for the test's wav files");
        Self(dir)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).expect("writing a wav file");
        path
    }
}

impl Drop for Tracks {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One game frame's audio step: nothing here touches a device, a window or the GPU.
fn frame(world: &mut World) {
    flush(world);
}

/// The whole story of a lost device: a mixer and a playlist that survive it, a different device that comes back, and
/// the numbers a tool reads afterwards.
#[test]
fn a_lost_device_reopens_with_the_mixer_and_the_playlist_intact() {
    let tracks = Tracks::new("reopen");
    let first = tracks.write("one.wav", &wav(0.2));
    let second = tracks.write("two.wav", &wav(0.2));

    // The silent device, and the handle that unplugs and replugs it. A silent device is opened once per device.
    let device = SilentDevice::new("Speakers");
    let control = device.control();
    let backend = KiraBackend::open_on(device).expect("a silent device always opens");
    assert_eq!(control.name(), "Speakers");
    assert_eq!(control.opens(), 1, "one open for the first device");

    let mut world = World::new();
    world.audio.set_backend(Box::new(backend));

    // The mixer a game sets up: a music bus at 0.25 with some reverb, and two tracks to play.
    let music = world.audio.bus("music");
    world.audio.set_bus_volume(music, 0.25, 0.0);
    world.audio.set_bus_effects(music, BusEffects { reverb: 0.4, ..Default::default() }, 0.0);
    let playlist = world
        .audio
        .playlist(vec![first, second], PlayParams { bus: Some(music), ..Default::default() }, 0.0, false)
        .expect("two tracks are a playlist");
    frame(&mut world);
    assert_eq!(world.audio.playlist_status(playlist), Some((0, true)));

    // It plays one track and moves on - the next-track call a game makes - so the reopen has a position to keep.
    assert!(world.audio.next_playlist_track(playlist));
    frame(&mut world);
    assert_eq!(world.audio.playlist_status(playlist), Some((1, true)), "the second track plays before the loss");

    let before = world.audio.mixer_dump();
    assert_eq!((before.status, before.event), (DeviceStatus::Active, DeviceEvent::Opened));
    assert_eq!((before.device.as_str(), before.recoveries, before.last_gap_ms), ("Speakers", 0, 0));
    assert!(before.active_streams >= 1, "the backend counts the track it plays: {}", before.active_streams);

    // The device disappears. A frame while it is gone is honest about it, and must not advance the playlist.
    control.lose();
    frame(&mut world);
    let lost = world.audio.mixer_dump();
    assert_eq!(lost.status, DeviceStatus::Lost, "a lost device is lost, not active: {lost:?}");
    assert_ne!(lost.event, DeviceEvent::Opened, "nothing was opened while the device was gone: {lost:?}");
    assert_eq!(lost.recoveries, 0, "nothing has been recovered yet");
    assert!(lost.device.is_empty(), "nothing is open, so the dump names no device: {lost:?}");
    assert_eq!(world.audio.playlist_status(playlist), Some((1, true)), "silent is not a finished track");

    // A short pause, so the measured gap is a real one rather than a same-millisecond round trip.
    std::thread::sleep(std::time::Duration::from_millis(5));

    // The OS hands back a different device - the "default output changed" case - and the engine plays again within the
    // policy's bounded backoff.
    control.restore("USB Headset");
    let deadline = std::time::Instant::now() + RETRY_BUDGET;
    while std::time::Instant::now() < deadline {
        frame(&mut world);
        if world.audio.mixer_dump().status == DeviceStatus::Recovered {
            break;
        }
        std::thread::sleep(RETRY_POLL);
    }
    assert_eq!(world.audio.mixer_dump().status, DeviceStatus::Recovered, "the device came back: {:?}", world.audio.mixer_dump());

    // The frame after the reopen is the one that re-sends the mixer and resumes each playing playlist.
    frame(&mut world);

    let dump = world.audio.mixer_dump();
    assert_eq!((dump.status, dump.event), (DeviceStatus::Recovered, DeviceEvent::Reopened));
    assert_eq!(dump.recoveries, 1, "one loss, one recovery");
    assert!(dump.last_gap_ms > 0, "the gap was measured, not assumed: {dump:?}");
    assert!(dump.last_gap_ms <= MAX_GAP_MS, "the gap is bounded, got {} ms", dump.last_gap_ms);
    assert_eq!(dump.device, "USB Headset", "the dump names the device that plays now");
    assert!(dump.active_streams >= 1, "the playlist plays on the new device: {}", dump.active_streams);

    // The mixer the game set is the mixer the new device gets: same bus, same volume, same effect.
    let bus = dump.buses.iter().find(|b| b.name == "music").expect("the music bus is listed");
    assert_eq!(bus.volume, 0.25);
    assert_eq!(bus.effects.reverb, 0.4);
    assert_eq!(bus.effects, BusEffects { reverb: 0.4, ..Default::default() }, "the effects kept their values");
    assert_eq!(world.audio.bus_volume(music), 0.25);

    // A device change is not a track skip.
    assert_eq!(world.audio.playlist_status(playlist), Some((1, true)), "the same track, still playing");
    assert_eq!(control.name(), "USB Headset");
    assert_eq!(control.opens(), 2, "one open per device: the speakers and the headset");
}

/// A host with no output device at all is a coded state, not a panic, and the slugs a report and a log line carry are
/// part of the contract.
#[test]
fn a_host_with_no_device_is_the_coded_unavailable_state() {
    let dump = Audio::default().mixer_dump();
    assert_eq!(dump.status, DeviceStatus::Unavailable);
    assert_eq!(dump.event, DeviceEvent::NoDevice);
    assert_eq!((dump.status.code(), dump.event.code()), ("unavailable", "no-device"));
    assert_eq!((dump.recoveries, dump.last_gap_ms, dump.active_streams), (0, 0, 0));
    assert!(dump.device.is_empty(), "no device is open: {:?}", dump.device);

    // Status and event slugs are stable: a tool or a log consumer may key on them.
    assert_eq!(DeviceStatus::Active.code(), "active");
    assert_eq!(DeviceStatus::Lost.code(), "lost");
    assert_eq!(DeviceStatus::Recovered.code(), "recovered");
    assert_eq!(DeviceEvent::Opened.code(), "opened");
    assert_eq!(DeviceEvent::StreamError.code(), "stream-error");
    assert_eq!(DeviceEvent::Lost.code(), "lost");
    assert_eq!(DeviceEvent::Reopened.code(), "reopened");
    assert_eq!(DeviceEvent::ReopenFailed.code(), "reopen-failed");
    assert_eq!(DeviceEvent::GaveUp.code(), "gave-up");
    assert_eq!(DeviceEvent::OpenFailed.code(), "open-failed");
    assert_eq!(DeviceEvent::Unreported.code(), "unreported");
}
