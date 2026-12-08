//! A camera rig follows a moving object, then keeps the scene camera there.

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

#[test]
fn a_follow_rig_tracks_a_moving_object_and_stops() {
    let path = std::env::temp_dir().join(format!("spark-camera-rig-{}.luau", std::process::id()));
    std::fs::write(
        &path,
        r#"
        local target
        local rig
        local frame = 0

        function start()
            target = spawn(Mesh.cube(), "white", { name = "Target", position = vec3(0, 1, 0) })
            rig = camera.rig({
                mode = "follow", target = target, offset = vec3(0, 3, 8), damping = 0.1,
            })
            rig:shake(0.4)
        end

        function update(dt)
            frame = frame + 1
            if frame <= 120 then
                target.position = vec3(frame * 0.1, 1, 0)
            end
            if frame == 170 then
                rig:set({ damping = 0.2 })
                rig:stop()
            end
        end
    "#,
    )
    .expect("write the scenario");

    let mut game = ScriptGame::new(path.clone()).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    for _ in 0..180 {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    let _ = std::fs::remove_file(&path);
    assert!(game.error().is_none(), "{:?}", game.error());

    let target = world.scene.find("Target").expect("the target object");
    let target = world.scene.world_position(target);
    let camera = world.scene.camera.position;
    // The target stopped moving at x = 12 after 2 s; the last 1 s settles the 0.1 s damping.
    assert!(target.distance(spark_core::Vec3::new(12.0, 1.0, 0.0)) < 1e-3, "target ended at {target}");
    assert!(camera.distance(spark_core::Vec3::new(12.0, 4.0, 8.0)) < 0.2, "the camera followed the target: {camera}");
    assert!(world.camera_rigs.is_empty(), "rig:stop left the camera where it was");
    assert!(world.scene.camera.position.distance(spark_core::Vec3::new(12.0, 4.0, 8.0)) < 0.2);
}
