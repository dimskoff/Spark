//! Playback state and the background frame decoder.
//!
//! The frame thread owns the playback clock: `time` advances by the simulation delta, so a replay is reproducible.
//! A worker thread decodes the target frame ahead of the draw; `seek` waits for its exact frame, which is what a
//! deterministic test needs. A clip that runs slower than its decoder keeps the last ready frame instead of
//! blocking the frame.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::{Decoder, Frame, Info, VideoError};

/// How long `seek` may wait for the exact frame before it gives up. A 4K frame of this format decodes in a few
/// milliseconds; five seconds means something is wrong (a dead worker), not a slow disk.
const SEEK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
enum Request {
    Frame { index: u32, generation: u64 },
    Stop,
}

enum Reply {
    Frame { generation: u64, index: u32, frame: Frame },
    Error { generation: u64, message: String },
}

struct Worker {
    requests: Option<Sender<Request>>,
    replies: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker").field("alive", &self.thread.is_some()).finish()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(tx) = self.requests.take() {
            let _ = tx.send(Request::Stop);
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker_loop(decoder: Decoder, requests: Receiver<Request>, replies: Sender<Reply>) {
    'worker: while let Ok(r @ Request::Frame { .. }) = requests.recv() {
        let mut request = r;
        // The frame thread may have queued several targets while the worker was idle. Only the newest matters:
        // video skips frames rather than playing them late.
        loop {
            match requests.try_recv() {
                Ok(r @ Request::Frame { .. }) => request = r,
                Ok(Request::Stop) => break 'worker,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'worker,
            }
        }
        let Request::Frame { index, generation } = request else { break };
        let reply = match decoder.frame(index) {
            Ok(frame) => Reply::Frame { generation, index, frame },
            Err(e) => Reply::Error { generation, message: e.to_string() },
        };
        if replies.send(reply).is_err() {
            break;
        }
    }
}

/// Playback of one clip: clock, state and the decoder worker.
#[derive(Debug)]
pub struct Player {
    info: Info,
    worker: Option<Worker>,
    time: f32,
    playing: bool,
    looping: bool,
    ended: bool,
    /// The frame the texture currently shows.
    frame: u32,
    /// The last frame the worker produced and that the texture does not show yet.
    pending: Option<Frame>,
    /// The generation of the latest request, and of the latest reply applied.
    generation: u64,
    accepted: u64,
    /// The index of the frame the latest request asked for.
    requested: Option<u32>,
    error: Option<String>,
}

impl Player {
    /// Starts the decoder worker for `decoder`. The worker decodes frames on demand.
    pub fn new(decoder: Decoder) -> Result<Self, VideoError> {
        let info = decoder.info();
        let (request_tx, request_rx) = mpsc::channel();
        let (reply_tx, reply_rx) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("spark-video".into())
            .spawn(move || worker_loop(decoder, request_rx, reply_tx))
            .map_err(|e| VideoError::new(format!("cannot start the video decoder: {e}")))?;
        Ok(Self {
            info,
            worker: Some(Worker { requests: Some(request_tx), replies: reply_rx, thread: Some(thread) }),
            time: 0.0,
            playing: false,
            looping: false,
            ended: false,
            frame: 0,
            pending: None,
            generation: 0,
            accepted: 0,
            requested: None,
            error: None,
        })
    }

    pub fn info(&self) -> Info {
        self.info
    }

    /// Playback position in seconds. It is simulation time, not wall-clock time.
    pub fn time(&self) -> f32 {
        self.time
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    /// True once a non-looping clip reached its last frame.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// The frame whose pixels were last handed to the texture.
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// A decode failure, if the worker could not read a frame.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn set_looping(&mut self, on: bool) {
        self.looping = on;
    }

    /// Starts (or resumes) playback. A clip that reached its end starts from the first frame.
    pub fn play(&mut self) -> Result<(), VideoError> {
        if self.ended || self.time >= self.info.duration {
            self.seek(0.0)?;
        }
        self.ended = false;
        self.playing = true;
        Ok(())
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Stops and rewinds to the first frame.
    pub fn stop(&mut self) {
        self.playing = false;
        self.ended = false;
        if let Err(e) = self.seek(0.0) {
            self.error = Some(e.to_string());
        }
    }

    /// Jumps to `seconds` and waits until that exact frame is ready. Safe to call every frame; it blocks only when
    /// the target frame is not decoded yet.
    pub fn seek(&mut self, seconds: f32) -> Result<(), VideoError> {
        let seconds = clamp_time(seconds, self.info.duration);
        self.time = seconds;
        self.ended = !self.looping && seconds >= self.info.duration && self.info.duration > 0.0;
        let index = self.frame_at(seconds);
        if self.frame == index {
            self.requested = None;
            self.drain();
            if let Some(error) = &self.error {
                return Err(VideoError::new(error.clone()));
            }
            return Ok(());
        }
        let generation = self.request(index)?;
        let deadline = Instant::now() + SEEK_TIMEOUT;
        loop {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return Err(VideoError::new(format!("timed out waiting for video frame {index}")));
            };
            let Some(worker) = &self.worker else {
                return Err(VideoError::new("the video decoder is not running"));
            };
            let reply = match worker.replies.recv_timeout(left) {
                Ok(reply) => reply,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(VideoError::new(format!("timed out waiting for video frame {index}")));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(VideoError::new("the video decoder stopped"));
                }
            };
            match reply {
                Reply::Frame { generation: g, index: i, frame } if g == generation && i == index => {
                    self.accepted = g;
                    self.frame = i;
                    self.pending = Some(frame);
                    self.requested = None;
                    return Ok(());
                }
                Reply::Error { generation: g, message } if g == generation => {
                    self.accepted = g;
                    self.error = Some(message.clone());
                    self.playing = false;
                    return Err(VideoError::new(message));
                }
                // A reply for an older request (or a frame the worker coalesced away): keep waiting for the
                // one this seek asked for.
                _ => continue,
            }
        }
    }

    /// Advances the clock by `dt` seconds and asks the worker for the frame to show next.
    pub fn update(&mut self, dt: f32) {
        self.drain();
        if !self.playing || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.time += dt;
        let duration = self.info.duration;
        if duration > 0.0 && self.time >= duration {
            if self.looping {
                self.time = self.time.rem_euclid(duration);
            } else {
                self.time = duration;
                self.playing = false;
                self.ended = true;
            }
        }
        let index = self.frame_at(self.time);
        if let Err(e) = self.request(index) {
            self.error = Some(e.to_string());
            self.playing = false;
        }
        self.drain();
    }

    /// The frame the texture should show now, once.
    pub fn take_frame(&mut self) -> Option<Frame> {
        self.pending.take()
    }

    fn frame_at(&self, seconds: f32) -> u32 {
        crate::frame_index(self.info.fps, self.info.frame_count, seconds)
    }

    /// Asks the worker for `index`; returns the generation of the request.
    fn request(&mut self, index: u32) -> Result<u64, VideoError> {
        if self.requested == Some(index) {
            return Ok(self.generation);
        }
        self.generation += 1;
        let generation = self.generation;
        let Some(worker) = &self.worker else {
            return Err(VideoError::new("the video decoder is not running"));
        };
        let Some(tx) = &worker.requests else {
            return Err(VideoError::new("the video decoder is not running"));
        };
        tx.send(Request::Frame { index, generation }).map_err(|_| VideoError::new("the video decoder stopped"))?;
        self.requested = Some(index);
        Ok(generation)
    }

    fn drain(&mut self) {
        let Some(worker) = &self.worker else { return };
        loop {
            match worker.replies.try_recv() {
                Ok(Reply::Frame { generation, index, frame }) => {
                    if generation < self.accepted {
                        continue;
                    }
                    self.accepted = generation;
                    if generation == self.generation {
                        self.requested = None;
                    }
                    if index != self.frame {
                        self.frame = index;
                        self.pending = Some(frame);
                    }
                }
                Ok(Reply::Error { generation, message }) => {
                    if generation < self.accepted {
                        continue;
                    }
                    self.accepted = generation;
                    self.error = Some(message);
                    self.playing = false;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.error.get_or_insert_with(|| "the video decoder stopped".into());
                    self.playing = false;
                    return;
                }
            }
        }
    }
}

fn clamp_time(seconds: f32, duration: f32) -> f32 {
    if seconds.is_nan() || seconds.is_sign_negative() {
        0.0
    } else if seconds > duration || seconds.is_infinite() {
        duration
    } else {
        seconds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Encoder;

    fn decoder(width: u32, height: u32, frames: usize) -> Decoder {
        let mut encoder = Encoder::new(width, height, 10, 1).expect("a clip");
        for f in 0..frames {
            let value = (f * 13) as u8;
            encoder.add_frame(&[value, 40, 90, 255].repeat((width * height) as usize)).expect("frame");
        }
        Decoder::from_bytes(encoder.finish().expect("encoded")).expect("valid")
    }

    #[test]
    fn seek_returns_the_exact_frame() {
        let mut player = Player::new(decoder(16, 9, 10)).expect("worker");
        for (seconds, index) in [(0.1, 1), (0.55, 5), (0.9, 9), (0.0, 0)] {
            player.seek(seconds).expect("a frame");
            assert_eq!(player.frame(), index, "{seconds}s");
            let frame = player.take_frame().expect("the seek handed over the frame");
            assert_eq!(frame.rgba[0], (index * 13) as u8);
            assert_eq!(player.time(), seconds);
        }
    }

    #[test]
    fn playback_advances_by_the_simulation_delta_and_ends() {
        let mut player = Player::new(decoder(8, 8, 5)).expect("worker");
        player.play().expect("play");
        for _ in 0..4 {
            player.update(0.1);
        }
        assert!((player.time() - 0.4).abs() < 1e-6);
        assert!(player.playing() && !player.ended());
        player.update(0.1);
        assert!(!player.playing());
        assert!(player.ended());
        assert!((player.time() - 0.5).abs() < 1e-6);
        // The display frame is decoded ahead of the draw, so it may lag the clock by a frame; seek waits for it.
        player.seek(player.time()).expect("the last frame");
        assert_eq!(player.frame(), 4);
    }

    #[test]
    fn looping_wraps_without_ending() {
        let mut player = Player::new(decoder(8, 8, 5)).expect("worker");
        player.set_looping(true);
        player.play().expect("play");
        player.update(0.7);
        assert!(player.playing() && !player.ended());
        assert!((player.time() - 0.2).abs() < 1e-5, "{}", player.time());
    }

    #[test]
    fn stop_rewinds_and_a_second_play_starts_again() {
        let mut player = Player::new(decoder(8, 8, 5)).expect("worker");
        player.play().expect("play");
        player.update(0.3);
        player.pause();
        assert!(!player.playing());
        player.stop();
        assert_eq!(player.time(), 0.0);
        assert_eq!(player.frame(), 0);
        player.play().expect("play again");
        player.update(0.1);
        assert!(player.playing());
    }
}
