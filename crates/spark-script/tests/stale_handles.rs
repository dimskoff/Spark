//! Handles taken before a scene is replaced, restored or reloaded must never reach the objects of the new scene
//! (Gate 0). `obj.id` is only the slot number and may repeat; identity is compared with `==`, which includes the generation.

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run(files: &[(&str, &str)], frames: usize) -> Option<String> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir =
        std::env::temp_dir().join(format!("spark-stale-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..frames {
        if game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    let e = game.error().map(str::to_string);
    drop(game);
    let _ = std::fs::remove_dir_all(&dir);
    e
}

/// A restored snapshot replaces the world: old handles are gone, new objects get fresh identities and cannot be
/// reached through an old handle, even when their slot is reused.
#[test]
fn handles_do_not_survive_scene_restore() {
    let main = r#"
local old = spawn(Mesh.cube(), "red")
old.name = "old"
local snap = scene.snapshot()
old:destroy()
local fresh = spawn(Mesh.cube(), "blue")
fresh.name = "fresh"
assert(not old:exists(), "a destroyed object must not exist")
assert(fresh:exists())
assert(fresh ~= old, "identity was reused")
local restored = scene.restore(snap)
assert(not fresh:exists(), "the replaced scene's object survived restore")
assert(not old:exists(), "an old handle came back to life")
for _, r in restored do
    assert(r ~= old and r ~= fresh, "restored object reuses a stale identity")
end
local ok = pcall(function() fresh.visible = true end)
assert(not ok, "writing through a stale handle must fail")
"#;
    assert_eq!(run(&[("main.luau", main)], 2), None);
}

/// Loading a scene file with `replace = true` invalidates the handles of the level that was left.
#[test]
fn handles_do_not_survive_scene_load_replace() {
    let main = r#"
local a = spawn(Mesh.cube(), "red")
local b = spawn(Mesh.cube(), "red")
scene.save("level.scene")
local loaded = scene.load("level.scene", { replace = true })
assert(not a:exists() and not b:exists(), "handles of the left level survive")
assert(#loaded == 2, "the new level has " .. #loaded .. " roots")
for _, o in loaded do
    assert(o:exists())
    assert(o ~= a and o ~= b, "new object aliases an old handle")
end
a.position = vec3(1, 2, 3)
"#;
    let e = run(&[("main.luau", main)], 2).expect("writing through a stale handle is an error");
    assert!(e.contains("object was destroyed"), "{e}");
}
