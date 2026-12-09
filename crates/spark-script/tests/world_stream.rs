//! `world.stream`: cells load around the camera, stay inside the hysteresis band, unload outside it, and free their
//! objects and textures. Driven through a real game folder so the whole path (Lua -> worker thread -> frame) runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use spark_core::{Color, Game, ImageData, TextureId, Vec3, World, run_frame};
use spark_script::ScriptGame;

const CELL: f32 = 10.0;

fn temp_game(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spark-stream-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("world")).unwrap();
    dir
}

fn cell_scene(x: i32, z: i32, material: &str) -> String {
    let position = format!("[{}, 0, {}]", x as f32 * CELL + CELL / 2.0, z as f32 * CELL + CELL / 2.0);
    format!(
        "[scene]\nformat_version = 2\n\n[[node]]\nid = \"c_{x}_{z}\"\nname = \"Cell_{x}_{z}\"\n\n[node.transform]\nposition = {position}\n\n[node.mesh]\nprimitive = \"box\"\nsize = [1, 1, 1]\n\n[node.material]\ncolor = \"#ffffff\"\n{material}"
    )
}

/// A 5x5 world: every cell has one cube named `Cell_<x>_<z>`; `persistent.scene` has `Persistent`.
fn write_world(dir: &Path) {
    std::fs::write(dir.join("world/world.toml"), "[world]\ncell_size = 10\n").unwrap();
    std::fs::write(
        dir.join("world/persistent.scene"),
        "[scene]\nformat_version = 2\n\n[[node]]\nid = \"persistent\"\nname = \"Persistent\"\n\n[node.transform]\nposition = [0, 0, 0]\n",
    )
    .unwrap();
    for x in 0..5 {
        for z in 0..5 {
            std::fs::write(dir.join(format!("world/cell_{x}_{z}.scene")), cell_scene(x, z, "")).unwrap();
        }
    }
}

fn run_until(game: &mut ScriptGame, world: &mut World, mut done: impl FnMut(&World) -> bool) -> bool {
    for _ in 0..4000 {
        run_frame(game, world, 1.0 / 60.0);
        if game.error().is_some() {
            return false;
        }
        if done(world) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

fn idle(world: &World) -> bool {
    world.stream.active && world.stream.cells_loading == 0 && world.stream.cells_pending == 0
}

#[test]
fn cells_load_around_the_camera_unload_behind_it_and_raise_events() {
    let dir = temp_game("move");
    write_world(&dir);
    std::fs::write(
        dir.join("main.luau"),
        r#"
        local loaded, unloaded = 0, 0
        local announced = false

        function start()
            world.on("cell_loaded", function(cell) loaded = loaded + 1 end)
            world.on("cell_unloaded", function(cell) unloaded = unloaded + 1 end)
            world.stream({ folder = "world", radius = 2, budget = 1 })
        end

        function update(dt)
            if loaded > 0 and unloaded > 0 and not announced then
                announced = true
                spawn(Mesh.cube(), "white", { name = "EventsSeen", position = vec3(0, 20, 0) })
            end
        end
    "#,
    )
    .unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    // Cell (0, 0): radius 2 covers the 3x3 existing cells x, z = 0..2.
    world.scene.camera.position = Vec3::new(5.0, 0.0, 5.0);
    assert!(run_until(&mut game, &mut world, |w| idle(w) && w.stream.cells_loaded == 9), "{:?}", game.error());
    for (x, z) in [(0, 0), (2, 2), (1, 0)] {
        assert!(world.scene.find(&format!("Cell_{x}_{z}")).is_some(), "cell ({x}, {z}) is loaded");
    }
    assert!(world.scene.find("Cell_3_0").is_none(), "a cell outside the radius is not loaded");
    assert!(world.scene.find("Persistent").is_some(), "persistent.scene is always loaded");
    assert!(world.stream.max_cells_per_frame <= 1, "budget 1 installs at most one cell per frame");
    let loads = world.stream.loads;

    // Cell (4, 4): radius 2 covers the 3x3 corner cells; the 4 cells within radius + 1 of the old center stay, and
    // the 8 wanted cells that were not loaded yet come in.
    world.scene.camera.position = Vec3::new(45.0, 0.0, 45.0);
    assert!(run_until(&mut game, &mut world, |w| idle(w) && w.stream.cells_loaded == 12), "{:?}", game.error());
    assert!(world.scene.find("Cell_0_0").is_none(), "a far cell is unloaded with its objects");
    assert!(world.scene.find("Cell_4_4").is_some());
    assert!(world.scene.find("Cell_1_1").is_some(), "hysteresis keeps a cell one ring outside the radius");
    assert!(world.scene.find("Persistent").is_some(), "persistent.scene survives every unload");
    assert!(world.stream.loads > loads && world.stream.unloads > 0, "{:?}", world.stream);
    assert!(world.stream.max_cells_per_frame <= 1, "{:?}", world.stream);
    assert!(world.scene.find("EventsSeen").is_some(), "cell_loaded and cell_unloaded ran Lua handlers");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unloading_a_cell_frees_its_texture() {
    let dir = temp_game("assets");
    std::fs::write(dir.join("world/world.toml"), "[world]\ncell_size = 10\n").unwrap();
    ImageData::checker(8, 2, Color::WHITE, Color::BLACK).save_png(&dir.join("tex.png")).unwrap();
    std::fs::write(dir.join("world/cell_0_0.scene"), cell_scene(0, 0, "texture = \"tex.png\"\n")).unwrap();
    std::fs::write(
        dir.join("main.luau"),
        r#"
        function start()
            world.stream({ folder = "world", radius = 0 })
        end
    "#,
    )
    .unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    let base = world.assets.texture_count();
    world.scene.camera.position = Vec3::new(5.0, 0.0, 5.0);
    assert!(run_until(&mut game, &mut world, |w| idle(w) && w.stream.cells_loaded == 1), "{:?}", game.error());
    assert!(world.assets.texture_count() > base, "the cell loaded its material texture");
    let texture = TextureId(base as u32);
    assert!(world.assets.texture_path(texture).is_some(), "the cell's texture is the new slot");
    assert!(world.scene.find("Cell_0_0").is_some());

    // Cell (4, 0) has no file: the center cell is more than radius + 1 away, so it unloads.
    world.scene.camera.position = Vec3::new(45.0, 0.0, 5.0);
    assert!(run_until(&mut game, &mut world, |w| idle(w) && w.stream.cells_loaded == 0 && w.stream.unloads >= 1), "{:?}", game.error());
    assert!(world.scene.find("Cell_0_0").is_none(), "the unloaded cell took its object");
    assert!(world.assets.texture_path(texture).is_none(), "an unpinned texture of the cell is freed (the slot stays white)");
    let _ = std::fs::remove_dir_all(&dir);
}
