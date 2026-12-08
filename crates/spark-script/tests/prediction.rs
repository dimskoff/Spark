//! Client prediction and host reconciliation of the player's own body (W5-NET).
//!
//! One host and one client on a single in-process NetLab whose clock is paused: virtual time moves only when the
//! test advances it, exactly one frame per stepped frame. Every wait is a frame budget, never wall-clock time, so
//! these tests are deterministic and fast, and a 100 ms one-way link is exactly six frames at 60 Hz.
//!
//! The host sends an ack ('A') every send tick for each owned object, carrying the host's pose and the newest move
//! sequence it applied. The client keeps a prediction window, drops what the host confirmed, and removes a small
//! disagreement at net.correction_speed; a disagreement bigger than net.snap_distance (or a refused move) snaps to
//! the host pose at once.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use spark_core::{Game, World, run_frame};
use spark_script::{LinkConditioner, NetLab, ScriptGame};

/// One frame; the virtual link moves by exactly this much per stepped frame.
const DT: f32 = 1.0 / 60.0;
/// 100 ms one-way at 60 Hz.
const LINK_FRAMES: u32 = 6;
const TITLE: &str = "Prediction";

static N: AtomicUsize = AtomicUsize::new(0);

fn frame_time() -> Duration {
    Duration::from_secs_f64(f64::from(DT))
}

/// A game on the shared lab.
struct Run {
    game: ScriptGame,
    world: World,
    dir: PathBuf,
}

impl Run {
    fn new(main: &str, lab: &NetLab) -> Self {
        let dir = std::env::temp_dir().join(format!("spark-prediction-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.luau"), main).unwrap();
        std::fs::write(dir.join("game.toml"), format!("title = \"{TITLE}\"\n")).unwrap();
        let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false).timeout(Some(Duration::from_secs(10))).net_lab(lab.clone());
        let mut world = World::new();
        game.start(&mut world);
        assert!(game.error().is_none(), "{:?}", game.error());
        Self { game, world, dir }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, DT);
        assert!(self.game.error().is_none(), "{:?}", self.game.error());
    }

    fn has(&self, name: &str) -> bool {
        self.world.scene.find(name).is_some()
    }

    /// "x" of the object named "name" (NAN: no such object, so a missing probe never looks like success).
    fn x(&self, name: &str) -> f32 {
        match self.world.scene.find(name) {
            Some(id) => self.world.scene[id].transform.position.x,
            None => f32::NAN,
        }
    }

    /// "y" of the object named "name", for a number stored next to "x" in a probe object's position.
    fn y(&self, name: &str) -> f32 {
        match self.world.scene.find(name) {
            Some(id) => self.world.scene[id].transform.position.y,
            None => f32::NAN,
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A host and a client on one paused lab. One "step" = one frame of virtual time, then one frame of each game.
struct Two {
    host: Run,
    client: Run,
    lab: NetLab,
    frames: u32,
    /// The lab's clock is paused and stepped by hand, one frame at a time (every wait is a frame budget).
    virtual_clock: bool,
}

impl Two {
    fn new(host_src: &str, client_src: &str) -> Self {
        Self::start(host_src, client_src, true)
    }

    /// A real-time link: what an interpolation test needs, because a client's host-tick estimate is refreshed from the
    /// host's clock message with wall-clock time, not with the paused clock (a paused one would freeze it).
    fn real(host_src: &str, client_src: &str) -> Self {
        Self::start(host_src, client_src, false)
    }

    fn start(host_src: &str, client_src: &str, virtual_clock: bool) -> Self {
        let lab = NetLab::new(LinkConditioner {
            latency: Duration::from_millis(100),
            jitter: Duration::ZERO,
            loss: 0.05,
            duplicate: 0.0,
            seed: 1,
        });
        if virtual_clock {
            lab.pause_clock();
        }
        let host = Run::new(host_src, &lab);
        let client = Run::new(client_src, &lab);
        Self { host, client, lab, frames: 0, virtual_clock }
    }

    fn step(&mut self) {
        if self.virtual_clock {
            self.lab.advance(frame_time());
        }
        self.host.frame();
        self.client.frame();
        self.frames += 1;
        if !self.virtual_clock {
            // A frame of game time is a frame of wall time too (16 ms at 60 Hz), so the client's tick estimate follows.
            std::thread::sleep(Duration::from_millis(14));
        }
    }

    /// Steps until both games agree "done" holds, failing after "max" frames.
    fn until(&mut self, max: u32, what: &str, mut done: impl FnMut(&Run, &Run) -> bool) {
        let start = self.frames;
        while !done(&self.host, &self.client) {
            assert!(self.frames - start < max, "{what}: still not true after {max} frames");
            self.step();
        }
    }
}

fn close(a: f32, b: f32, mm: i32) -> bool {
    (a - b).abs() <= mm as f32 / 1000.0
}

/// (a) The body the client owns moves with its input at once, while the host copy and the ack the host sends lag by the
/// link; the client never waits for the host to move, and the host catches up.
#[test]
fn the_own_body_moves_with_the_input_while_the_host_lags() {
    let mut two = Two::new(
        // The host replicates the client's body (and one host-owned object to check what net.prediction refuses).
        r#"
net.host({ port = 7777 })
net.replicate(spawn(Mesh.cube(), "blue", { name = "bot" }))
net.on("join", function(peer)
    local me = spawn(Mesh.cube(), "red", { name = "me" })
    net.replicate(me, { owner = peer, validate = function(who, pos, rot) return math.abs(pos.x) <= 5 end })
end)
"#,
        // The client moves its own body from input and writes the ack into a probe object: "x" is the host's confirmed
        // pose, "y" the sequence it confirmed. The marker objects name whichever check failed.
        r#"
net.join("127.0.0.1:7777")
local ack = spawn(Mesh.cube(), "gray", { name = "ack" })
local local_obj = spawn(Mesh.cube(), "gray", { name = "local_obj" })
local checked = false
function fixed_update(dt)
    local me = find("me")
    if me and input.down("d") then me.position = me.position + vec3(0.2, 0, 0) end
end
function update(dt)
    local me = find("me")
    if not me then return end
    local p = net.prediction(me)
    if not p then return end
    ack.position = vec3(p.position.x, p.sequence, 0)
    if not checked then
        checked = true
        spawn(Mesh.cube(), "gray", { name = "prediction_ready" })
        local bot = find("bot")
        if bot == nil then
            spawn(Mesh.cube(), "gray", { name = "no_bot" })
        elseif net.prediction(bot) ~= nil then
            spawn(Mesh.cube(), "gray", { name = "bot_not_nil" })
        end
        if net.prediction(local_obj) ~= nil then
            spawn(Mesh.cube(), "gray", { name = "local_not_nil" })
        end
    end
end
"#,
    );
    two.until(400, "the client got its own body and an ack", |h, c| h.has("me") && c.has("me") && c.has("prediction_ready"));
    for broken in ["no_bot", "bot_not_nil", "local_not_nil"] {
        assert!(!two.client.has(broken), "net.prediction is not what it must be for an object the client does not own: {broken}");
    }

    let (before_client, before_host) = (two.client.x("me"), two.host.x("me"));
    assert!(close(before_client, 0.0, 1), "the body starts at x = 0, got {before_client}");

    // Press "d" for one frame: the body moves at once, in that one frame.
    two.client.world.input.key_event(spark_core::Key::D, true);
    two.step();
    let own = two.client.x("me");
    assert!(close(own - before_client, 0.2, 1), "one frame of \"d\" moves the body 0.2 m, got {own}");
    // The host has not received that move yet: neither its copy nor the pose it confirmed in an ack has it.
    let acked = two.client.x("ack");
    let host_now = two.host.x("me");
    assert!(close(acked, before_host, 10), "net.prediction(me).position is still the old pose {before_host}, got {acked}");
    assert!(close(host_now, before_host, 10), "the host copy still lags, got {host_now}");
    assert!(close(acked, host_now, 10), "the ack carries the host's pose: ack {acked}, host {host_now}");
    assert!((own - acked).abs() > 0.1, "the own body leads the confirmed pose by now: own {own}, ack {acked}");
    two.client.world.input.key_event(spark_core::Key::D, false);

    // The host catches up to where the client is: at least the link's worth of frames later.
    let press = two.frames;
    two.until(40, "the host has the body at the client's position", |h, c| close(h.x("me"), c.x("me"), 1));
    let lagged = two.frames - press;
    assert!(lagged >= 5, "the host lagged only {lagged} frames (100 ms one-way is {LINK_FRAMES} frames)");
    eprintln!("(a) the host lagged {lagged} frames (100 ms one-way = {LINK_FRAMES})");
}

/// (b) A move the host refuses never moves the host's copy; the client is put back to the host's pose at once, and its
/// next moves work normally (the refused prediction is not replayed).
#[test]
fn a_refused_move_is_corrected_and_the_client_converges() {
    let mut two = Two::new(
        r#"
net.host({ port = 7777 })
net.on("join", function(peer)
    local me = spawn(Mesh.cube(), "red", { name = "me" })
    net.replicate(me, { owner = peer, validate = function(who, pos) return math.abs(pos.x) <= 5 end })
end)
"#,
        r#"
net.join("127.0.0.1:7777")
function fixed_update(dt)
    local me = find("me")
    if me and input.down("f") then me.position = me.position + vec3(17, 0, 0) end
    if me and input.down("d") then me.position = me.position + vec3(0.2, 0, 0) end
end
"#,
    );
    two.until(400, "the client got its own body", |_, c| c.has("me"));

    // One frame of "f": 17 m, far past the 5 m the host allows.
    two.client.world.input.key_event(spark_core::Key::F, true);
    two.step();
    two.client.world.input.key_event(spark_core::Key::F, false);
    assert!(two.client.x("me") >= 16.0, "the client moved its own body at once, got {}", two.client.x("me"));

    // Follow the wrong window and the snap, frame by frame, from both worlds.
    let mut previous = two.client.x("me");
    let mut wrong = 0u32;
    let mut snap_from = 0.0;
    let mut snap_magnitude = 0.0;
    let mut snapped_at = 0u32;
    for _ in 0..120 {
        two.step();
        let now = two.client.x("me");
        assert!(two.host.x("me").abs() <= 5.0, "the host copy left the allowed range: {}", two.host.x("me"));
        if now.abs() > 5.0 {
            wrong += 1;
        }
        if snapped_at == 0 && previous.abs() > 5.0 && (now - previous).abs() > 5.0 {
            snap_from = previous;
            snap_magnitude = previous - now;
            snapped_at = two.frames;
        }
        if snapped_at != 0 && two.frames - snapped_at <= 2 && close(now, two.host.x("me"), 1) {
            break;
        }
        previous = now;
    }
    assert!(snapped_at != 0, "the client was never put back to the host's pose");
    assert!(snap_magnitude > 5.0, "the correction was only {snap_magnitude} m, from {snap_from}");
    assert!(close(two.client.x("me"), two.host.x("me"), 1), "put back: client {}, host {}", two.client.x("me"), two.host.x("me"));
    assert!(wrong >= 6, "the client was wrong for {wrong} frames, less than the 100 ms link");
    assert!(wrong <= 20, "the client was wrong for {wrong} frames, more than 20");
    assert!(close(two.host.x("me"), 0.0, 1), "the refused move never reached the host: {}", two.host.x("me"));
    eprintln!("(b) wrong for {wrong} frames, put back {snap_magnitude} m at frame {snapped_at}");

    // The moves still in flight from before the correction arrive after it and put the body back once more (each one
    // was refused): let that settle, then the body must move normally, without the refused 17 m ever coming back.
    for _ in 0..20 {
        two.step();
    }
    let settled = two.client.x("me");
    assert!(close(settled, 0.0, 1), "the refused move is still on the client after the corrections settled: {settled}");
    two.client.world.input.key_event(spark_core::Key::D, true);
    for _ in 0..12 {
        two.step();
    }
    two.client.world.input.key_event(spark_core::Key::D, false);
    let moved = two.client.x("me");
    assert!(moved > 1.0, "the client keeps moving normally after a correction, got {moved}");
    assert!(moved < 5.0, "the refused prediction was replayed: {moved}");
    two.until(40, "the host follows the client's moves again", |h, c| close(h.x("me"), c.x("me"), 1));
}

/// (c) A small disagreement goes away smoothly: no snap, several small steps, and net.prediction(me).error says how
/// (c) The owner's body is never yanked: while the host applies what the client predicts, every frame moves the body
/// by exactly that frame's input and no correction, and the disagreement the host reports stays far under
/// `net.snap_distance` (so nothing is snapped). A disagreement the host does report in an acknowledgement is removed
/// at `net.correction_speed` instead of a jump; that arithmetic is asserted exactly in `replicate.rs`
/// (`a_small_disagreement_is_removed_at_the_correction_speed`, `an_acknowledgement_measures_against_the_confirmed_move_or_the_own_pose`),
/// because owner authority means the host's pose *is* the owner's last move: a host-written pose of an owned body
/// cannot persist (the owner's next move replaces it; `net.correct` is the reset for that).
#[test]
fn the_owner_body_is_never_yanked_and_stays_under_the_snap_distance() {
    let mut two = Two::new(
        // The host grants the body to the client and allows every step the client takes (0.2 m x 40 = 8 m).
        r#"
net.host({ port = 7777 })
local me = nil
net.on("join", function(peer)
    me = spawn(Mesh.cube(), "red", { name = "me" })
    net.replicate(me, { owner = peer, validate = function(who, pos) return math.abs(pos.x) <= 20 end })
end)
"#,
        r#"
net.join("127.0.0.1:7777")
net.correction_speed = 4
local ready = false
local settings = spawn(Mesh.cube(), "gray", { name = "settings" })
settings.position = vec3(net.correction_speed, net.snap_distance, 0)
function fixed_update(dt)
    local me = find("me")
    if me and input.down("d") then me.position = me.position + vec3(0.2, 0, 0) end
end
local err = spawn(Mesh.cube(), "gray", { name = "error" })
function update(dt)
    local me = find("me")
    if not me then return end
    local p = net.prediction(me)
    if not p then return end
    err.position = vec3(p.error, p.sequence, 0)
    if not ready then
        ready = true
        spawn(Mesh.cube(), "gray", { name = "prediction_ready" })
    end
end
"#,
    );
    two.until(400, "the client got its own body and an ack", |_, c| c.has("me") && c.has("prediction_ready"));
    assert_eq!(two.client.x("settings"), 4.0, "net.correction_speed is 4 m/s");
    assert_eq!(two.client.y("settings"), 4.0, "net.snap_distance defaults to 4 m");

    // 40 frames of "d" on the client: the body must move exactly one input step per frame (0.2 m), with no correction
    // yanking it, and the host must never report a disagreement anywhere near the 4 m snap distance.
    two.client.world.input.key_event(spark_core::Key::D, true);
    let mut previous = two.client.x("me");
    let mut largest = 0.0f32;
    let mut worst_error = 0.0f32;
    let mut steps = 0u32;
    for _ in 0..40 {
        two.step();
        let now = two.client.x("me");
        let step = now - previous;
        largest = largest.max(step.abs());
        steps += 1;
        previous = now;
        let error = two.client.x("error");
        if error.is_finite() {
            worst_error = worst_error.max(error);
        }
    }
    two.client.world.input.key_event(spark_core::Key::D, false);
    assert_eq!(steps, 40);
    assert!((largest - 0.2).abs() < 1e-3, "one frame moved the body {largest} m: the input's 0.2 m and nothing else");
    assert!(worst_error < 0.05, "the host disagreed by {worst_error} m while it agreed: something is not authoritative");
    assert!(worst_error < two.client.y("settings"), "the disagreement reached net.snap_distance: it would have snapped");
    // The body is where 40 input steps put it, and the host has it there too: nothing was added or removed.
    let (own, host) = (two.client.x("me"), two.host.x("me"));
    assert!((own - 8.0).abs() < 1e-3, "40 steps of 0.2 m put the body at 8.0 m, got {own}");
    two.until(60, "the host got the body's last move", |h, c| close(h.x("me"), c.x("me"), 1));
    assert!(close(two.host.x("me"), own, 1), "the host has the body at {host}, the client at {own}");
}
/// (d) Regression: a host-owned object still interpolates (smooth enough, behind the host, and it catches up when the
/// host stops), while the body the client owns does not lag at all.
#[test]
fn a_remote_object_still_interpolates() {
    let mut two = Two::real(
        // bot moves 1 m/s until the host stops it; me is the client's own body.
        r#"
net.host({ port = 7777 })
local bot = spawn(Mesh.cube(), "blue", { name = "bot" })
net.replicate(bot)
net.on("join", function(peer)
    local me = spawn(Mesh.cube(), "red", { name = "me" })
    net.replicate(me, { owner = peer, validate = function(who, pos, rot) return math.abs(pos.x) <= 5 end })
end)
local t = 0
local moving = true
function update(dt)
    if input.pressed("s") then moving = false end
    if moving then
        t += dt
        bot.position = vec3(t, 0, 0)
    end
end
"#,
        r#"
net.join("127.0.0.1:7777")
function fixed_update(dt)
    local me = find("me")
    if me and input.down("d") then me.position = me.position + vec3(0.2, 0, 0) end
end
"#,
    );
    two.until(400, "the client got both objects", |_, c| c.has("bot") && c.has("me"));
    // Let the interpolation fill its window (a few states before the first position is shown).
    for _ in 0..30 {
        two.step();
    }

    // While the host moves it, the client's copy runs behind but forward, in steps no bigger than one clock refresh.
    let mut previous = two.client.x("bot");
    let first = previous;
    let mut largest = 0.0f32;
    let mut lag = f32::INFINITY;
    for _ in 0..60 {
        two.step();
        let now = two.client.x("bot");
        let host = two.host.x("bot");
        // The client's clock estimate is re-measured against wall time (jitter, RTT), so the interpolated copy may step
        // back by up to one send interval of motion (0.05 m at 1 m/s); more than that would be a jump.
        assert!(now >= previous - 0.06, "the client copy jumped backwards: {previous} -> {now}");
        largest = largest.max(now - previous);
        // One send interval of 1 m/s motion is 0.05 m: the client always shows the host at least that far behind.
        assert!(host - now >= 0.045, "the client copy is only {} m behind the host's {host}", host - now);
        lag = lag.min(host - now);
        previous = now;
    }
    let moved = previous - first;
    assert!(moved > 0.2, "the client copy follows the host, it moved {moved} m in 60 frames");
    // One clock refresh (250 ms) of a 1 m/s object is 0.25 m: a step is bounded by that order, not unbounded.
    assert!(largest < 0.5, "one frame moved the client copy {largest} m (more than a clock refresh of motion)");
    eprintln!(
        "(d) client copy: {moved:.3} m in 60 frames, largest single-frame step {largest:.3} m, lag behind the host {lag:.3} m = {:.0} frames",
        lag * 60.0
    );

    // The host stops: the copy catches up with it instead of staying behind (it is not frozen).
    two.host.world.input.key_event(spark_core::Key::S, true);
    two.step();
    two.host.world.input.key_event(spark_core::Key::S, false);
    let stopped = two.frames;
    two.until(120, "the client copy catches up with the stopped host", |h, c| close(h.x("bot"), c.x("bot"), 1));
    eprintln!("(d) caught up after {} frames, host bot x = {}", two.frames - stopped, two.host.x("bot"));

    // ...while the body the client owns moves within one frame of the key going down.
    let own = two.client.x("me");
    two.client.world.input.key_event(spark_core::Key::D, true);
    two.step();
    two.client.world.input.key_event(spark_core::Key::D, false);
    let step = two.client.x("me") - own;
    assert!(close(step, 0.2, 1), "the own body moved 0.2 m in that one frame, got {step}");
    eprintln!("(d) own body moved {step:.3} m in the press frame while the host was {:.3} m behind", two.host.x("me") - two.client.x("me"));
}
