//! The `animator` component of a level: a .scene file carries a state machine, its transitions and an event marker with
//! values; the machine plays as soon as the level loads, a script drives it with `set_param`, and the marker reaches the
//! script through `animation_event` with its payload.
//!
//! The scenario is what a game writes: a .scene file with a model mesh, `[node.animator]` and `[node.script]`, the scene
//! read with `spark_scene::parse` and instantiated into the running world, then frames of the game running normally.

mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::doc::instantiate;
use spark_core::{Game, ObjectId, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

// The level: the test rig of `common` (idle, walk and reach clips) as a tree of nodes, the machine the file carries, and
// the script that drives it. The `body` node holds the model mesh; `hero` holds the animator and runs the script.
const SCENE: &str = r##"[scene]
format_version = 2

[[node]]
id = "hero"
name = "Hero"

[node.animator]
initial = "idle"
states = [{ name = "idle", clip = "idle" }, { name = "walk", clip = "walk" }]
transitions = [{ to = "walk", when = ["speed > 0.1"] }]
events = [{ clip = "walk", time = 0.2, name = "footstep", payload = [
    { name = "damage", number = 10 },
    { name = "surface", text = "gravel" },
    { name = "loud", flag = true },
    { name = "at", vector = [1, 0, 2] },
] }]

[node.script]
path = "scripts/hero.luau"

[[node]]
id = "root"
parent = "hero"
name = "root"

[[node]]
id = "foot"
parent = "root"
name = "foot.L"

[[node]]
id = "spine"
parent = "root"
name = "spine"

[[node]]
id = "head"
parent = "spine"
name = "head"

[[node]]
id = "hand"
parent = "spine"
name = "hand.R"

[[node]]
id = "body"
parent = "hero"
name = "body"

[node.mesh]
asset = "assets/rig.glb"
node = "body"
"##;

// The object script: it never builds a machine, it drives the one the file saved and reads the values of its marker.
const HERO: &str = r#"-- The hero: the scene file gave the object its animator.
local Hero = { frames = 0 }

function Hero:update(dt)
    self.frames = self.frames + 1
    if self.frames == 1 then
        assert(self:animation_state() == "idle", "the machine starts where the file says: " .. tostring(self:animation_state()))
        self:on("animation_event", function(name, clip, time, payload)
            if name ~= "footstep" then return end
            assert(clip == "walk", "the clip of the marker: " .. tostring(clip))
            assert(math.abs(time - 0.2) < 1e-4, "the time of the marker: " .. tostring(time))
            assert(payload.damage == 10, "a number: " .. tostring(payload.damage))
            assert(payload.surface == "gravel", "a string: " .. tostring(payload.surface))
            assert(payload.loud == true, "a flag: " .. tostring(payload.loud))
            assert(payload.at.x == 1 and payload.at.y == 0 and payload.at.z == 2, "a vector: " .. tostring(payload.at))
            self.heard = (self.heard or 0) + 1
            self.name = "footsteps:" .. self.heard   -- how many fired: the test reads it back
        end)
        self:set_param("speed", 1)
    end
    if self.frames == 3 then
        assert(self:animation_state() == "walk", "speed moved the machine to walk: " .. tostring(self:animation_state()))
    end
end

return Hero
"#;

// The game's global script: the level is loaded from the test, the script only needs a frame loop.
const MAIN: &str = r#"function start()
end
"#;

struct Run {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
    /// The root of the level, by id: the object script renames it, so a later lookup by name would fail.
    hero: ObjectId,
}

impl Run {
    /// A game folder with the rig, the level, its object script and a global script, started on the instantiated scene.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("spark-anim-scene-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).expect("a test folder");
        std::fs::create_dir_all(dir.join("levels")).expect("a test folder");
        common::write_test_rig(&dir.join("assets/rig.glb"));
        std::fs::write(dir.join("levels/hero.scene"), SCENE).expect("the scene text");
        std::fs::write(dir.join("scripts/hero.luau"), HERO).expect("the object script");
        let main = dir.join("main.luau");
        std::fs::write(&main, MAIN).expect("the global script");
        let mut world = World::new();
        let mut game = ScriptGame::new(&main).hot_reload(false);
        game.start(&mut world);
        assert!(game.error().is_none(), "the global script failed: {:?}", game.error());
        let text = std::fs::read_to_string(dir.join("levels/hero.scene")).expect("the saved scene");
        let parsed = spark_scene::parse(&text).expect("the scene parses");
        let made = instantiate(&parsed.file, &mut world).expect("the scene instantiates");
        assert_eq!(made.count, 7, "the level is the hero and the six nodes of the rig");
        let hero = world.scene.find("Hero").expect("the level's object");
        assert!(world.scene[hero].animator.is_some(), "the animator component came with the file");
        assert!(world.animator.instance(hero).is_some(), "the tree of the file is an animated instance");
        Self { dir, game, world, hero }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    /// The state the machine runs (`obj:animation_state()` reads the same).
    fn state(&self) -> Option<String> {
        self.world.animator.instance(self.hero).and_then(|i| i.machine()).map(|m| m.states[m.current].name.clone())
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_saved_machine_plays_from_luau_and_its_marker_carries_values() {
    let mut run = Run::new();
    assert_eq!(run.state().as_deref(), Some("idle"), "the machine starts in the state of the file");

    // The object script sets `speed` on the first frame; the machine moves to walk and the marker at 0.2 s of walk
    // fires with its payload, which the listener writes back into the object's name.
    for _ in 0..30 {
        run.frame();
    }
    assert_eq!(run.game.error(), None, "the script ran: {:?}", run.game.error());
    assert!(run.failures().is_empty(), "the script's own assertions hold: {:?}", run.failures());
    assert_eq!(run.state().as_deref(), Some("walk"), "the transition on speed > 0.1 fired");
    assert_eq!(run.world.scene[run.hero].name, "footsteps:1", "the callback ran with the payload of the marker");

    // The machine keeps playing: walk loops at 1.2 s, so the marker at 0.2 s fires again and carries its values again.
    for _ in 0..80 {
        run.frame();
    }
    assert!(run.failures().is_empty(), "{:?}", run.failures());
    assert_eq!(run.state().as_deref(), Some("walk"), "walk loops");
    assert_eq!(run.world.scene[run.hero].name, "footsteps:2", "the marker fires once per loop of the clip");
}
