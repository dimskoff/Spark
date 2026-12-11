//! End to end: `spark replay record` writes a file, `spark replay verify` reproduces it, and the negative cases
//! (a mutated input event, a malformed or old file) fail cleanly. Needs a GPU adapter for the record/verify part:
//! the headless run renders the frame it hashes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

fn temp_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-replay-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    dir
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(SPARK).args(args).current_dir(dir).output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// A game whose state depends on one recorded key press, so a mutated event must change the state hash.
fn write_game(dir: &Path) {
    std::fs::write(
        dir.join("main.luau"),
        "local box\n\
         function start()\n\
         \x20   sun(vec3(-0.4, -1, -0.3), \"white\", 1.2)\n\
         \x20   box = spawn(Mesh.cube(), \"orange\", { position = vec3(0, 0.5, 0) })\n\
         \x20   camera.position = vec3(0, 1.5, 4)\n\
         \x20   camera:look_at(vec3(0, 0.5, 0))\n\
         end\n\
         function update(dt)\n\
         \x20   if input.down(\"space\") then box:translate(vec3(0, 2 * dt, 0)) end\n\
         end\n",
    )
    .expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Replay\"\nspark = \"1.0\"\n").expect("write game.toml");
    std::fs::write(dir.join("jump.input"), "3 key down space\n8 key up space\n").expect("write the input script");
}

fn gpu(dir: &Path) -> bool {
    let (code, _, stderr) = spark(dir, &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]);
    if code != 0 {
        eprintln!("SKIP (no GPU adapter): the replay end-to-end needs a headless renderer\n{stderr}");
        return false;
    }
    true
}

#[test]
fn record_then_verify_reproduces_the_state_hash_and_a_mutated_event_breaks_it() {
    let dir = temp_dir();
    write_game(&dir);
    if !gpu(&dir) {
        return;
    }
    let (code, stdout, stderr) = spark(
        &dir,
        &[
            "replay",
            "record",
            ".",
            "--out",
            "replay.json",
            "--frames",
            "20",
            "--size",
            "160x120",
            "--seed",
            "3",
            "--input",
            "jump.input",
            "--json",
        ],
    );
    assert_eq!(code, 0, "record failed:\n{stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("record prints one JSON object");
    assert_eq!(report["ok"], true, "{stdout}");
    let state = report["replay"]["expect"]["state_hash"].as_str().expect("a state hash").to_string();
    let image = report["replay"]["expect"]["screenshot"]["sha256"].as_str().expect("an image hash").to_string();
    assert!(state.starts_with("sha256:") && state.len() == 71, "{state}");
    assert_eq!(report["replay"]["run"]["input"].as_array().map(Vec::len), Some(2), "{stdout}");

    // (a) the replay reproduces both hashes.
    let (code, stdout, stderr) = spark(&dir, &["replay", "verify", "replay.json", "--json"]);
    assert_eq!(code, 0, "verify failed:\n{stdout}\n{stderr}");
    let verified: serde_json::Value = serde_json::from_str(stdout.trim()).expect("verify prints one JSON object");
    assert_eq!(verified["observed"]["state_hash"], verified["expected"]["state_hash"], "{stdout}");
    assert_eq!(verified["observed"]["screenshot"], verified["expected"]["screenshot"], "{stdout}");
    assert_eq!(verified["image"], "identical", "{stdout}");
    assert_eq!(verified["observed"]["state_hash"], state.as_str());
    assert_eq!(verified["observed"]["screenshot"], image.as_str());

    // A second record of the same run writes the same file: the artifact itself is reproducible.
    let (code, _, stderr) = spark(
        &dir,
        &["replay", "record", ".", "--out", "again.json", "--frames", "20", "--size", "160x120", "--seed", "3", "--input", "jump.input"],
    );
    assert_eq!(code, 0, "the second record failed:\n{stderr}");
    assert_eq!(
        std::fs::read_to_string(dir.join("replay.json")).unwrap(),
        std::fs::read_to_string(dir.join("again.json")).unwrap(),
        "recording the same run twice must write the same bytes"
    );

    // (b) one mutated input event means a different run, so the state hash differs.
    let mut replay: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("replay.json")).unwrap()).unwrap();
    assert_eq!(replay["run"]["input"][0]["down"], true);
    replay["run"]["input"][0]["down"] = serde_json::json!(false);
    std::fs::write(dir.join("mutated.json"), serde_json::to_string_pretty(&replay).unwrap()).unwrap();
    let (code, stdout, stderr) = spark(&dir, &["replay", "verify", "mutated.json", "--json"]);
    assert_eq!(code, 1, "a mutated input event must not verify:\n{stdout}\n{stderr}");
    let mutated: serde_json::Value = serde_json::from_str(stdout.trim()).expect("verify prints JSON on failure too");
    assert_eq!(mutated["ok"], false, "{stdout}");
    assert_ne!(mutated["observed"]["state_hash"], state.as_str(), "one changed event must change the recorded run");
    let differences = mutated["differences"].as_array().expect("differences");
    assert!(differences.iter().any(|d| d.as_str().is_some_and(|d| d.starts_with("state: expected"))), "{stdout}");
    assert!(!stdout.contains("panicked"), "{stdout}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_malformed_or_old_replay_file_is_a_clean_coded_error() {
    let dir = temp_dir();
    write_game(&dir);
    std::fs::write(dir.join("broken.json"), "{\"schema\": \"spark.replay\", \"version\": 99}").expect("write");
    let (code, stdout, stderr) = spark(&dir, &["replay", "verify", "broken.json", "--json"]);
    assert_eq!(code, 2, "an unsupported version is a usage error, not a crash:\n{stdout}\n{stderr}");
    let report: serde_json::Value = serde_json::from_str(stdout.trim()).expect("a JSON error");
    assert_eq!(report["code"], "unsupported_version", "{stdout}");
    assert_eq!(report["ok"], false);

    // A replay recorded by another engine build says so instead of reporting a mysterious state difference.
    let other = serde_json::json!({
        "schema": "spark.replay", "version": 1,
        "engine": { "version": "0.9.0", "commit": null },
        "run": { "game": { "path": ".", "absolute": null }, "seed": 0, "frames": 1,
                 "viewport": [160, 120], "fixed_dt": 0.016666668, "input": [] },
        "expect": { "frames": 1, "state_hash": "sha256:00", "screenshot": null },
    });
    std::fs::write(dir.join("other-build.json"), serde_json::to_string(&other).unwrap()).unwrap();
    let (code, stdout, _) = spark(&dir, &["replay", "verify", "other-build.json", "--json"]);
    assert_eq!(code, 1, "a replay from another build fails instead of guessing:\n{stdout}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap()["code"], "engine_version_mismatch", "{stdout}");

    std::fs::write(dir.join("wrong.json"), "not a replay").expect("write");
    let (code, stdout, _) = spark(&dir, &["replay", "verify", "wrong.json", "--json"]);
    assert_eq!(code, 2, "{stdout}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap()["code"], "not_a_replay", "{stdout}");

    let (code, stdout, stderr) = spark(&dir, &["replay", "verify", "missing.json", "--json"]);
    assert_eq!(code, 2, "{stdout}\n{stderr}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap()["code"], "not_a_replay", "{stdout}");

    // An artifact that names a game which is not there is a coded error too, not a panic.
    let replay: serde_json::Value = serde_json::json!({
        "schema": "spark.replay", "version": 1,
        "engine": { "version": "1.0.0", "commit": null },
        "run": { "game": { "path": "no-such-game", "absolute": null }, "seed": 0, "frames": 1,
                 "viewport": [160, 120], "fixed_dt": 0.016666668, "input": [] },
        "expect": { "frames": 1, "state_hash": "sha256:00", "screenshot": null },
    });
    std::fs::write(dir.join("moved.json"), serde_json::to_string(&replay).unwrap()).unwrap();
    let (code, stdout, _) = spark(&dir, &["replay", "verify", "moved.json", "--json"]);
    assert_eq!(code, 2, "{stdout}");
    assert_eq!(serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap()["code"], "replay_game_missing", "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}
