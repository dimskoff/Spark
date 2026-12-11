//! AI building blocks: behavior-tree semantics, perception and the guard scenario, run headless as Luau contracts.

use std::path::Path;

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run_script(name: &str, max_frames: u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(name);
    run_script_at(&path, max_frames);
}

fn run_script_at(path: &Path, max_frames: u32) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut game = ScriptGame::new(path.to_path_buf()).hot_reload(false);
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
    game.start(&mut world);
    for _ in 0..max_frames {
        if world.quit_requested() || game.error().is_some() {
            break;
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    if let Some(error) = game.error() {
        panic!("{name} failed:\n{error}");
    }
    assert!(world.quit_requested(), "{name} did not finish within {max_frames} frames");
}

#[test]
fn tree_and_perception_contract() {
    run_script("ai.luau", 200);
}

#[test]
fn guard_patrols_chases_and_searches_the_last_known_position() {
    run_script("ai_scenario.luau", 2000);
}
