//! Particle emitters as an authored component of a level: the emitter the scene file gives an object, driven from
//! Luau through obj:particles() (the no-table form returns the emitter the object already has), and the same document
//! plus seed replaying the same particles.
//!
//! The scenario is what a game writes: a .scene file with a [node.particles] table and a [node.script], the scene read
//! with spark_scene::parse and instantiated into the world, then frames of the game running normally.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use spark_core::doc::instantiate;
use spark_core::{Game, ObjectId, World, run_frame};
use spark_script::ScriptGame;

static N: AtomicUsize = AtomicUsize::new(0);

/// The level: one object, a saved emitter, and the script that drives it.
const SCENE: &str = r##"[scene]
format_version = 2

[[node]]
id = "sparkle"
name = "Sparkle"

[node.particles]
rate = 4.0
life = [4.0, 4.0]
speed = [0.0, 0.0]
size = [0.2, 0.2]
color = { start = "#ff8800", end = "#ff880000" }
seed = 7

[node.script]
path = "scripts/emitter.luau"
"##;

/// The object script: no obj:particles({ ... }), just the emitter the file made.
const EMITTER: &str = r#"-- A sparkle: the emitter is the particles component the scene file saved.
local Sparkle = {}

function Sparkle:update(dt)
    if self.done then return end
    self.done = true
    local p = self:particles()              -- no table: the emitter the object already has
    assert(p.rate == 4, "the rate comes from the file: " .. tostring(p.rate))
    assert(p.count == 0, "nothing alive before the first burst: " .. tostring(p.count))
    p:burst(25)
    assert(p.count == 25, "a burst births at once: " .. tostring(p.count))
    p.rate = 3                              -- written into the particles component
    self.name = "burst:" .. p.count         -- the test reads this back on the Rust side
end

return Sparkle
"#;

/// The game's global script: the rest of the emitter surface (obj:particles({ ... }), the missing-emitter error).
const MAIN: &str = r#"function start()
    local plain = spawn(Mesh.cube(), "white", { name = "Plain" })
    -- An object without the component has no handle, and the error says how to add one.
    local ok, err = pcall(function() return plain:particles() end)
    assert(not ok, "an object with no emitter has no handle")
    assert(string.find(tostring(err), "no emitter", 1, true), "the error says how to add one: " .. tostring(err))
    -- A script can still add one: the component is part of the object from then on.
    local p = plain:particles({ rate = 0, life = 2, seed = 1 })
    assert(p.count == 0 and p.rate == 0, "obj:particles({ ... }) makes an emitter")
    plain:particles():remove()
    ok, err = pcall(function() return plain:particles() end)
    assert(not ok, "remove drops the component")
end
"#;

struct Run {
    dir: PathBuf,
    game: ScriptGame,
    world: World,
    /// The object of the level. Kept by id: the object script renames it, so a later lookup by name would fail.
    sparkle: ObjectId,
}

impl Run {
    /// A game folder with the level, its script and a global script, started on the instantiated scene.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("spark-particles-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).expect("a test folder");
        std::fs::create_dir_all(dir.join("levels")).expect("a test folder");
        std::fs::write(dir.join("levels/sparkle.scene"), SCENE).expect("the scene text");
        std::fs::write(dir.join("scripts/emitter.luau"), EMITTER).expect("the object script");
        let main = dir.join("main.luau");
        std::fs::write(&main, MAIN).expect("the global script");
        // The game starts on an empty world (loading the main script resets it); the level is then read from its file
        // and put into the running world, the way a game loads one.
        let mut world = World::new();
        let mut game = ScriptGame::new(&main).hot_reload(false);
        game.start(&mut world);
        assert!(game.error().is_none(), "the global script failed: {:?}", game.error());
        let text = std::fs::read_to_string(dir.join("levels/sparkle.scene")).expect("the saved scene");
        let parsed = spark_scene::parse(&text).expect("the scene parses");
        let made = instantiate(&parsed.file, &mut world).expect("the scene instantiates");
        assert_eq!((made.count, made.roots.len()), (1, 1), "the level is one object");
        let sparkle = world.scene.find("Sparkle").expect("the level's object");
        Self { dir, game, world, sparkle }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
    }

    /// The object of the level (the only one the file has), by the id it had when the level loaded.
    fn id(&self) -> ObjectId {
        self.sparkle
    }

    /// Live particles of its emitter.
    fn count(&self) -> usize {
        self.world.particles.get(self.id()).expect("a running emitter").count()
    }

    fn failures(&self) -> Vec<String> {
        self.world.script_failures().iter().map(|f| f.message.clone()).collect()
    }

    /// The positions of the quads the emitter draws: they follow the seeded random numbers of the emitter.
    fn drawn_positions(&self) -> Vec<[f32; 3]> {
        let drawn = self.world.scene.iter().find(|(_, o)| o.is_transient()).map(|(_, o)| o).expect("the drawn particles are an object");
        let mesh = drawn.mesh.expect("the drawn particles have a mesh");
        self.world.assets.mesh(mesh).expect("the mesh is in the assets").vertices.iter().map(|v| v.position).collect()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_saved_emitter_bursts_from_luau_and_replays_with_its_seed() {
    let mut a = Run::new();
    // The component is on the object from the file, before any script ran.
    let id = a.id();
    let saved = a.world.scene[id].emitter.expect("the particles component of the scene file");
    assert_eq!((saved.rate, saved.seed), (4.0, 7), "the emitter of the file");
    assert_eq!(a.count(), 0, "the emitter runs, with no particles yet");

    // One frame: the object script bursts 25 and writes its rate back into the component.
    a.frame();
    assert_eq!(a.game.error(), None);
    assert!(a.failures().is_empty(), "the script's own assertions hold: {:?}", a.failures());
    let spec = a.world.scene[id].emitter.expect("the object keeps its emitter");
    assert_eq!(spec.rate, 3.0, "p.rate reached the particles component");
    assert_eq!(spec.seed, 7, "the rest of the component is untouched");
    assert_eq!(a.count(), 25, "p:burst(25) births at once");
    assert_eq!(a.world.scene[id].name, "burst:25", "what the script saw (p.count)");

    // The burst lives on; 3 particles a second keep coming.
    a.frame();
    assert_eq!(a.count(), 25, "rate 3/s is a third of a particle in one frame");
    for _ in 0..40 {
        a.frame();
    }
    assert!(a.count() > 25, "the emitter keeps making particles: {}", a.count());
    assert_eq!(a.game.error(), None);
    assert!(a.failures().is_empty(), "{:?}", a.failures());

    // The same document and the same seed make the same particles in a second run of the same scenario.
    let mut b = Run::new();
    for _ in 0..42 {
        b.frame();
    }
    assert_eq!(b.count(), a.count(), "the same frames, the same count");
    assert_eq!(b.drawn_positions(), a.drawn_positions(), "seed 7 replays the same particles");
    assert!(b.failures().is_empty(), "{:?}", b.failures());
}
