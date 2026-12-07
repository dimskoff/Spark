use crate::profile::Phase;
use crate::world::World;

/// A game. Implement this and pass it to `spark::App::run`.
///
/// Every frame runs in this exact order:
/// 1. input is collected
/// 2. `fixed_update` 0..N times (fixed step `world.time.fixed_dt`, for physics / deterministic logic),
///    each one followed by independent 3D and 2D physics steps (in that order)
/// 3. `update` once (variable `dt`)
/// 4. animations advance (models spawned from glTF files are posed and skinned)
/// 5. `late_update` once (cameras, things that follow other things); a scene with an active camera node renders from
///    that node (the render camera is synced from it after `update` and `late_update`)
/// 6. `draw` once (2D drawing on `world.canvas`; the canvas is cleared at the start of every frame)
/// 7. queued sounds are sent to the audio backend
/// 8. render
///
/// All `dt` values are scaled by `world.time.scale`.
pub trait Game {
    /// Called once before the first frame. Build the scene here.
    fn start(&mut self, _world: &mut World) {}

    /// Called 0..N times per frame with a constant `dt` (default 1/60 s).
    fn fixed_update(&mut self, _world: &mut World, _dt: f32) {}

    /// Called every frame. `dt` = seconds since the previous frame.
    fn update(&mut self, _world: &mut World, _dt: f32) {}

    /// Called every frame after `update`.
    fn late_update(&mut self, _world: &mut World, _dt: f32) {}

    /// Called every frame after `late_update`: draw 2D shapes, sprites and text on `world.canvas`.
    fn draw(&mut self, _world: &mut World) {}

    /// The error that currently stops the game, if any (a script error shown on screen).
    /// Tools like Spark Editor display it; `None` = running fine.
    fn error(&self) -> Option<&str> {
        None
    }
}

/// Runs one frame of game logic (steps 2-7). Used by every runner so they behave identically.
///
/// `real_dt` is the measured wall-clock delta. The simulation delta is clamped and scaled by `world.time`; a hitch
/// is reported through `time.unscaled_*` without fast-forwarding the game.
///
/// `world.profile` is off by default; when a caller enables it, every phase is timed with [`std::time::Instant`].
/// Profiling adds no allocation per frame and reads no clock when it is disabled.
pub fn run_frame<G: Game + ?Sized>(game: &mut G, world: &mut World, real_dt: f32) {
    world.time.advance(real_dt);
    run_frame_after_advance(game, world);
}

/// Like [`run_frame`], but the caller supplies the simulation delta explicitly (deterministic headless runs: one
/// simulated step per frame). `real_dt` is still recorded as real time, so `time.unscaled_*` never lies.
pub fn run_frame_fixed<G: Game + ?Sized>(game: &mut G, world: &mut World, real_dt: f32, sim_dt: f32) {
    world.time.advance_fixed(real_dt, sim_dt);
    run_frame_after_advance(game, world);
}

fn run_frame_after_advance<G: Game + ?Sized>(game: &mut G, world: &mut World) {
    let frame_start = world.profile.begin_frame();
    let mut t = world.profile.mark();
    // As it was when the frame began: the key that ends the pause belongs to the pause.
    let paused = world.time.is_paused();
    let (w, h) = world.canvas.output_size();
    let internal = world.render.internal_size(w, h);
    world.canvas.begin_frame(internal);
    world.branding.begin_frame();
    world.profile.record(Phase::Other, t);
    // `time.frame` still counts the frame that ended: the events belong to it.
    t = world.profile.mark();
    let ended = world.time.frame.saturating_sub(1);
    world.physics.end_frame_events(ended);
    world.physics2d.events.clear();
    world.profile.record(Phase::Physics, t);
    let steps = world.time.fixed_steps();
    let fixed = world.time.fixed_dt;
    for i in 0..steps {
        t = world.profile.mark();
        world.input.begin_fixed_step(i == 0);
        world.profile.record(Phase::Input, t);
        t = world.profile.mark();
        world.scene.begin_interp_step();
        world.profile.record(Phase::Scene, t);
        t = world.profile.mark();
        game.fixed_update(world, fixed);
        world.profile.record(Phase::FixedUpdate, t);
        t = world.profile.mark();
        crate::nav::update(world, fixed);
        if let Err(e) = crate::physics::step(world, fixed) {
            log::error!("physics: {e}");
        }
        if let Err(e) = crate::physics2d::step(world, fixed) {
            log::error!("physics2d: {e}");
        }
        world.profile.record(Phase::Physics, t);
        t = world.profile.mark();
        world.scene.end_interp_step();
        world.profile.record(Phase::Scene, t);
    }
    if steps > 0 {
        t = world.profile.mark();
        world.input.end_fixed_steps();
        world.profile.record(Phase::Input, t);
    }
    let dt = world.time.dt;
    t = world.profile.mark();
    world.ui.begin(&world.canvas, &world.input);
    world.profile.record(Phase::Other, t);
    t = world.profile.mark();
    game.update(world, dt);
    world.profile.record(Phase::Update, t);
    // A camera node that a script moved (obj.position = ...) moves the render camera (no camera node: one check).
    t = world.profile.mark();
    world.scene.sync_camera_from_node();
    world.profile.record(Phase::Scene, t);
    t = world.profile.mark();
    crate::animation::update(world, dt);
    world.profile.record(Phase::Animation, t);
    t = world.profile.mark();
    game.late_update(world, dt);
    world.profile.record(Phase::Scripts, t);
    t = world.profile.mark();
    world.scene.sync_camera_from_node();
    crate::particles::update(world, dt);
    world.profile.record(Phase::Other, t);
    t = world.profile.mark();
    game.draw(world);
    world.profile.record(Phase::Scripts, t);
    t = world.profile.mark();
    world.ui.end();
    world.input.end_frame();
    if paused {
        world.input.drop_carried();
    }
    world.profile.record(Phase::Other, t);
    t = world.profile.mark();
    crate::audio::flush(world);
    world.profile.record(Phase::Audio, t);
    world.profile.end_frame(frame_start);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Key;

    /// Counts the presses `fixed_update` sees; Escape ends the pause.
    #[derive(Default)]
    struct Count {
        space: u32,
        escape: u32,
    }

    impl Game for Count {
        fn fixed_update(&mut self, world: &mut World, _: f32) {
            self.space += u32::from(world.input.pressed(Key::Space));
            self.escape += u32::from(world.input.pressed(Key::Escape));
        }
        fn update(&mut self, world: &mut World, _: f32) {
            if world.input.pressed(Key::Escape) {
                world.time.scale = 1.0;
            }
        }
    }

    #[test]
    fn presses_of_a_pause_do_not_reach_fixed_update() {
        let (mut g, mut w) = (Count::default(), World::new());
        let mut tap = |w: &mut World, key| {
            w.input.key_event(key, true);
            w.input.key_event(key, false);
            run_frame(&mut g, w, 1.0 / 60.0);
            (g.space, g.escape)
        };
        assert_eq!(tap(&mut w, Key::Space), (1, 0));
        w.time.scale = 0.0;
        tap(&mut w, Key::Space);
        assert_eq!(tap(&mut w, Key::Escape), (1, 0));
        assert_eq!(w.time.scale, 1.0);
        assert_eq!(tap(&mut w, Key::A), (1, 0), "nothing of the pause is left");
        assert_eq!(tap(&mut w, Key::Space), (2, 0));
    }
}
