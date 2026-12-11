//! Runs Luau contract scripts headless (no GPU): each must call quit() without errors.

mod common;

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run_script(name: &str, max_frames: u32) {
    run_script_at(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(name), max_frames);
}

fn run_script_at(path: &std::path::Path, max_frames: u32) {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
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
    if let Some(e) = game.error() {
        panic!("{name} failed:\n{e}");
    }
    assert!(world.quit_requested(), "{name} did not finish within {max_frames} frames");
}

#[test]
fn flow_contract() {
    run_script("flow.luau", 2000);
}

#[test]
fn timeline_contract() {
    run_script("timeline.luau", 300);
}

#[test]
fn physics_contract() {
    run_script("physics.luau", 2000);
}

#[test]
fn vehicle_contract() {
    run_script("vehicle.luau", 1000);
}

#[test]
fn cloth_contract() {
    run_script("cloth.luau", 1000);
}

#[test]
fn compound_colliders_and_character_contract() {
    run_script("compound.luau", 10);
}

#[test]
fn draw_contract() {
    run_script("draw.luau", 100);
}

#[test]
fn sprites_are_sorted_by_depth_with_stable_ties() {
    let path = std::env::temp_dir().join(format!("spark-sprite-order-{}.luau", std::process::id()));
    std::fs::write(
        &path,
        r#"
        local texture = Texture.solid("white")
        function render()
            draw.sprites({
                { texture = texture, x = 30, y = 0, depth = 2 },
                { texture = texture, x = 10, y = 0, depth = 1 },
                { texture = texture, x = 20, y = 0, depth = 1 },
            })
        end
    "#,
    )
    .unwrap();
    let mut game = ScriptGame::new(path.clone()).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    run_frame(&mut game, &mut world, 1.0 / 60.0);
    assert!(game.error().is_none(), "{:?}", game.error());
    let vertices = &world.canvas.layer_data(spark_core::Layer::Ui).vertices;
    assert_eq!(vertices.len(), 18);
    assert!(vertices[0].pos[0] < vertices[6].pos[0] && vertices[6].pos[0] < vertices[12].pos[0]);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_luau_reverb_zone_reaches_the_mixer() {
    let path = std::env::temp_dir().join(format!("spark-audio-reverb-{}.luau", std::process::id()));
    std::fs::write(
        &path,
        r#"
        local zone = sound.reverb_zone({ min = vec3(-100, -100, -100), max = vec3(100, 100, 100), preset = "cave", mix = 0.9 })
        assert(zone.preset == "cave", "the preset is read back")
        zone.mix = 0.4
        assert(math.abs(zone.mix - 0.4) < 1e-6, "the mix is read back")
        function update() quit() end
    "#,
    )
    .unwrap();
    let mut game = ScriptGame::new(path.clone()).hot_reload(false);
    let mut world = World::new();
    world.scene.camera.position = spark_core::Vec3::ZERO;
    game.start(&mut world);
    run_frame(&mut game, &mut world, 1.0 / 60.0);
    assert!(game.error().is_none(), "{:?}", game.error());
    assert!((world.audio.reverb_mix() - 0.4).abs() < 1e-6, "the listener inside the box gets the zone's mix");
    let _ = std::fs::remove_file(path);
}

#[test]
fn pbr_contract() {
    run_script("pbr.luau", 10);
}

/// Actions, localization, scene snapshots: from a temp folder with text files.
#[test]
fn systems_contract() {
    let dir = std::env::temp_dir().join(format!("spark-systems-contract-{}", std::process::id()));
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/systems.luau");
    std::fs::create_dir_all(dir.join("locales")).unwrap();
    std::fs::copy(src, dir.join("systems.luau")).unwrap();
    let csv = "key,en,ru\nplay,Play,Играть\ncoins#one,{count} coin,{count} монета\ncoins#few,,{count} монеты\ncoins#other,{count} coins,{count} монет\n";
    std::fs::write(dir.join("locales/texts.csv"), csv).unwrap();
    std::fs::write(dir.join("locales/de.json"), r#"{ "menu": { "quit": "Ende" } }"#).unwrap();
    run_script_at(&dir.join("systems.luau"), 100);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs from a temp folder next to generated images (a valid 6:1 cubemap strip and a square one).
#[test]
fn sky_contract() {
    use spark_core::{Color, ImageData};
    let dir = std::env::temp_dir().join(format!("spark-sky-contract-{}", std::process::id()));
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/sky.luau");
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(src, dir.join("sky.luau")).unwrap();
    ImageData::checker(12, 6, Color::WHITE, Color::BLACK).save_png(&dir.join("assets/not_a_strip.png")).unwrap();
    let strip = ImageData::new(12, 2, [40, 90, 200, 255].repeat(24));
    strip.save_png(&dir.join("assets/sky_strip.png")).unwrap();
    run_script_at(&dir.join("sky.luau"), 10);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn models_contract() {
    // Runs from a temp folder next to a generated skinned model (nothing binary is committed).
    let dir = std::env::temp_dir().join(format!("spark-models-contract-{}", std::process::id()));
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/models.luau");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(src, dir.join("models.luau")).unwrap();
    common::write_test_rig(&dir.join("assets/rig.glb"));
    run_script_at(&dir.join("models.luau"), 2000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn retarget_contract() {
    let dir = std::env::temp_dir().join(format!("spark-retarget-contract-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    common::write_test_rig(&dir.join("assets/source.glb"));
    common::write_test_rig(&dir.join("assets/target.glb"));
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts/retarget.luau");
    std::fs::copy(script, dir.join("retarget.luau")).unwrap();
    run_script_at(&dir.join("retarget.luau"), 300);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shaders_contract() {
    run_script("shaders.luau", 100);
}

#[test]
fn modules_contract() {
    run_script("modules/main.luau", 100);
}

#[test]
fn render_api_contract() {
    run_script("render_api.luau", 10);
}

#[test]
fn infinite_loop_is_stopped() {
    for script in ["infinite_loop.luau", "pcall_loop.luau"] {
        stopped(script);
    }
}

fn stopped(script: &str) {
    // From a temp folder: the error is also written to `error.log` next to the script.
    let dir = std::env::temp_dir().join(format!("spark-loop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(script);
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(script), &path).unwrap();
    let mut game = ScriptGame::new(path).hot_reload(false).timeout(Some(std::time::Duration::from_millis(200)));
    let mut world = World::new();
    game.start(&mut world);
    let t = std::time::Instant::now();
    run_frame(&mut game, &mut world, 1.0 / 60.0);
    let e = game.error().expect("the loop must be stopped with an error");
    assert!(e.contains("infinite loop"), "{script}: {e}");
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn validation_contract() {
    run_script("validation.luau", 10);
}

#[test]
fn debug_contract() {
    run_script("debug.luau", 10);
}

#[test]
fn postfx_contract() {
    run_script("postfx.luau", 10);
}

#[test]
fn ui_contract() {
    run_script("ui.luau", 10);
}
