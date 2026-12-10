//! The 2D half of the API from Luau: `draw.light2d` / `screen.ambient`, `particles2d.emit` and
//! `Skeleton2d.load` + `obj:attach_skeleton2d`. The scenario is what a 2D game writes: a global script, a skeleton
//! file next to it, frames of the game running normally, and Rust reading the canvas the player would see.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::{Color, Game, Layer, Vec2, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

/// Two bones: the hips at the object, the spine 10 px above them (canvas Y points down).
const SKELETON: &str = r#"{
  "bones": [
    { "name": "root", "x": 0, "y": 0, "rotation": 0, "length": 0 },
    { "name": "spine", "parent": "root", "x": 0, "y": -10, "rotation": -1.5708, "length": 10 },
    { "name": "head", "parent": "spine", "x": 10, "y": 0, "rotation": 0, "length": 6 }
  ],
  "animations": {
    "wave": { "duration": 1.0, "tracks": [
      { "bone": "spine", "keys": [
        { "time": 0.0, "rotation": -1.5708 },
        { "time": 0.5, "rotation": -1.2 },
        { "time": 1.0, "rotation": -1.5708 }
      ] }
    ] }
  }
}"#;

const MAIN: &str = r##"local hero, em

function start()
    hero = group({ name = "Hero", position = vec3(100, 200, 0) })
    assert(hero.bones.spine == nil, "an attached skeleton has no pose before the first animation phase")
    hero:attach_skeleton2d(Skeleton2d.load("hero.skeleton.json"))
    hero:play_skeleton2d("wave")

    em = particles2d.emit({ x = 10, y = 20, rate = 600, life = 2, speed = 0, size = 4, seed = 3 })

    local ok, err = pcall(function() particles2d.emit({ bogus = 1 }) end)
    assert(not ok and string.find(tostring(err), "bogus", 1, true), "an unknown emitter option names the key")
    ok, err = pcall(function() Skeleton2d.load("missing.skeleton.json") end)
    assert(not ok and string.find(tostring(err), "missing.skeleton.json", 1, true), "a missing skeleton names the path")
end

function update(dt)
    if em then hero.name = "particles:" .. tostring(em.count) end
end

function render()
    draw.layer("scene")
    screen.ambient = "#223344"
    draw.light2d({ x = 50, y = 50, radius = 120, color = "#ffffff" })
    -- render() runs after the animation phase, so the pose is this frame's.
    assert(hero.bones.spine ~= nil, "the bones exist in render")
    assert(math.abs(hero.bones.spine.x - 100) < 0.01 and math.abs(hero.bones.spine.y - 190) < 0.01,
        "the spine sits above the object: " .. tostring(hero.bones.spine.x) .. "," .. tostring(hero.bones.spine.y))
    draw.bones(hero)
end
"##;

struct Run {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
}

impl Run {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("spark-lights2d-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a test folder");
        std::fs::write(dir.join("hero.skeleton.json"), SKELETON).expect("the skeleton file");
        let main = dir.join("main.luau");
        std::fs::write(&main, MAIN).expect("the global script");
        let mut world = World::new();
        let mut game = ScriptGame::new(&main).hot_reload(false);
        game.start(&mut world);
        assert!(game.error().is_none(), "the global script failed: {:?}", game.error());
        Self { dir, game, world }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }

    /// The scene vertices as the script produced them: positions and unlit colors (the GPU applies the lights).
    fn seen(&self) -> Vec<([f32; 2], [f32; 4])> {
        self.world.canvas.layer_data(Layer::Scene).vertices.iter().map(|v| (v.pos, v.color)).collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_2d_light_particles_and_skeleton_run_from_luau() {
    let mut a = Run::new();
    let hero = a.world.scene.find("Hero").expect("the script made the hero");
    assert_eq!(a.world.particles2d.len(), 1, "one emitter was created");

    for _ in 0..5 {
        a.frame();
    }
    assert!(a.game.error().is_none(), "{:?}", a.game.error());
    assert!(a.failures().is_empty(), "the script's own assertions hold: {:?}", a.failures());

    // The animation phase posed the skeleton from the object's position, in canvas pixels.
    let pose = &a.world.skeletons2d.runtime(hero).expect("the hero's skeleton").pose;
    let spine = pose.iter().find(|b| b.name == "spine").expect("the spine");
    assert_eq!(spine.position, Vec2::new(100.0, 190.0), "the spine is 10 px above the hips");
    assert!(pose.iter().any(|b| b.name == "head"), "child bones are posed too");

    // The emitter keeps making particles; the script writes the live count onto the object's name.
    let count: usize = a.world.scene[hero].name.trim_start_matches("particles:").parse().expect("a particle count");
    assert!(count > 0, "600 particles a second fill the emitter: {count}");

    // The ambient reached the canvas and the light + bones + particles produced scene vertices. Lighting itself is
    // per pixel on the GPU (see the `spark-render` tests), so the vertices keep their unlit colors here.
    assert_eq!(a.world.canvas.ambient(), Color::hex(0x223344), "screen.ambient set the canvas ambient");
    assert_eq!(a.world.canvas.lights().len(), 1, "draw.light2d added one light");
    let seen = a.seen();
    assert!(!seen.is_empty(), "the scene layer has the bones and particles");
    assert!(a.world.canvas.lights()[0].radius > 0.0, "the light has a reach");

    // The same script, seed and frames make the same picture.
    let mut b = Run::new();
    for _ in 0..5 {
        b.frame();
    }
    assert_eq!(b.seen(), seen, "the seeded particles and the skeleton replay exactly");
    assert!(b.failures().is_empty(), "{:?}", b.failures());
}
