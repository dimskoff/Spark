//! `physics.character` from Luau: one handle drives a kinematic capsule through a game-like course.
//!
//! The script is what a game writes: a level built in `start`, a character handle, and a `fixed_update` that walks,
//! jumps, shoves a crate and crouches under a low tunnel. The Rust side runs the frames and reads the result back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::{Game, ObjectId, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

const MAIN: &str = r##"-- A character course: a crate to push, a low tunnel to crouch through.
local hero, control, crate, frame

function start()
    sun(vec3(-0.5, -1, -0.3), "white", 1.2)
    sky(true)
    spawn(Mesh.plane(60), "#556b55", { body = "static" })
    -- The tunnel's floor is the ground; its ceiling leaves 1.5 m of headroom, enough when crouched (1 m) only.
    spawn(Mesh.box(4, 0.4, 1), "#777777", { position = vec3(6, 1.7, 0), body = "static" })
    crate = spawn(Mesh.box(1, 1, 1), "#c8873a", { name = "Crate", position = vec3(1.5, 0.5, -2), body = { type = "dynamic", mass = 5 } })
    hero = spawn(Mesh.cylinder(0.35, 1.8), "#4a90e0", {
        name = "Hero",
        position = vec3(0, 0.9, -2),
        body = { type = "kinematic", shape = "capsule", radius = 0.35, height = 1.8 },
    })
    control = physics.character(hero, { speed = 5, jump_speed = 5 })

    -- The handle is the object's controller, and a misspelled option names the allowed keys instead of being ignored.
    assert(control.object.id == hero.id, "the handle belongs to the object")
    assert(math.abs(control.height - 1.8) < 0.01, "the standing height comes from the capsule: " .. control.height)
    assert(not control.grounded, "nothing is grounded before the first step")
    assert(control.on_platform == nil, "no platform yet")
    local ok, err = pcall(function() return physics.character(hero, { speeed = 3 }) end)
    assert(not ok, "an unknown option is an error")
    assert(string.find(tostring(err), "unknown option", 1, true), "the error explains the option: " .. tostring(err))
    frame = 0
end

function fixed_update(dt)
    frame += 1
    local direction = vec3(0, 0, 0)
    if frame == 11 then
        control:jump()
    elseif frame == 12 then
        assert(control.velocity.y > 0.5, "the jump left the ground: " .. control.velocity.y)
        assert(not control.grounded, "airborne one step after the jump")
    elseif frame >= 76 and frame <= 100 then
        direction = vec3(1, 0, 0) -- walk into the crate
    elseif frame >= 101 and frame <= 124 then
        direction = vec3(0, 0, 1) -- side-step into the tunnel lane
    elseif frame == 125 then
        assert(control:crouch(true), "crouches in the open")
        assert(control.crouching and control.height < 1.2, "the capsule shrank: " .. control.height)
    elseif frame >= 126 and frame <= 190 then
        direction = vec3(1, 0, 0) -- crouch-walk under the ceiling
    elseif frame == 191 then
        assert(not control:crouch(false), "the ceiling refuses standing up")
        assert(control.crouching, "still crouched")
    elseif frame >= 192 and frame <= 235 then
        direction = vec3(-1, 0, 0) -- back out into the open
    elseif frame == 236 then
        assert(control:crouch(false), "stands up in the open")
        assert(math.abs(control.height - 1.8) < 0.01, "back to the standing height: " .. control.height)
    elseif frame >= 237 and frame <= 239 then
        direction = vec3(-1, 0, 0) -- step back into the open
    elseif frame == 240 then
        direction = vec3(-1, 0, 0)
        assert(control:crouch(true), "crouches while walking")
    elseif frame == 241 then
        direction = vec3(-1, 0, 0)
        assert(control:crouch(false), "stands while walking in the open")
        assert(math.abs(control.height - 1.8) < 0.01, "standing height while moving: " .. control.height)
    elseif frame >= 242 and frame <= 260 then
        direction = vec3(1, 0, 0) -- walk back towards the course
    end
    control:move(direction, dt)
end
"##;

struct Run {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
    hero: ObjectId,
    crate_id: ObjectId,
}

impl Run {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("spark-character-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a test folder");
        let main = dir.join("main.luau");
        std::fs::write(&main, MAIN).expect("the global script");
        let mut world = World::new();
        spark_physics::install(&mut world);
        let mut game = ScriptGame::new(&main).hot_reload(false);
        game.start(&mut world);
        assert!(game.error().is_none(), "the global script failed: {:?}", game.error());
        let hero = world.scene.find("Hero").expect("the level's character");
        let crate_id = world.scene.find("Crate").expect("the level's crate");
        Self { dir, game, world, hero, crate_id }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }

    fn x(&self, id: ObjectId) -> f32 {
        self.world.scene.world_position(id).x
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_luau_character_pushes_a_crate_jumps_and_crouches_under_a_ceiling() {
    let mut r = Run::new();
    let crate_start = r.x(r.crate_id);
    let hero_start = r.x(r.hero);

    for _ in 0..300 {
        r.frame();
    }
    assert_eq!(r.game.error(), None);
    assert!(r.failures().is_empty(), "the script's own assertions held every frame: {:?}", r.failures());

    let crate_end = r.x(r.crate_id);
    assert!(crate_end > crate_start + 0.4, "the character pushed the crate: {crate_start} -> {crate_end}");
    let hero = r.world.scene.world_position(r.hero);
    assert!(hero.x > hero_start + 1.0, "the character walked the course: x = {}", hero.x);
    let spark_core::Shape::Capsule { height, .. } = r.world.scene[r.hero].body.as_ref().expect("the character keeps its body").shape else {
        panic!("the character body stayed a capsule");
    };
    assert!((height - 1.8).abs() < 0.01, "it stood up again in the open, height = {height}");
    assert!((hero.y - 0.9).abs() < 0.05, "back on the ground at the standing height: y = {}", hero.y);
}
