//! End to end: `spark report` is ONE headless run and ONE JSON document that is a superset of what `spark profile`,
//! `spark bench` and `spark inspect` print for the same run, the MCP tool `spark_report` answers with that same
//! document, and a game that fails at start reports the coded error `spark check` gives for it.
//!
//! The superset test never lists a field by hand: it walks every key path of the three real commands and looks for it in
//! the report, so a dropped or renamed field fails here instead of drifting.
//!
//! The runs draw every frame, so they need a GPU adapter: a missing one is a SKIP (and a failure under
//! `SPARK_REQUIRE_GPU_TESTS`, the desktop gate), the same policy as `crates/spark-render/src/tests.rs`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

fn temp_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-report-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    dir
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    spark_with(dir, args, &[])
}

/// The same, with environment overrides for the child: the drift test runs the sources both with and without the
/// opt-in per-pass timings, because the render member grows a passes array only in the second configuration.
fn spark_with(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let mut command = Command::new(SPARK);
    command.args(args).current_dir(dir);
    for (name, value) in env {
        command.env(name, value);
    }
    let out = command.output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// The one JSON object a command prints (`--json`), with the command's own text in the failure message.
fn document(stdout: &str, what: &str) -> Value {
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| panic!("{what} must print one JSON object ({e}):\n{stdout}"))
}

/// A tiny game: one sun, one cube the update moves, a camera looking at it.
fn write_game(dir: &Path) {
    std::fs::create_dir_all(dir).expect("create the game folder");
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
         \x20   box:translate(vec3(0.2 * dt, 0, 0))\n\
         end\n",
    )
    .expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Report\"\nspark = \"1.0\"\n").expect("write game.toml");
}

/// A 2D game with no 3D object at all: only `draw.rect` and `draw.text` every frame.
fn write_draw_game(dir: &Path) {
    std::fs::create_dir_all(dir).expect("create the game folder");
    std::fs::write(
        dir.join("main.luau"),
        "function start() end\n\
         function update(dt) end\n\
         function render()\n\
         \x20   draw.rect(0, 0, screen.width, screen.height, \"#123456\")\n\
         \x20   draw.text(\"HELLO\", screen.width / 2, screen.height / 2, { size = 32, align = \"center\" })\n\
         end\n",
    )
    .expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Draw\"\nspark = \"1.0\"\n").expect("write game.toml");
}

/// A game that fails in `start()`: `nil` has no field `x`, so nothing renders and the run stops.
fn write_broken_game(dir: &Path) {
    std::fs::create_dir_all(dir).expect("create the game folder");
    std::fs::write(dir.join("main.luau"), "function start() local t = nil; return t.x end\nfunction update(dt) end\n")
        .expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Broken\"\nspark = \"1.0\"\n").expect("write game.toml");
}

/// One headless device at a time: several in parallel have deadlocked the Windows driver
/// (see `crates/spark-render/src/tests.rs`). A test that never creates one releases it at once.
fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this machine has the headless adapter every report run needs. The gate must not lose a test, so a missing
/// adapter is a failure under `SPARK_REQUIRE_GPU_TESTS` and a printed SKIP otherwise.
fn gpu(dir: &Path) -> bool {
    let (code, _, stderr) = spark(dir, &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]);
    if code == 0 {
        return true;
    }
    assert!(
        std::env::var_os("SPARK_REQUIRE_GPU_TESTS").is_none(),
        "required GPU test unavailable: no adapter for a headless report run\n{stderr}"
    );
    eprintln!("SKIP (no GPU adapter): spark report draws every frame and needs a headless renderer\n{stderr}");
    false
}

/// The JSON kind of a value, spelled the way a drift report reads.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a bool",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// Every key path of `source` must exist in `target` with the same kind; an array also has to keep its length, and its
/// first element is compared the same way (one run of one game, so every element has one shape). Problems are collected
/// instead of asserted one by one, so one run names all the drift.
fn compare(source: &Value, target: &Value, path: &str, problems: &mut Vec<String>) {
    if kind(source) != kind(target) {
        problems.push(format!("{path}: {} in the source, {} in the report", kind(source), kind(target)));
        return;
    }
    if let Some(members) = source.as_object() {
        for (key, value) in members {
            let child = format!("{path}.{key}");
            match target.get(key) {
                Some(found) => compare(value, found, &child, problems),
                None => problems.push(format!("{child}: missing from the report")),
            }
        }
    } else if let Some(items) = source.as_array() {
        let found = target.as_array().map(Vec::as_slice).unwrap_or_default();
        if items.len() != found.len() {
            problems.push(format!("{path}: {} element(s) in the source, {} in the report", items.len(), found.len()));
        }
        if let (Some(want), Some(got)) = (items.first(), found.first()) {
            compare(want, got, &format!("{path}[0]"), problems);
        }
    }
}

#[test]
fn one_report_is_a_superset_of_profile_bench_and_inspect() {
    let dir = temp_dir();
    write_game(&dir);
    let _gpu = gpu_guard();
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    // Both configurations: with per-pass timings off the render member has no passes array, with them on it does,
    // and the report must mirror the sources in each (this is the configuration where a mirror gap would show).
    for (label, env) in [("timings off", &[][..]), ("timings on", &[("SPARK_PASS_TIMINGS", "1")][..])] {
        let (code, stdout, stderr) = spark_with(&dir, &["profile", ".", "--frames", "12", "--json"], env);
        assert_eq!(code, 0, "profile failed ({label}):\n{stdout}\n{stderr}");
        let profile = document(&stdout, "spark profile --json");
        let (code, stdout, stderr) = spark_with(&dir, &["bench", ".", "--frames", "12", "--size", "160x120", "--json"], env);
        assert_eq!(code, 0, "bench failed ({label}):\n{stdout}\n{stderr}");
        let bench = document(&stdout, "spark bench --json");
        let (code, stdout, stderr) = spark_with(&dir, &["inspect", ".", "--frames", "12", "--size", "160x120", "--json"], env);
        assert_eq!(code, 0, "inspect failed ({label}):\n{stdout}\n{stderr}");
        let inspect = document(&stdout, "spark inspect --json");
        let (code, stdout, stderr) = spark_with(&dir, &["report", ".", "--frames", "12", "--size", "160x120", "--json"], env);
        assert_eq!(code, 0, "report failed ({label}):\n{stdout}\n{stderr}");
        let report = document(&stdout, "spark report --json");

        // The three sources and where each must appear: the whole profile object, bench's own object, inspect's scene.
        let mut problems = Vec::new();
        compare(&profile, &report["profile"], "profile", &mut problems);
        compare(&bench["bench"], &report["bench"], "bench", &mut problems);
        compare(&inspect["scene"], &report["scene"], "scene", &mut problems);
        assert!(
            problems.is_empty(),
            "spark report ({label}) is missing {} key path(s) that profile + bench + inspect print:\n{}",
            problems.len(),
            problems.join("\n")
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_invocation_and_one_run_identity() {
    let dir = temp_dir();
    write_game(&dir);
    let _gpu = gpu_guard();
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let (code, stdout, stderr) = spark(&dir, &["report", ".", "--frames", "12", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "report failed:\n{stdout}\n{stderr}");
    let report = document(&stdout, "spark report --json");
    // One invocation is one run: every number in the document describes the same 12 frames.
    assert_eq!(report["run"]["runs"], 1, "report is one run, not two:\n{stdout}");
    assert_eq!(report["run"]["frames"], 12, "{stdout}");
    assert_eq!(report["run"]["requested_frames"], 12, "{stdout}");
    assert_eq!(report["profile"]["frames"], 12, "the profiler timed the same frames:\n{stdout}");
    assert_eq!(report["bench"]["total_frames"], 12, "the bench saw the same frames:\n{stdout}");
    assert_eq!(report["run"]["viewport"], json!([160, 120]), "{stdout}");
    assert_eq!(report["run"]["seed"], 0, "the default seed is 0:\n{stdout}");
    let (code, stdout, stderr) = spark(&dir, &["--version"]);
    assert_eq!(code, 0, "spark --version failed:\n{stdout}\n{stderr}");
    let version =
        stdout.trim().strip_prefix("spark ").unwrap_or_else(|| panic!("'spark --version' prints 'spark <version>', got:\n{stdout}"));
    assert_eq!(report["engine"]["version"], version, "the report names the engine that ran it:\n{stdout}");
    let profile = report["engine"]["profile"].as_str().unwrap_or_else(|| panic!("engine.profile is a string:\n{stdout}"));
    assert!(profile == "debug" || profile == "release", "engine.profile is \"debug\" or \"release\", got {profile:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mcp_returns_the_same_report() {
    let dir = temp_dir();
    write_game(&dir);
    let _gpu = gpu_guard();
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    // The CLI answer for the same arguments: it says which keys exist, so neither list is written down here.
    let (code, stdout, stderr) = spark(&dir, &["report", ".", "--frames", "3", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "report failed:\n{stdout}\n{stderr}");
    let cli = document(&stdout, "spark report --json");

    // One `spark mcp` process: list the catalogue, then call spark_report with the arguments it documents.
    let mut child = Command::new(SPARK)
        .arg("mcp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start spark mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin is piped");
        let requests = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call",
                   "params": {"name": "spark_report", "arguments": {"path": ".", "frames": 3, "size": "160x120"}}}),
        ];
        for request in requests {
            writeln!(stdin, "{request}").expect("write one request line");
        }
    }
    // Closing stdin still reads the last answer: the server joins its worker before it exits.
    child.stdin = None;
    let out = child.wait_with_output().expect("wait for spark mcp");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let errors = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "spark mcp exited with {:?}:\n{text}\n{errors}", out.status.code());
    let mut replies = BTreeMap::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let reply = document(line, "an MCP reply line");
        let id = reply.get("id").and_then(Value::as_u64).unwrap_or_else(|| panic!("every reply carries its id:\n{line}"));
        replies.insert(id, reply);
    }

    // tools/list: the tool is in the catalogue and declares the arguments it takes.
    let listed = replies.get(&2).unwrap_or_else(|| panic!("no reply to tools/list:\n{text}"));
    let tools =
        listed.pointer("/result/tools").and_then(Value::as_array).unwrap_or_else(|| panic!("tools/list names its tools:\n{listed}"));
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert!(names.contains(&"spark_report"), "spark_report is in the catalogue: {names:?}");
    let tool = tools.iter().find(|t| t["name"] == "spark_report").expect("the tool found by name");
    let schema =
        tool.get("inputSchema").filter(|s| s.is_object()).unwrap_or_else(|| panic!("spark_report declares its inputSchema:\n{tool}"));
    let properties =
        schema.get("properties").and_then(Value::as_object).unwrap_or_else(|| panic!("spark_report declares its arguments:\n{schema}"));
    assert!(properties.contains_key("path"), "spark_report takes the game path:\n{schema}");
    let required = schema["required"].as_array().unwrap_or_else(|| panic!("spark_report declares required arguments:\n{schema}"));
    assert!(required.iter().any(|r| r == "path"), "the game path is required:\n{schema}");

    // tools/call: one run of the game, answered as the CLI answers it.
    let called = replies.get(&3).unwrap_or_else(|| panic!("no reply to tools/call:\n{text}"));
    let result = called.get("result").unwrap_or_else(|| panic!("a tools/call reply has a result:\n{called}"));
    assert_eq!(result["isError"], false, "a call the server could run is not a tool error:\n{called}");
    let answer =
        result.pointer("/content/0/text").and_then(Value::as_str).unwrap_or_else(|| panic!("the call answers with text:\n{called}"));
    let answered = document(answer, "the spark_report text");
    assert!(answered.is_object(), "the spark_report text is a JSON object:\n{answer}");
    let structured = result
        .get("structuredContent")
        .filter(|s| s.is_object())
        .unwrap_or_else(|| panic!("the call also answers structuredContent:\n{called}"));
    let cli_object = cli.as_object().unwrap_or_else(|| panic!("spark report --json prints an object:\n{stdout}"));
    let answer_object = structured.as_object().expect("structuredContent is an object");
    assert_eq!(
        answer_object.keys().collect::<std::collections::BTreeSet<&String>>(),
        cli_object.keys().collect::<std::collections::BTreeSet<&String>>(),
        "spark_report returns the same top-level keys as spark report --json:\n{called}"
    );
    for member in ["profile", "bench", "scene", "render"] {
        assert!(structured.get(member).is_some(), "spark_report answers {member} too:\n{called}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_broken_game_reports_a_coded_error() {
    let dir = temp_dir();
    // A good game proves there is an adapter; the broken one never reaches a frame.
    let good = dir.join("good");
    write_game(&good);
    let _gpu = gpu_guard();
    if !gpu(&good) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let broken = dir.join("broken");
    write_broken_game(&broken);
    let (code, stdout, stderr) = spark(&broken, &["report", ".", "--json", "--frames", "3"]);
    assert_eq!(code, 1, "a game that fails at start is exit code 1, not a crash:\n{stdout}\n{stderr}");
    assert!(!stdout.contains("panicked"), "{stdout}");
    let report = document(&stdout, "spark report --json");
    assert_eq!(report["ok"], false, "{stdout}");
    let error =
        report.get("error").filter(|e| e.is_object()).unwrap_or_else(|| panic!("the failure is a coded error, not null:\n{stdout}"));
    let stated = error["code"].as_str().unwrap_or_else(|| panic!("error.code is a string:\n{stdout}"));
    assert!(stated.starts_with("SPK-"), "a stable SPK- code, got {stated:?}:\n{stdout}");
    let file = error["file"].as_str().unwrap_or_else(|| panic!("error.file names the script:\n{stdout}"));
    assert!(file.ends_with(".luau"), "error.file is the failing script, got {file:?}:\n{stdout}");
    assert!(error["line"].is_number(), "error.line points at the line:\n{stdout}");
    // The same script error has to carry the same code in spark check, or an agent cannot branch on it.
    let (code, stdout, stderr) = spark(&broken, &["check", ".", "--json"]);
    assert_eq!(code, 1, "check agrees the game is broken:\n{stdout}\n{stderr}");
    let checked = document(&stdout, "spark check --json");
    let errors = checked["errors"].as_array().unwrap_or_else(|| panic!("check lists its errors:\n{stdout}"));
    assert_eq!(errors.len(), 1, "the probe game has exactly one error:\n{stdout}");
    assert_eq!(error["code"], errors[0]["code"], "report and check must agree on the code:\n{stdout}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 2D-only game reports what its canvas drew in `spark bench`, `spark inspect` and `spark report`, while the 3D pass
/// counters stay 0: the same run must never look like a game that rendered nothing.
#[test]
fn a_2d_game_reports_its_canvas_draws() {
    let dir = temp_dir();
    write_draw_game(&dir);
    let _gpu = gpu_guard();
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    let (code, stdout, stderr) = spark(&dir, &["bench", ".", "--frames", "5", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "bench failed:\n{stdout}\n{stderr}");
    let bench = document(&stdout, "spark bench --json");
    assert_eq!(
        (bench["bench"]["draw_calls"].as_u64(), bench["bench"]["triangles"].as_u64()),
        (Some(0), Some(0)),
        "a 2D-only game has no 3D draws:\n{stdout}"
    );
    assert!(bench["bench"]["canvas_draw_calls"].as_u64().unwrap_or(0) > 0, "the canvas batches are counted:\n{stdout}");
    assert!(bench["bench"]["canvas_quads"].as_u64().unwrap_or(0) > 0, "the canvas quads are counted:\n{stdout}");

    let (code, stdout, stderr) = spark(&dir, &["inspect", ".", "--frames", "5", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "inspect failed:\n{stdout}\n{stderr}");
    let inspect = document(&stdout, "spark inspect --json");
    assert!(
        inspect["scene"]["render"]["canvas_draw_calls"].as_u64().unwrap_or(0) > 0,
        "scene.render carries the canvas batches:\n{stdout}"
    );
    assert!(inspect["scene"]["render"]["canvas_quads"].as_u64().unwrap_or(0) > 0, "scene.render carries the quads:\n{stdout}");

    let (code, stdout, stderr) = spark(&dir, &["report", ".", "--frames", "5", "--size", "160x120", "--json"]);
    assert_eq!(code, 0, "report failed:\n{stdout}\n{stderr}");
    let report = document(&stdout, "spark report --json");
    for member in ["bench", "render"] {
        assert!(report[member]["canvas_draw_calls"].as_u64().unwrap_or(0) > 0, "report.{member} carries the canvas batches:\n{stdout}");
        assert!(report[member]["canvas_quads"].as_u64().unwrap_or(0) > 0, "report.{member} carries the quads:\n{stdout}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
