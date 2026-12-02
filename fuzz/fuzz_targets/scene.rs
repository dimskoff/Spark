#![no_main]

use libfuzzer_sys::fuzz_target;
use spark_core::World;
use spark_scene::{FsLoader, load_scene, migrate_text, parse};

// Any text must give Ok or Err, and a scene that cannot be loaded must leave the world as it was.
fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else { return };
    let _ = migrate_text(text);
    let Ok(file) = parse(text) else { return };
    let mut w = World::new();
    let keep = w.spawn_empty();
    if load_scene(&mut w, &file.file, &mut FsLoader::new("/nonexistent", true), true).is_err() {
        assert!(w.scene.len() == 1 && w.scene.contains(keep));
    }
});
