//! Navigation runtime pieces: dynamic obstacles, painted area prices and link traversals, run headless as Luau contracts.

use std::path::Path;

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run_script(name: &str, max_frames: u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(name);
    let mut game = ScriptGame::new(path.clone()).hot_reload(false);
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
fn obstacle_area_and_link_contract() {
    run_script("nav.luau", 2400);
}
