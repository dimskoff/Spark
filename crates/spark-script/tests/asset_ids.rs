//! `asset(id)` gives the current path of an asset by its stable id in `spark.assets.toml`.

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn run(files: &[(&str, &str)]) -> Option<String> {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "spark-assetids-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    for _ in 0..2 {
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

const REGISTRY: &str = "format_version = 1\nnext_id = 3\n\n[[asset]]\nid = \"a0001\"\npath = \"art/player.png\"\nsha256 = \"x\"\nsize = 1\nkind = \"texture\"\n\n[[asset]]\nid = \"a0002\"\npath = \"sounds/a \\\"b\\\".ogg\"\nsha256 = \"y\"\nsize = 1\nkind = \"audio\"\n";

#[test]
fn an_id_gives_the_current_path() {
    let main = "assert(asset('a0001') == 'art/player.png', asset('a0001'))\nassert(asset('a0002') == 'sounds/a \"b\".ogg')\n";
    assert_eq!(run(&[("main.luau", main), ("spark.assets.toml", REGISTRY)]), None);
}

/// Loaders take an id where they take a path; the file can be renamed and the game still loads it.
#[test]
fn loaders_accept_ids() {
    let dir = std::env::temp_dir().join(format!("spark-assetids-load-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("art")).unwrap();
    spark_core::ImageData::checker(8, 2, spark_core::Color::WHITE, spark_core::Color::GRAY).save_png(&dir.join("art/player.png")).unwrap();
    std::fs::write(dir.join("spark.assets.toml"), REGISTRY).unwrap();
    let main = "assert(Texture.load('a0001').width == 8, 'load by id')\nassert(Texture.load('art/player.png').width == 8)\n\
                local h = Texture.load_async('a0001')\nassert(h.path == 'art/player.png', h.path)\n";
    std::fs::write(dir.join("main.luau"), main).unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false);
    let mut world = World::new();
    game.start(&mut world);
    run_frame(&mut game, &mut world, 1.0 / 60.0);
    let error = game.error().map(str::to_string);
    drop(game);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(error, None);
}

#[test]
fn unknown_ids_and_a_missing_registry_are_errors_that_say_what_to_do() {
    let e = run(&[("main.luau", "local _ = asset('a0003')\n"), ("spark.assets.toml", REGISTRY)]).expect("an error");
    assert!(e.contains("no asset with this id") && e.contains("did you mean"), "{e}");
    let e = run(&[("main.luau", "local _ = asset('a0001')\n")]).expect("an error");
    assert!(e.contains("spark assets --update"), "{e}");
}
