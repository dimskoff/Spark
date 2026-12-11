//! `save.migrate`: old saves are upgraded step by step, all or nothing, and a save from a newer game is never written over.

use std::path::{Path, PathBuf};

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("spark-save-migration-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs `script` with `save` as the save file for a few frames; returns the game's error, if any.
fn run(d: &Path, save: &Path, script: &str) -> Option<String> {
    std::fs::write(d.join("main.luau"), script).unwrap();
    let mut game = ScriptGame::new(d.join("main.luau")).hot_reload(false).save_path(Some(save.to_path_buf()));
    let mut world = World::new();
    game.start(&mut world);
    for _ in 0..3 {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
    }
    game.error().map(str::to_string)
}

fn read(save: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(save).unwrap()).unwrap()
}

#[test]
fn an_old_save_is_upgraded_once_and_a_failed_step_changes_nothing() {
    let d = dir("upgrade");
    let save = d.join("save.json");
    std::fs::write(&save, r#"{ "gold": 5 }"#).unwrap();
    let script = r#"
function start()
    assert(save.version() == 0, "a save that never migrated is version 0")
    -- a failing step leaves the data and its version as they were
    local ok, err = pcall(save.migrate, 2, { [1] = function(d) d.coins = d.gold end, [2] = function() error("boom") end })
    assert(not ok and string.find(tostring(err), "step to version 2 failed", 1, true), tostring(err))
    assert(save.version() == 0 and save.get("coins") == nil and save.get("gold") == 5, "nothing changed")
    -- a missing step is named
    local ok2, err2 = pcall(save.migrate, 2, { [1] = function() end })
    assert(not ok2 and string.find(tostring(err2), "no step for version 2", 1, true), tostring(err2))

    local runs = 0
    local steps = {
        [1] = function(d) runs += 1; d.coins = d.gold; d.gold = nil end,
        [2] = function(d) runs += 1; return { coins = d.coins, settings = { volume = 1 } } end,
    }
    assert(save.migrate(2, steps) == 2)
    assert(save.migrate(2, steps) == 2 and runs == 2, "an up-to-date save runs no step")
    assert(save.version() == 2 and save.get("coins") == 5 and save.get("gold") == nil)
    assert(save.get("settings").volume == 1)
    for _, k in save.keys() do
        assert(k ~= "$version", "the version is not a game key")
    end
    assert(not pcall(save.set, "$version", 9), "the version cannot be set by hand")
    save.clear()
    assert(save.version() == 2, "clear keeps the version")
    save.set("coins", 7)
    save.flush()
end
"#;
    assert_eq!(run(&d, &save, script), None);
    let json = read(&save);
    assert_eq!(json["$version"], 2);
    assert_eq!(json["coins"], 7);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_save_from_a_newer_game_is_never_written_over() {
    let d = dir("newer");
    let save = d.join("save.json");
    let original = r#"{ "$version": 9, "coins": 100 }"#;
    std::fs::write(&save, original).unwrap();
    let script = r#"
function start()
    local ok, err = pcall(save.migrate, 2, {})
    assert(not ok and string.find(tostring(err), "newer than this game's 2", 1, true), tostring(err))
    save.set("coins", 0)
    assert(not pcall(save.flush), "writing over a newer save is an error")
end
"#;
    assert_eq!(run(&d, &save, script), None);
    assert_eq!(std::fs::read_to_string(&save).unwrap(), original, "the newer save is untouched");
    let _ = std::fs::remove_dir_all(&d);
}
