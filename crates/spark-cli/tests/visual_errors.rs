//! End to end: a game that fails at start is a coded problem (`SPK-1100`, file, line) for every visual command, not the
//! engine's log or the CLI help. An object script that fails keeps the scene and is listed with its object and node.
//!
//! The runs create a headless renderer: a missing adapter is a SKIP (and a failure under `SPARK_REQUIRE_GPU_TESTS`),
//! the same policy as `crates/spark-cli/tests/report.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

fn temp_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-visual-errors-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    dir
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(SPARK).args(args).current_dir(dir).output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn document(stdout: &str, what: &str) -> Value {
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("{what} must print one JSON object ({e}):\n{stdout}"))
}

fn game(dir: &Path, files: &[(&str, &str)]) {
    for (rel, text) in files {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create the game folder");
        }
        std::fs::write(path, text).expect("write the game file");
    }
}

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this machine has the headless adapter the visual commands need.
fn gpu(dir: &Path) -> bool {
    let (code, _, stderr) = spark(dir, &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]);
    if code == 0 {
        return true;
    }
    assert!(
        std::env::var_os("SPARK_REQUIRE_GPU_TESTS").is_none(),
        "required GPU test unavailable: no adapter for a headless visual run\n{stderr}"
    );
    eprintln!("SKIP (no GPU adapter): the visual commands draw every frame and need a headless renderer\n{stderr}");
    false
}

const HEALTHY: &str = "function start()\n    spawn(Mesh.cube(), Material.color(\"red\"), { name = \"Box\" })\n    camera.position = vec3(0, 1, 4)\n    camera:look_at(vec3(0, 0, 0))\nend\n";

/// One syntax error: `spark check` and `spark report` call it SPK-1100 at main.luau:2.
const BROKEN: &str = "function start()\n    lcoal x = 1\nend\n";

#[test]
fn a_startup_syntax_error_is_coded_for_every_visual_command() {
    let dir = temp_dir();
    let healthy = dir.join("healthy");
    game(&healthy, &[("main.luau", HEALTHY), ("game.toml", "title = \"Healthy\"\n")]);
    let _gpu = gpu_guard();
    if !gpu(&healthy) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let broken = dir.join("broken");
    game(&broken, &[("main.luau", BROKEN), ("game.toml", "title = \"Broken\"\n")]);
    let runs: &[(&str, &[&str])] = &[
        ("inspect", &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]),
        ("diagnose", &["diagnose", ".", "--frames", "1", "--size", "160x120", "--json"]),
        ("screenshot", &["screenshot", ".", "--frames", "1", "--size", "160x120", "--out", "shot.png", "--json"]),
        ("bench", &["bench", ".", "--frames", "1", "--size", "160x120", "--json"]),
    ];
    for (command, args) in runs {
        let (code, stdout, stderr) = spark(&broken, args);
        assert_eq!(code, 1, "{command} fails the run:\n{stdout}\n{stderr}");
        assert!(!stdout.contains("usage: spark"), "{command} dumps the help instead of a coded error:\n{stdout}");
        let report = document(&stdout, command);
        assert_eq!(report["ok"], false, "{command}:\n{stdout}");
        assert_eq!(report["code"], "SPK-1100", "{command} agrees with spark check:\n{stdout}");
        let error =
            report.get("error").and_then(Value::as_object).unwrap_or_else(|| panic!("{command} carries an error object:\n{stdout}"));
        assert_eq!(error["code"], "SPK-1100", "{command}:\n{stdout}");
        let file = error.get("file").and_then(Value::as_str).unwrap_or_else(|| panic!("{command} names the file:\n{stdout}"));
        assert!(file.ends_with("main.luau"), "{command}: {file}\n{stdout}");
        assert_eq!(error["line"], 2, "{command} points at the line:\n{stdout}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_object_script_failure_keeps_the_scene_and_names_the_object() {
    let dir = temp_dir();
    let healthy = dir.join("healthy");
    game(&healthy, &[("main.luau", HEALTHY), ("game.toml", "title = \"Healthy\"\n")]);
    let _gpu = gpu_guard();
    if !gpu(&healthy) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let broken = dir.join("broken");
    game(
        &broken,
        &[
            (
                "main.luau",
                "function start()\n    local hero = spawn(Mesh.cube(1), Material.color(\"red\"), { name = \"Hero\", position = vec3(0, 1, 0) })\n    hero:attach_script(\"src/bad.luau\")\n    camera.position = vec3(0, 1, 4)\n    camera:look_at(vec3(0, 0, 0))\nend\n",
            ),
            ("src/bad.luau", "local Bad = {}\nfunction Bad:update(dt)\n    error(\"bad script\")\nend\nreturn Bad\n"),
            ("game.toml", "title = \"Broken\"\n"),
        ],
    );

    // inspect still gives the scene, plus the object failures shaped like spark map.
    let (code, stdout, stderr) = spark(&broken, &["inspect", ".", "--frames", "3", "--size", "160x120", "--json"]);
    assert_eq!(code, 1, "a failed object script fails the run:\n{stdout}\n{stderr}");
    let report = document(&stdout, "spark inspect --json");
    assert_eq!(report["ok"], false, "{stdout}");
    assert!(report["scene"]["objects"].as_array().is_some_and(|o| !o.is_empty()), "the scene dump is kept:\n{stdout}");
    let errors = report["errors"].as_array().unwrap_or_else(|| panic!("inspect lists the failed scripts:\n{stdout}"));
    let first = errors.first().unwrap_or_else(|| panic!("one script failed:\n{stdout}"));
    assert_eq!(first["code"], "SPK-1000", "{stdout}");
    assert_eq!(first["object"], "Hero", "{stdout}");
    assert!(first["node"].as_str().is_some_and(|n| !n.is_empty()), "the node id names the object:\n{stdout}");
    assert!(first["message"].as_str().is_some_and(|m| m.contains("bad script")), "{stdout}");

    // The plain diagnosis names the script error too.
    let (code, stdout, stderr) = spark(&broken, &["diagnose", ".", "--frames", "3", "--size", "160x120", "--json"]);
    assert_eq!(code, 1, "diagnose reports the script error:\n{stdout}\n{stderr}");
    let diagnosis = document(&stdout, "spark diagnose --json");
    assert_eq!(diagnosis["ok"], false, "{stdout}");
    assert!(
        diagnosis["issues"].as_array().is_some_and(|i| i.iter().any(|i| i["object"] == "Hero" && i["severity"] == "error")),
        "the object failure is an issue:\n{stdout}"
    );

    // --why blames the script, with the file and the next command.
    let (code, stdout, stderr) =
        spark(&broken, &["diagnose", ".", "--why", "--object", "Hero", "--frames", "3", "--size", "160x120", "--json"]);
    assert_eq!(code, 1, "--why explains a broken object:\n{stdout}\n{stderr}");
    let why = document(&stdout, "spark diagnose --why --json");
    assert_eq!(why["why"]["ok"], false, "{stdout}");
    assert_eq!(why["why"]["cause"], "script", "{stdout}");
    let script = why["why"]["systems"]
        .as_array()
        .and_then(|s| s.iter().find(|s| s["system"] == "script"))
        .unwrap_or_else(|| panic!("the script system is in the report:\n{stdout}"));
    assert_eq!(script["code"], "SPK-SCRIPT-ERROR", "{stdout}");
    assert!(script["problem"].as_str().is_some_and(|p| p.contains("src/bad.luau")), "{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_without_main_luau_uses_the_map_code() {
    let dir = temp_dir();
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).expect("create the empty folder");
    for command in ["inspect", "diagnose", "screenshot", "bench"] {
        let (code, stdout, stderr) = spark(&empty, &[command, ".", "--json"]);
        assert_eq!(code, 2, "{command}: a folder that is not a game is bad usage:\n{stdout}\n{stderr}");
        assert!(!stdout.contains("usage: spark"), "{command} dumps the help:\n{stdout}");
        let report = document(&stdout, command);
        assert_eq!(report["code"], "SPK-1403", "{command} agrees with spark map:\n{stdout}");
        let error =
            report.get("error").and_then(Value::as_object).unwrap_or_else(|| panic!("{command} carries an error object:\n{stdout}"));
        assert_eq!(error["file"], "main.luau", "{command}:\n{stdout}");
        assert!(error["line"].is_null(), "{command} has no line:\n{stdout}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
