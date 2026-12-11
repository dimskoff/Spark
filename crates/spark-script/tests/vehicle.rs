//! A car authored in a level: `[node.vehicle]` gives the object a set of wheels and tuning before any script runs,
//! `vehicle.of(obj)` hands that component to Luau, and the physics step settles the loaded car onto its wheels.
//!
//! The scenario is what a game writes: a .scene file with a static ground, a dynamic body with a [node.vehicle] table
//! and a [node.script], the scene read with spark_scene::parse and instantiated into a world with the physics backend
//! installed, then frames of the game running normally.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::doc::instantiate;
use spark_core::{Game, ObjectId, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

/// The level: a ground plane, a car whose wheels and tuning come from the file, and the script that reads them.
const SCENE: &str = r##"[scene]
format_version = 2

[[node]]
id = "ground"
name = "Ground"

[node.transform]
position = [0, -0.5, 0]

[node.mesh]
primitive = "box"
size = [20, 1, 20]

[node.body]
kind = "static"
shape = { type = "box", size = [20, 1, 20] }

[[node]]
id = "car"
name = "Car"

[node.transform]
position = [0, 0.8, 0]

[node.mesh]
primitive = "box"
size = [1.8, 0.5, 4]

[node.body]
kind = "dynamic"
mass = 1200.0
shape = { type = "box", size = [1.8, 0.5, 4] }

[node.vehicle]
wheels = [
    { position = [-0.8, 0, -1.4], steer = true, drive = true, brake = true },
    { position = [0.8, 0, -1.4], steer = true, brake = true },
    { position = [-0.8, 0, 1.4], drive = true, brake = true },
    { position = [0.8, 0, 1.4], brake = true },
]
engine_force = 9000.0
brake_force = 13000.0
max_steer = 35.0
grip = 0.9

[node.script]
path = "scripts/car.luau"
"##;

/// The object script: the car the file made, reached through vehicle.of, not attached from Luau.
const CAR: &str = r#"-- A car: the vehicle is the component the scene file saved.
local Car = {}

function Car:start()
    local v = vehicle.of(self.object)
    assert(v, "vehicle.of returns the object's vehicle")
    assert(#v.wheels == 4, "four wheels come from the file: " .. #v.wheels)
    assert(v.speed == 0, "no throttle before the first step: " .. tostring(v.speed))
    self.name = "Driven"                  -- the test reads this back on the Rust side
end

return Car
"#;

/// The game's global script: an object without the component has no handle, and the error says how to add one.
const MAIN: &str = r#"function start()
    local plain = spawn(Mesh.cube(), "white", { name = "Plain" })
    local ok, err = pcall(function() return vehicle.of(plain) end)
    assert(not ok, "an object with no vehicle has no handle")
    assert(string.find(tostring(err), "no vehicle", 1, true), "the error says how to add one: " .. tostring(err))
end
"#;

struct Run {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
    /// The car of the level. Kept by id: the object script renames it, so a later lookup by name would fail.
    car: ObjectId,
}

impl Run {
    /// A game folder with the level, its script and a global script, started on the instantiated scene.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("spark-vehicle-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).expect("a test folder");
        std::fs::create_dir_all(dir.join("levels")).expect("a test folder");
        std::fs::write(dir.join("levels/car.scene"), SCENE).expect("the scene text");
        std::fs::write(dir.join("scripts/car.luau"), CAR).expect("the object script");
        let main = dir.join("main.luau");
        std::fs::write(&main, MAIN).expect("the global script");
        // The game starts on an empty world (loading the main script resets it); the level is then read from its file
        // and put into the running world, the way a game loads one. Both solvers are installed, as a game does.
        let mut world = World::new();
        spark_physics::install(&mut world);
        let mut game = ScriptGame::new(&main).hot_reload(false);
        game.start(&mut world);
        assert!(game.error().is_none(), "the global script failed: {:?}", game.error());
        let text = std::fs::read_to_string(dir.join("levels/car.scene")).expect("the saved scene");
        let parsed = spark_scene::parse(&text).expect("the scene parses");
        let made = instantiate(&parsed.file, &mut world).expect("the scene instantiates");
        assert_eq!(made.count, 2, "the level is the ground and the car");
        let car = world.scene.find("Car").expect("the level's car");
        Self { dir, game, world, car }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }

    fn y(&self) -> f32 {
        self.world.scene[self.car].transform.position.y
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_car_from_the_file_settles_on_its_wheels_and_reaches_luau() {
    let mut r = Run::new();
    // The component is on the object from the file, before any script ran: four wheels and the file's tuning.
    let saved = r.world.scene[r.car].vehicle.as_ref().expect("the vehicle component of the scene file");
    assert_eq!(saved.wheels.len(), 4, "the wheels of the file");
    assert_eq!(saved.tuning.engine_force, 9000.0);
    assert_eq!(saved.tuning.max_steer, 35f32.to_radians());
    assert_eq!(saved.tuning.grip, 0.9);
    assert_eq!(r.y(), 0.8, "the file's spawn height");

    // The object script reached the same component and renamed the object.
    r.frame();
    assert_eq!(r.game.error(), None);
    assert!(r.failures().is_empty(), "the script's own assertions hold: {:?}", r.failures());
    assert_eq!(r.world.scene[r.car].name, "Driven", "vehicle.of(self.object) reached the car");
    assert_eq!(r.world.scene[r.car].vehicle.as_ref().expect("still a car").wheels.len(), 4);

    // The car starts above the ground (y = 0.8) and falls onto its springs. A 25000 N/m spring per wheel carrying
    // 1200 kg settles at y ≈ 0.53 with about 40% compression, and no slide or bounce is left on its own.
    for _ in 0..180 {
        r.frame();
    }
    assert_eq!(r.game.error(), None);
    assert!(r.failures().is_empty(), "{:?}", r.failures());
    let car = r.world.scene[r.car].vehicle.as_ref().expect("the object keeps its vehicle");
    assert_eq!(car.state.len(), 4);
    for (i, wheel) in car.state.iter().enumerate() {
        assert!(wheel.contact, "wheel {i} came down on the ground");
        assert!(wheel.compression > 0.0, "wheel {i} carries the car: {}", wheel.compression);
    }
    assert!((r.y() - 0.53).abs() < 0.02, "the loaded car settles on its wheels: y = {}", r.y());
    assert!(r.y() < 0.8, "it fell rather than staying at the spawn height");
}
