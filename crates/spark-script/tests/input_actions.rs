//! One action map for keyboard, mouse and gamepad, played through a scenario test (`tests/scripts/input_actions.luau`).

use spark_core::{Game, World, run_frame};
use spark_script::{ScriptGame, TaskStatus};

/// The game under test: the scenario binds WASD, `update` asks the actions for the movement vector.
const MAIN: &str = r#"
movement = vec3(0, 0, 0)
function update()
    movement = input.vector("left", "right", "down", "up")
end
"#;

#[test]
fn wasd_actions_drive_the_movement_vector() {
    let dir = std::env::temp_dir().join(format!("spark-input-actions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.luau"), MAIN).unwrap();
    let scenario = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/input_actions.luau");
    std::fs::copy(scenario, dir.join("input_actions.luau")).unwrap();
    let mut game =
        ScriptGame::new(dir.join("main.luau")).hot_reload(false).test(dir.join("input_actions.luau"), "tests/input_actions.luau");
    let mut world = World::new();
    world.physics_mut().set_backend(Box::new(spark_physics::RapierBackend::new()));
    game.start(&mut world);
    let mut status = None;
    for _ in 0..120 {
        if game.error().is_some() {
            break;
        }
        for input in game.take_test_input() {
            input.apply(&mut world);
        }
        run_frame(&mut game, &mut world, 1.0 / 60.0);
        status = game.test_status();
        if matches!(status, Some(TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled)) {
            break;
        }
    }
    let err = game.error().map(str::to_string);
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(e) = err {
        panic!("{e}");
    }
    assert!(matches!(status, Some(TaskStatus::Done)), "scenario did not finish: {status:?}");
}
