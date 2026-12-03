//! A level's textures leave memory with the level (unless the next level or game code uses them).

use spark_core::{Color, ImageData, World};
use spark_scene::{FsLoader, load_scene, parse};

fn level(texture: &str) -> String {
    format!(
        "[scene]\nformat_version = 1\n\n[[node]]\nid = \"a\"\nname = \"Box\"\n\n[node.mesh]\nprimitive = \"box\"\n\n[node.material]\ntexture = \"{texture}\"\n"
    )
}

#[test]
fn the_textures_of_a_level_go_with_it() {
    let dir = std::env::temp_dir().join(format!("spark-level-assets-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for name in ["stone.png", "wood.png", "kept.png"] {
        ImageData::solid(Color::RED).save_png(&dir.join(name)).unwrap();
    }
    let mut w = World::new();
    w.assets.root = dir.clone();
    w.assets.confine = true;
    let mut files = FsLoader::new(&dir, true);
    let load = |w: &mut World, files: &mut FsLoader, tex: &str| {
        let file = parse(&level(tex)).unwrap().file;
        load_scene(w, &file, files, true).unwrap();
    };
    // Game code loads one texture itself: it stays, whatever levels do.
    let kept = w.assets.load_texture("kept.png").unwrap();
    w.assets.pin_texture(kept);
    load(&mut w, &mut files, "stone.png");
    assert!(w.assets.uses_file(&dir.join("stone.png")));
    load(&mut w, &mut files, "wood.png");
    assert!(!w.assets.uses_file(&dir.join("stone.png")), "the first level's texture went with it");
    assert!(w.assets.uses_file(&dir.join("wood.png")));
    // The same texture in the next level stays loaded (same id, nothing decoded again).
    let wood = w.assets.load_texture("wood.png").unwrap();
    load(&mut w, &mut files, "wood.png");
    assert_eq!(w.assets.load_texture("wood.png").unwrap(), wood);
    // A level that uses the pinned texture does not take it away when it goes.
    load(&mut w, &mut files, "kept.png");
    load(&mut w, &mut files, "stone.png");
    assert!(w.assets.uses_file(&dir.join("kept.png")));
    assert!(!w.assets.uses_file(&dir.join("wood.png")));
    let _ = std::fs::remove_dir_all(&dir);
}
