//! End to end for RND-TIMETRAVEL: the runner keeps a bounded snapshot ring and saves one (`--snapshot-ring` /
//! `--snapshot-out`), and `spark state-diff --restore FILE` restores it and prints the canonical state hash. A
//! restore always runs the game the snapshot belongs to (`--game DIR`, default the current folder) and must give the
//! hash of the dumped state; a corrupt file and one from another engine version are coded errors (SPK-1405 /
//! SPK-1404), never a panic.
//!
//! A snapshot holds the simulation state: the scene, the clock, physics and the widgets. The `resources.*` lines of
//! the state hash describe the run that loaded the assets, which is why the restore starts the game instead of
//! restoring into an empty `World` - an empty world would report no meshes and hash differently for every game that
//! loads a mesh. The headless runner renders the frame it dumps, so this needs a GPU adapter (same skip as
//! tests/replay.rs).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

fn temp_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-snapshot-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    dir
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(SPARK).args(args).current_dir(dir).output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// A game whose state changes every frame without input, so the dump of frame 3 is not the state of frame 0: a
/// restore that lost the simulation would hash differently.
fn write_game(dir: &Path) {
    std::fs::write(
        dir.join("main.luau"),
        "local box
         function start()
             sun(vec3(-0.4, -1, -0.3), \"white\", 1.2)
             box = spawn(Mesh.cube(), \"orange\", { position = vec3(0, 0.5, 0) })
             camera.position = vec3(0, 1.5, 4)
             camera:look_at(vec3(0, 0.5, 0))
         end
         function update(dt)
             box:translate(vec3(1.5 * dt, 0, 0))
         end
",
    )
    .expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Snapshot\"\nspark = \"1.0\"\n").expect("write game.toml");
}

fn gpu(dir: &Path) -> bool {
    let (code, _, stderr) = spark(dir, &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]);
    if code != 0 {
        eprintln!("SKIP (no GPU adapter): the snapshot end-to-end needs a headless renderer\n{stderr}");
        return false;
    }
    true
}

fn json(stdout: &str) -> serde_json::Value {
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("expected one JSON object, got {e}:\n{stdout}"))
}

#[test]
fn a_snapshot_restores_to_the_state_hash_of_the_dump() {
    let dir = temp_dir();
    write_game(&dir);
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    // (a) + (b) three deterministic frames: dump the state, and keep the last two frames as snapshots.
    let (code, _, stderr) = spark(
        &dir,
        &[
            "--headless",
            "--mute",
            "--frames",
            "3",
            "--size",
            "160x120",
            "--dump-scene-json",
            "dump.json",
            "--snapshot-ring",
            "2",
            "--snapshot-out",
            "snap.bin",
        ],
    );
    assert_eq!(code, 0, "the run failed:\n{stderr}");
    assert!(dir.join("dump.json").is_file(), "the runner wrote no scene dump:\n{stderr}");
    assert!(dir.join("snap.bin").is_file(), "the runner saved no snapshot:\n{stderr}");
    assert!(stderr.contains("snapshot saved: "), "the snapshot save is not logged:\n{stderr}");

    // (c) the ring reported what it held: the last two of three frames, oldest first.
    assert!(stderr.contains("snapshot ring: "), "the ring is not reported:\n{stderr}");
    assert!(stderr.contains("2/2 snapshots"), "the ring kept two snapshots:\n{stderr}");
    assert!(stderr.contains("frames [2, 3]"), "the ring holds the last two frames:\n{stderr}");

    // The canonical hash of that state. `spark replay record` hashes the scene dump of the very same frames with
    // `replay::state_hash`, the definition of the hash the CLI prints.
    let (code, stdout, stderr) =
        spark(&dir, &["replay", "record", ".", "--out", "replay.json", "--frames", "3", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "the reference run failed:\n{stdout}\n{stderr}");
    let dump_hash = json(&stdout)["replay"]["expect"]["state_hash"].as_str().expect("a state hash").to_string();
    assert!(dump_hash.starts_with("sha256:"), "{dump_hash}");

    // (d) a fresh headless run of the game, restored from the snapshot, is the dumped state.
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "snap.bin", "--game", ".", "--expect", &dump_hash, "--json"]);
    assert_eq!(code, 0, "the fresh restored run differs from the dump:\n{stdout}\n{stderr}");
    let fresh = json(&stdout);
    assert_eq!(fresh["ok"], true, "{stdout}");
    assert_eq!(fresh["state_hash"], dump_hash.as_str(), "{stdout}");
    assert_eq!(fresh["game"], ".", "{stdout}");
    assert_eq!(fresh["snapshot"]["frame"], 3, "{stdout}");
    assert!(fresh["snapshot"]["objects"].as_u64().unwrap_or(0) > 0, "{stdout}");
    assert!(fresh["snapshot"]["bytes"].as_u64().unwrap_or(0) > 0, "{stdout}");
    assert_eq!(fresh["snapshot"]["engine_version"], engine_version(), "{stdout}");

    // (e) without --game the current folder is the game: the same restore prints the same hash, exit 0.
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "snap.bin", "--json"]);
    assert_eq!(code, 0, "the restore without --game failed:\n{stdout}\n{stderr}");
    let implicit = json(&stdout);
    assert_eq!(implicit["state_hash"], dump_hash.as_str(), "{stdout}");
    assert_eq!(implicit["game"], ".", "{stdout}");
    // The hash belongs to the run, not to the file: the same snapshot in a folder that is no game is a usage error,
    // so --game cannot quietly hash an empty world and call that a restore.
    std::fs::create_dir_all(dir.join("empty")).expect("make an empty folder");
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "snap.bin", "--game", "empty"]);
    assert_eq!(code, 2, "a folder that is not a game is a usage error:\n{stdout}\n{stderr}");
    assert!(stderr.contains("no main.luau"), "the error does not name main.luau:\n{stderr}");

    // The text form prints the same hash and says the run matches; a wrong expectation is exit 1 and says so.
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "snap.bin", "--expect", &dump_hash]);
    assert_eq!(code, 0, "{stdout}\n{stderr}");
    assert!(stdout.contains(&dump_hash), "the hash is not printed:\n{stdout}");
    assert!(stdout.contains("frame 3"), "the frame is not printed:\n{stdout}");
    let (code, stdout, _) = spark(&dir, &["state-diff", "--restore", "snap.bin", "--expect", "sha256:00"]);
    assert_eq!(code, 1, "a wrong --expect must be exit 1:\n{stdout}");
    assert!(stdout.contains("state: expected sha256:00"), "{stdout}");

    // (f) garbage is a coded error (SPK-1405), in JSON and in text, never a panic.
    std::fs::write(dir.join("garbage.bin"), b"garbage").expect("write the garbage snapshot");
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "garbage.bin", "--json"]);
    assert_eq!(code, 2, "a corrupt snapshot is a usage error, not a crash:\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout)["error"]["code"], "SPK-1405", "{stdout}");
    assert!(!stdout.contains("panicked") && !stderr.contains("panicked"), "{stdout}\n{stderr}");
    let (code, _, stderr) = spark(&dir, &["state-diff", "--restore", "garbage.bin"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("SPK-1405"), "{stderr}");

    // (g) a file written by another engine version is a coded error (SPK-1404): the version u32 follows the magic.
    let mut bytes = std::fs::read(dir.join("snap.bin")).expect("read the snapshot");
    let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) + 1;
    bytes[8..12].copy_from_slice(&version.to_le_bytes());
    std::fs::write(dir.join("future.bin"), &bytes).expect("write the future snapshot");
    let (code, stdout, stderr) = spark(&dir, &["state-diff", "--restore", "future.bin", "--json"]);
    assert_eq!(code, 2, "a snapshot from another build is a usage error, not a crash:\n{stdout}\n{stderr}");
    assert_eq!(json(&stdout)["error"]["code"], "SPK-1404", "{stdout}");
    assert!(!stdout.contains("panicked") && !stderr.contains("panicked"), "{stdout}\n{stderr}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// The engine version the snapshot reports: the same build wrote it (this test runs one binary).
fn engine_version() -> String {
    let out = Command::new(SPARK).arg("--version").output().expect("run spark --version");
    String::from_utf8_lossy(&out.stdout).trim().trim_start_matches("spark ").to_string()
}
