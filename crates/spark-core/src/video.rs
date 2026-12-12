//! Video playback: a `.spv` clip decoded at runtime with no system codec.
//!
//! A game loads a clip with [`load`]; the engine decodes the first frame into a texture that a material can sample,
//! then [`update`] (run in the animation phase) advances the playback clock and uploads newly decoded frames. The
//! embedded WAV soundtrack is played and paused with the clip, so picture and sound stay together.
//!
//! The format and the decoder live in the `spark-video` crate. This module is the world-side glue: one texture per
//! clip, an audio handle for its soundtrack and the list of clips the frame loop updates.

use crate::assets::{Assets, ImageData, TextureId};
use crate::audio::{Audio, PlayParams, SoundId};
use crate::world::World;
use spark_video::{Decoder, Player};

/// The most clips in one world. Each clip holds a decoder thread and a full frame texture, so this is already a
/// generous amount of video memory; a game that needs more can destroy clips it no longer shows.
pub const MAX_VIDEOS: usize = 32;

/// Volume a soundtrack may use. Negative or non-finite values are ignored instead of reaching the backend.
const MAX_VOLUME: f32 = 16.0;

/// A loaded clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VideoId(pub u64);

/// How [`load`] starts a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoOptions {
    /// Start again at the first frame instead of ending (the soundtrack restarts too).
    pub looping: bool,
    /// Linear volume of the embedded soundtrack (1 = original).
    pub volume: f32,
    /// Start playing immediately. `false` shows the first frame and waits for `play`.
    pub autoplay: bool,
}

impl Default for VideoOptions {
    fn default() -> Self {
        Self { looping: false, volume: 1.0, autoplay: false }
    }
}

/// One playing clip: its decoder, the texture that shows the current frame and its soundtrack.
#[derive(Debug)]
pub struct Video {
    player: Player,
    texture: TextureId,
    /// The embedded WAV soundtrack, when the clip has one. It is created paused so that `play` can resume it.
    sound: Option<SoundId>,
    volume: f32,
    /// The `video_ended` event is queued once, not every frame after the clip ended.
    reported_ended: bool,
}

impl Video {
    /// Frame size, rate and length of the clip.
    pub fn info(&self) -> spark_video::Info {
        self.player.info()
    }

    /// The texture that shows the frame at the playback position. It updates as the clip plays.
    pub fn texture(&self) -> TextureId {
        self.texture
    }

    /// Playback position in seconds. It follows the simulation clock, so it is deterministic.
    pub fn time(&self) -> f32 {
        self.player.time()
    }

    /// The frame the texture shows now.
    pub fn frame(&self) -> u32 {
        self.player.frame()
    }

    /// Whether the clock is advancing.
    pub fn playing(&self) -> bool {
        self.player.playing()
    }

    /// Whether a non-looping clip reached its end.
    pub fn ended(&self) -> bool {
        self.player.ended()
    }

    /// The soundtrack volume (1 = original).
    pub fn volume(&self) -> f32 {
        self.volume
    }

    /// Whether the clip wraps to the first frame instead of ending.
    pub fn looping(&self) -> bool {
        self.player.looping()
    }

    /// Changes looping on a running clip. Turning it off while the clip is at its end leaves it ended.
    pub fn set_looping(&mut self, on: bool) {
        self.player.set_looping(on);
    }

    /// Starts or resumes playback; an ended clip starts again from the first frame.
    pub fn play(&mut self, audio: &mut Audio) -> Result<(), String> {
        let resume = !self.player.playing() || self.player.time() >= self.player.info().duration;
        self.player.play().map_err(|e| e.to_string())?;
        self.reported_ended = false;
        if resume {
            self.resume_soundtrack(audio);
        }
        Ok(())
    }

    /// A finished WAV is no longer a seekable backend handle. Recreate it from the shared
    /// clip only when needed; pausing and seeking a live sound do not decode it again.
    fn resume_soundtrack(&mut self, audio: &mut Audio) {
        if !audio.has_backend() {
            return;
        }
        let sound = match self.sound {
            Some(id) if audio.is_playing(id) => id,
            _ => {
                let Some(wav) = self.player.audio_wav() else { return };
                let id = audio.play_bytes(wav.to_vec(), PlayParams { volume: self.volume, ..Default::default() });
                self.sound = Some(id);
                id
            }
        };
        audio.seek(sound, self.player.time());
        audio.pause(sound, false, 0.0);
    }

    fn stop_soundtrack(&mut self, audio: &mut Audio) {
        if let Some(sound) = self.sound.take() {
            audio.stop(sound, 0.0);
        }
    }

    /// Freezes the clock and the soundtrack where they are.
    pub fn pause(&mut self, audio: &mut Audio) {
        self.player.pause();
        if let Some(sound) = self.sound {
            audio.pause(sound, true, 0.0);
        }
    }

    /// Jumps to `seconds` and waits for that exact frame. The soundtrack follows.
    pub fn seek(&mut self, audio: &mut Audio, seconds: f32) -> Result<(), String> {
        if let Err(error) = self.player.seek(seconds) {
            self.stop_soundtrack(audio);
            return Err(error.to_string());
        }
        if self.player.ended() {
            self.stop_soundtrack(audio);
            return Ok(());
        }
        self.reported_ended = false;
        if self.player.playing() {
            self.resume_soundtrack(audio);
        } else if let Some(sound) = self.sound {
            audio.seek(sound, self.player.time());
        }
        Ok(())
    }

    /// Stops, rewinds to the first frame and pauses.
    pub fn stop(&mut self, audio: &mut Audio) {
        self.player.stop();
        self.reported_ended = false;
        if let Some(sound) = self.sound {
            audio.seek(sound, 0.0);
            audio.pause(sound, true, 0.0);
        }
    }

    /// Sets the soundtrack volume. Negative or non-finite values are ignored.
    pub fn set_volume(&mut self, audio: &mut Audio, volume: f32) {
        if !volume.is_finite() || volume < 0.0 {
            return;
        }
        self.volume = volume.min(MAX_VOLUME);
        if let Some(sound) = self.sound {
            audio.set_volume(sound, self.volume, 0.0);
        }
    }

    /// Advances the clock, uploads a decoded frame and notes the soundtrack looping.
    fn update(&mut self, assets: &mut Assets, audio: &mut Audio, dt: f32) {
        // A long step can wrap more than once and even end later than where it started.
        let wrapped = self.player.playing()
            && self.player.looping()
            && dt.is_finite()
            && dt > 0.0
            && self.player.time() + dt >= self.player.info().duration;
        self.player.update(dt);
        if self.player.ended() || self.player.error().is_some() {
            self.stop_soundtrack(audio);
        } else if wrapped {
            self.resume_soundtrack(audio);
        }
        if let Some(frame) = self.player.take_frame() {
            assets.update_texture(self.texture, ImageData { width: frame.width, height: frame.height, pixels: frame.rgba });
        }
    }

    /// Stops the soundtrack and drops the texture. The id is not reused while another clip lives.
    fn destroy(mut self, assets: &mut Assets, audio: &mut Audio) {
        self.stop_soundtrack(audio);
        assets.free_texture(self.texture);
        assets.unpin_texture(self.texture);
    }
}

/// The clips of a world, in load order.
#[derive(Debug, Default)]
pub struct Videos {
    list: Vec<(VideoId, Video)>,
    next: u64,
    /// Clips that reached their end since the last [`Videos::take_ended`], for the script host's event.
    ended: Vec<VideoId>,
}

impl Videos {
    /// Adds a prepared clip. The caller checks [`MAX_VIDEOS`] first; this is the only way a clip enters the list.
    fn add(&mut self, video: Video) -> VideoId {
        self.next += 1;
        let id = VideoId(self.next);
        self.list.push((id, video));
        id
    }

    pub fn get(&self, id: VideoId) -> Option<&Video> {
        self.list.iter().find(|(i, _)| *i == id).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, id: VideoId) -> Option<&mut Video> {
        self.list.iter_mut().find(|(i, _)| *i == id).map(|(_, v)| v)
    }

    /// Removes a clip; `false` when it is already gone. The caller has to destroy the pixels and the sound.
    pub fn remove(&mut self, id: VideoId) -> Option<Video> {
        let at = self.list.iter().position(|(i, _)| *i == id)?;
        self.ended.retain(|&ended| ended != id);
        Some(self.list.remove(at).1)
    }

    /// Clips that reached their end since the last call (what `on("video_ended", ...)` reports).
    pub fn take_ended(&mut self) -> Vec<VideoId> {
        std::mem::take(&mut self.ended)
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Load order.
    pub fn iter(&self) -> impl Iterator<Item = (VideoId, &Video)> {
        self.list.iter().map(|(id, video)| (*id, video))
    }

    fn take_all(&mut self) -> Vec<(VideoId, Video)> {
        self.ended.clear();
        std::mem::take(&mut self.list)
    }
}

/// Loads a `.spv` clip from the game folder. The first frame is decoded and made into a texture before the call
/// returns; `autoplay` starts the clock, otherwise the clip waits paused on frame 0.
///
/// ```no_run
/// # use spark_core::{VideoOptions, World, video};
/// # fn example(world: &mut World) -> Result<(), String> {
/// let intro = video::load(world, "assets/intro.spv", VideoOptions { autoplay: true, ..Default::default() })?;
/// assert!(world.video.get(intro).is_some());
/// # Ok(())
/// # }
/// ```
pub fn load(world: &mut World, path: &str, options: VideoOptions) -> Result<VideoId, String> {
    if world.video.len() >= MAX_VIDEOS {
        return Err(format!("this world already shows {MAX_VIDEOS} videos; destroy one before loading '{path}'"));
    }
    let resolved = world.assets.resolve(path)?;
    let bytes = crate::vfs::read(&resolved)?;
    let decoder = Decoder::from_bytes(bytes).map_err(|e| format!("'{path}': {e}"))?;
    let first = decoder.frame(0).map_err(|e| format!("'{path}': {e}"))?;
    let mut player = Player::new(decoder).map_err(|e| format!("'{path}': {e}"))?;
    player.set_looping(options.looping);

    let texture = world.assets.add_texture(ImageData { width: first.width, height: first.height, pixels: first.rgba });
    world.assets.pin_texture(texture);

    let volume = if options.volume.is_finite() { options.volume.clamp(0.0, MAX_VOLUME) } else { 1.0 };
    let sound = player.audio_wav().filter(|_| world.audio.has_backend()).map(|wav| {
        let sound = world.audio.play_bytes(wav.to_vec(), PlayParams { volume, ..Default::default() });
        // The handle exists now so that seek/pause work before the first play, but the soundtrack waits.
        world.audio.pause(sound, true, 0.0);
        sound
    });

    let mut video = Video { player, texture, sound, volume, reported_ended: false };
    if options.autoplay
        && let Err(e) = video.play(&mut world.audio)
    {
        video.destroy(&mut world.assets, &mut world.audio);
        return Err(e);
    }
    Ok(world.video.add(video))
}

/// Advances every clip by `dt` and uploads the frames that the decoder finished. Called in the animation phase,
/// before `late_update`, so a script sees the new frame in the same frame and draws it.
pub fn update(world: &mut World, dt: f32) {
    let Videos { list, ended, .. } = &mut world.video;
    for (id, video) in list.iter_mut() {
        video.update(&mut world.assets, &mut world.audio, dt);
        if video.player.ended() && !video.reported_ended {
            video.reported_ended = true;
            ended.push(*id);
        }
    }
}

/// Stops and drops every clip: soundtracks stop and their textures are freed. Used by [`World::reset`].
pub fn clear(world: &mut World) {
    for (_, video) in world.video.take_all() {
        video.destroy(&mut world.assets, &mut world.audio);
    }
}

/// Stops and drops one clip. The texture of a destroyed clip must not be used any more.
pub fn destroy(world: &mut World, id: VideoId) -> bool {
    let Some(video) = world.video.remove(id) else { return false };
    video.destroy(&mut world.assets, &mut world.audio);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioBackend, AudioCommand, Color};
    use spark_video::Encoder;

    fn clip_bytes(width: u32, height: u32, frames: usize) -> Vec<u8> {
        let mut encoder = Encoder::new(width, height, 10, 1).expect("a clip");
        for i in 0..frames {
            encoder.add_frame(&[(i * 20) as u8, 30, 60, 255].repeat((width * height) as usize)).expect("a frame");
        }
        encoder.finish().expect("a clip")
    }

    fn world_with_clip(frames: usize) -> (World, VideoId) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let mut world = World::new();
        let dir = std::env::temp_dir().join(format!("spark-video-core-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("clip-{frames}-{}.spv", NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&path, clip_bytes(8, 8, frames)).expect("write the clip");
        let id = load(&mut world, path.to_str().expect("utf-8 path"), VideoOptions::default()).expect("load");
        let _ = std::fs::remove_file(path);
        (world, id)
    }

    #[test]
    fn a_loaded_clip_shows_its_first_frame_without_playing() {
        let (world, id) = world_with_clip(5);
        let video = world.video.get(id).expect("the clip");
        assert_eq!((video.frame(), video.time()), (0, 0.0));
        assert!(!video.playing() && !video.ended());
        let texture = world.assets.texture(video.texture()).expect("the first frame is uploaded");
        assert_eq!((texture.width, texture.height), (8, 8));
        assert_eq!(texture.pixels[..4], [0, 30, 60, 255]);
        assert!(world.assets.texture_is_pinned(video.texture()));
    }

    #[test]
    fn autoplay_advances_and_ends_once() {
        let mut world = World::new();
        let dir = std::env::temp_dir().join(format!("spark-video-autoplay-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("clip.spv");
        std::fs::write(&path, clip_bytes(8, 8, 5)).expect("write the clip");
        let id = load(&mut world, path.to_str().unwrap(), VideoOptions { autoplay: true, ..Default::default() }).expect("load");
        for _ in 0..4 {
            update(&mut world, 0.1);
        }
        assert!(world.video.take_ended().is_empty());
        update(&mut world, 0.1);
        assert_eq!(world.video.take_ended(), [id], "the end is reported once");
        update(&mut world, 0.1);
        assert!(world.video.take_ended().is_empty());
        let video = world.video.get(id).expect("still loaded");
        assert!(video.ended() && !video.playing());
        // The worker may still be decoding the last frame; an exact seek waits for it and the next update uploads it.
        world.video.get_mut(id).expect("the clip").seek(&mut world.audio, 0.5).expect("the last frame");
        update(&mut world, 0.0);
        assert_eq!(world.video.get(id).expect("the clip").frame(), 4, "the last frame was uploaded");
    }

    #[test]
    fn seek_is_exact_and_draws_the_same_frame() {
        let (mut world, id) = world_with_clip(10);
        world.video.get_mut(id).expect("the clip").seek(&mut world.audio, 0.55).expect("seek");
        update(&mut world, 0.0);
        let video = world.video.get(id).expect("the clip");
        assert_eq!(video.frame(), 5);
        let texture = world.assets.texture(video.texture()).expect("pixels");
        assert_eq!(texture.pixels[0], 100, "frame 5 has red 5*20");
    }

    #[test]
    fn looping_passes_the_end_and_keeps_playing() {
        let (mut world, id) = world_with_clip(5);
        {
            let video = world.video.get_mut(id).expect("the clip");
            video.set_looping(true);
            video.play(&mut world.audio).expect("play");
        }
        for _ in 0..7 {
            update(&mut world, 0.1);
        }
        let video = world.video.get(id).expect("the clip");
        assert!(video.playing() && !video.ended());
        assert!(video.time() < 0.5);
        assert!(world.video.take_ended().is_empty());
    }

    #[test]
    fn replay_and_loop_replace_expired_sound_handles_and_follow_the_clip_clock() {
        // A short soundtrack has finished by the next frame, as on a backend which
        // prunes stopped sounds before it applies seek and resume commands.
        struct ExpiringAudio;
        impl AudioBackend for ExpiringAudio {
            fn apply(&mut self, _: Vec<AudioCommand>) {}
            fn is_playing(&self, _: SoundId) -> bool {
                false
            }
        }

        let mut world = World::new();
        world.audio.set_backend(Box::new(ExpiringAudio));
        let wav = b"RIFF\x04\x00\x00\x00WAVE";
        let mut encoder = Encoder::new(1, 1, 10, 1).unwrap();
        for _ in 0..5 {
            encoder.add_frame(&[10, 20, 30, 255]).unwrap();
        }
        encoder.set_audio_wav(wav.to_vec());
        let player = Player::new(Decoder::from_bytes(encoder.finish().unwrap()).unwrap()).unwrap();
        let texture = world.assets.add_texture(ImageData::solid(Color::WHITE));
        let mut video = Video { player, texture, volume: 0.25, sound: None, reported_ended: false };
        video.set_looping(true);
        video.play(&mut world.audio).unwrap();
        let first = video.sound.unwrap();
        world.audio.flush();

        video.update(&mut world.assets, &mut world.audio, 1.2);
        let looped = video.sound.unwrap();
        assert_ne!(first, looped);
        assert!(world.audio.pending().iter().any(|cmd| matches!(cmd,
            AudioCommand::PlayBytes { id, bytes, params } if *id == looped && bytes.as_slice() == wav && params.volume == 0.25
        )));
        assert!(world.audio.pending().iter().any(|cmd| matches!(cmd,
            AudioCommand::Seek { id, position } if *id == looped && (*position - 0.2).abs() < 1e-5
        )));
        world.audio.flush();

        video.set_looping(false);
        video.update(&mut world.assets, &mut world.audio, 0.5);
        assert!(video.ended() && video.sound.is_none());
        assert!(world.audio.pending().iter().any(|cmd| matches!(cmd, AudioCommand::Stop { id, .. } if *id == looped)));
        video.play(&mut world.audio).unwrap();
        let replayed = video.sound.unwrap();
        assert_ne!(replayed, looped);
        assert!(world.audio.pending().iter().any(|cmd| matches!(cmd, AudioCommand::PlayBytes { id, .. } if *id == replayed)));
    }

    #[test]
    fn a_destroyed_clip_does_not_deliver_a_queued_end_event() {
        let (mut world, id) = world_with_clip(3);
        world.video.get_mut(id).unwrap().play(&mut world.audio).unwrap();
        update(&mut world, 0.5);
        assert!(world.video.get(id).unwrap().ended());
        assert!(destroy(&mut world, id));
        assert!(world.video.take_ended().is_empty());
    }

    #[test]
    fn destroying_a_clip_frees_its_texture() {
        let (mut world, id) = world_with_clip(2);
        let texture = world.video.get(id).expect("the clip").texture();
        assert!(destroy(&mut world, id));
        assert!(world.video.get(id).is_none());
        assert!(!world.assets.texture_is_pinned(texture));
        let image = world.assets.texture(texture).expect("the id stays valid");
        assert_eq!((image.width, image.height), (1, 1), "freed to white");
        assert_eq!(image.pixels, Color::WHITE.to_rgba8().to_vec());
        assert!(!destroy(&mut world, id), "destroying twice is not an error");
    }
}
