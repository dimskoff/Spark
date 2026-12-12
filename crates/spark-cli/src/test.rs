//! `spark test path/to/game [NAME...] [--update] [--json] [--max-time S]`: scenario tests.
//!
//! Every `tests/**/*.luau` file is one test. For each, the game starts fresh (headless, physics on,
//! no audio / GPU / save file, fixed 1/60 s steps) and the test file runs as a task next to it with
//! the `test` global: it presses keys, waits, checks state and takes snapshots of the world.
//!
//! A test fails on a failed check, on ANY script error of the game, on timeout, or when a
//! snapshot differs from `tests/snapshots/<test>.<name>.snap` (shown as a diff). New snapshots are
//! written on the first run; `--update` rewrites changed ones (after an intended change). Under CI (`--ci`, or the `CI`
//! variable that CI services set) a missing snapshot fails instead: one that was forgotten or renamed must not pass.
//!
//! A multiplayer test (`-- players: N` at the top of the test file) also sets the link of its in-process
//! network there: `-- latency: 100` (one-way delay in milliseconds, 0..=5000) and `-- loss: 0.05` (share of
//! unreliable packets lost, 0..=1). That network runs on a virtual clock stepped once per frame, so the delay is
//! whole frames (100 ms = 6 frames at 60 Hz) and the same test run delivers on the same frame every time.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use engine::script::testing::{self, FAIL_PREFIX};
use engine::script::{ScriptGame, TaskStatus};
use engine::{Game, World, run_frame};

use crate::check::{Problem, manifest_problem, object_failure, parse_error};
use crate::manifest::Manifest;

const USAGE: &str = "usage: spark test path/to/game [NAME...] [--update] [--ci] [--json] [--max-time SECONDS] [--seed N]   (--seed: math.random seed, default 0; --ci: a missing snapshot fails, also when the CI variable is set)";
const DT: f32 = 1.0 / 60.0;
const SNAP_DIR: &str = "snapshots";

#[derive(Debug)]
pub struct TestResult {
    /// `tests/bridge.luau`
    pub name: String,
    pub ok: bool,
    pub error: Option<Problem>,
    /// Last `test.step(...)` when it failed.
    pub step: Option<String>,
    /// Snapshot diffs: `(snapshot name, lines)`.
    pub diffs: Vec<(String, Vec<String>)>,
    /// Snapshots written for the first time / updated.
    pub written: Vec<String>,
    /// Snapshots that have no file (under CI, where they are not written).
    pub missing: Vec<String>,
    pub game_seconds: f32,
    pub real_seconds: f32,
}

pub struct Options {
    pub filters: Vec<String>,
    pub update: bool,
    pub max_time: f32,
    /// `math.random` seed (default 0: tests are reproducible).
    pub seed: Option<u64>,
    /// A missing snapshot fails instead of being written (`--ci` or the `CI` variable).
    pub ci: bool,
}

/// CI services (GitHub Actions, GitLab, ...) set `CI`; `CI=false` or `0` turns it off.
fn ci_from_env() -> bool {
    std::env::var("CI").is_ok_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false"))
}

/// Before the game is selected, an existing folder is a path. After it, a filter like `duel`
/// must not depend on whether the caller happens to have a directory named `duel`.
fn looks_like_game_path(a: &str, looking_for_game: bool) -> bool {
    let p = Path::new(a);
    p.is_absolute()
        || a == "."
        || a == ".."
        || a.starts_with("./")
        || a.starts_with("../")
        || a.starts_with(".\\")
        || a.starts_with("..\\")
        || a.ends_with('/')
        || a.ends_with('\\')
        || (looking_for_game && p.is_dir())
}

pub fn run(args: &[String]) -> i32 {
    let mut game: Option<PathBuf> = None;
    let mut opts = Options { filters: Vec::new(), update: false, max_time: 300.0, seed: None, ci: ci_from_env() };
    let json = args.iter().any(|a| a == "--json");
    // Usage errors: one JSON object on stdout with --json (the contract of util.rs), the text on stderr always.
    let usage = |msg: String| -> i32 {
        if json {
            crate::util::print_json(&crate::util::json_error("test", &msg));
        }
        eprintln!("spark test: {msg}\n{USAGE}");
        crate::util::EXIT_USAGE
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => {}
            "--update" | "-u" => opts.update = true,
            "--ci" => opts.ci = true,
            "--max-time" => match it.next().and_then(|n| n.parse().ok()) {
                Some(n) => opts.max_time = n,
                None => return usage("--max-time needs unscaled seconds, e.g. --max-time 600".into()),
            },
            "--seed" => match it.next().and_then(|n| n.parse().ok()) {
                Some(n) => opts.seed = Some(n),
                None => return usage("--seed needs a whole number, e.g. --seed 42".into()),
            },
            "--help" | "-h" => {
                println!("{USAGE}\n\n{HELP}");
                return 0;
            }
            _ if a.starts_with("--") => return usage(format!("unexpected argument '{a}'")),
            _ if game.is_none() && Path::new(a).join("main.luau").is_file() => game = Some(PathBuf::from(a)),
            // A filter is part of a path relative to the game; this is a game folder that does not exist (a typo), not a
            // filter that silently selects tests of the game in the current folder.
            _ if looks_like_game_path(a, game.is_none()) => return usage(format!("'{a}' is not a game folder (no main.luau there)")),
            _ => opts.filters.push(a.clone()),
        }
    }
    let game = game.unwrap_or_else(|| PathBuf::from("."));
    let Some(dir) = game.canonicalize().ok().filter(|d| d.join("main.luau").is_file()) else {
        return usage(format!("no main.luau in '{}'", game.display()));
    };
    let files = test_files(&dir);
    if files.is_empty() {
        return usage(format!("no tests in {} (create tests/<name>.luau)\n\n{HELP}", dir.join("tests").display()));
    }
    if let Err(e) = unique_test_stems(&dir, &files) {
        return usage(e);
    }
    let selected: Vec<PathBuf> =
        files.into_iter().filter(|f| opts.filters.is_empty() || opts.filters.iter().any(|q| rel(&dir, f).contains(q.as_str()))).collect();
    if selected.is_empty() {
        return usage(format!("no test matches {:?}", opts.filters));
    }
    let results: Vec<TestResult> = selected.iter().map(|f| run_test(&dir, f, &opts)).collect();
    let failed = results.iter().filter(|r| !r.ok).count();
    if json {
        println!("{}", to_json(&results));
    } else {
        for r in &results {
            print_result(r);
        }
        println!("spark test: {} passed, {failed} failed", results.len() - failed);
    }
    if failed == 0 { 0 } else { 1 }
}

const HELP: &str = "\
A test is a .luau file in tests/. It runs next to the game like a player would:
  test.step(\"talk to anna\")          name of the current step (shown on failure)
  test.tap(\"e\") test.hold(\"w\", 1.5)  press keys (also test.press / test.release)
  test.tap_pad(\"a\") test.pad_axis(\"left_y\", 1)   gamepad (also test.pad_button; reset axes to 0)
  test.sees_exact(\"Score: 1\")          match a whole drawn string, not a substring
  test.played_sounds()                  last frame's file play requests, even when muted
  test.click(x, y) test.type(\"hi\")   mouse and text
  test.wait(2) test.frames(10)        let the game run
  test.wait_until(fn, 5, \"door open\") wait for a condition (fails after 5 s)
  test.find(\"door\")                   wait for an object and return it
  Test waits, input holds and --max-time use unscaled simulation seconds.
  test.expect(cond, msg) test.eq(a, b, msg) test.near(a, b, eps, msg) test.fail(msg)
  test.expect_script_error(\"boom\")   an object script is meant to fail with this text (otherwise a failure fails the test)
  test.snapshot(\"after_door\", { flags = my_flags })   compare the world with tests/snapshots/
  Game globals are visible: call your own checkpoint helpers (e.g. goto_chapter(3)).
Multiplayer: `-- players: 3` at the top runs the test on 3 instances of the game on one in-process network
  (net.host / net.join by port, no sockets). test.player is 1..3, test.players is 3,
  test.sync(\"joined\") waits until every player got there; snapshots are per player (p2.name).
  The link of that network is set in the same header: `-- latency: 100` (one-way delay in
  milliseconds, 0 to 5000) and `-- loss: 0.05` (share of unreliable packets lost, 0 to 1;
  none by default). Its clock is virtual and steps one frame at a time, so 100 ms of lag is
  exactly 6 frames at 60 Hz: the same run delivers on the same frame.
  Any script error of the game, or of a script on an object, fails the test.";

fn rel(dir: &Path, f: &Path) -> String {
    f.strip_prefix(dir).unwrap_or(f).to_string_lossy().replace('\\', "/")
}

/// `tests/**/*.luau`, sorted, without `tests/snapshots` and files starting with `_` (helpers).
fn test_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    crate::util::walk_files(
        &dir.join("tests"),
        &|name| !name.starts_with('.') && !name.starts_with('_') && name != SNAP_DIR,
        &|_, name| !name.starts_with('.') && !name.starts_with('_') && name.ends_with(".luau") && !name.ends_with(".d.luau"),
        &mut out,
    );
    out
}

/// `tests/ch3/bridge.luau` -> `ch3.bridge`.
fn test_stem(test: &str) -> String {
    test.trim_start_matches("tests/").trim_end_matches(".luau").replace('/', ".")
}

/// Snapshot filenames must be unique even on a case-insensitive filesystem.
fn unique_test_stems(dir: &Path, files: &[PathBuf]) -> Result<(), String> {
    let mut seen = std::collections::BTreeMap::new();
    let mut multiplayer = Vec::new();
    for file in files {
        let name = rel(dir, file);
        let stem = test_stem(&name).to_lowercase();
        if let Ok(n) = players(file)
            && n > 1
        {
            multiplayer.push((stem.clone(), name.clone(), n));
        }
        if let Some(other) = seen.insert(stem, name.clone()) {
            return Err(format!("tests '{other}' and '{name}' share a snapshot filename prefix; rename one"));
        }
    }
    for (stem, name, count) in multiplayer {
        for p in 1..=count {
            if let Some(other) = seen.get(&format!("{stem}.p{p}")) {
                return Err(format!("tests '{name}' and '{other}' share a multiplayer snapshot filename prefix; rename one"));
            }
        }
    }
    Ok(())
}

/// `tests/ch3/bridge.luau` + `after` -> `tests/snapshots/ch3.bridge.after.snap`.
fn snapshot_path(dir: &Path, test: &str, snap: &str) -> PathBuf {
    let stem = test_stem(test);
    let safe = testing::snapshot_file_name(snap);
    dir.join("tests").join(SNAP_DIR).join(format!("{stem}.{safe}.snap"))
}

/// `-- players: N` among the comment lines at the top of a test: the test runs on N instances of the game at once.
fn players(file: &Path) -> Result<u32, String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let Some(c) = line.strip_prefix("--") else { break };
        if let Some(n) = c.trim().strip_prefix("players:") {
            return match n.trim().parse::<u32>() {
                Ok(n) if (1..=MAX_TEST_PLAYERS).contains(&n) => Ok(n),
                _ => Err(format!("'-- players: {}': a number of players from 1 to {MAX_TEST_PLAYERS}", n.trim())),
            };
        }
    }
    Ok(1)
}

const MAX_TEST_PLAYERS: u32 = 16;

/// Longest one-way lag a test header may ask for.
const MAX_TEST_LATENCY_MS: u64 = 5000;

/// `-- latency: MS` and `-- loss: 0..1` among the comment lines at the top of a test (with `-- players: N`): the link
/// of the in-process network a multiplayer test runs on. Both are optional (no lag, no loss); other header comment
/// lines are ignored as before.
fn network_options(file: &Path) -> Result<(u64, f64), String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let (mut latency_ms, mut loss) = (0u64, 0.0f64);
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        let Some(c) = line.strip_prefix("--") else { break };
        if let Some(v) = c.trim().strip_prefix("latency:") {
            latency_ms = match v.trim().parse::<u64>() {
                Ok(ms) if ms <= MAX_TEST_LATENCY_MS => ms,
                _ => return Err(format!("'-- latency: {}': milliseconds from 0 to {MAX_TEST_LATENCY_MS}", v.trim())),
            };
        } else if let Some(v) = c.trim().strip_prefix("loss:") {
            loss = match v.trim().parse::<f64>() {
                Ok(share) if (0.0..=1.0).contains(&share) => share,
                _ => return Err(format!("'-- loss: {}': a share of lost packets from 0 to 1", v.trim())),
            };
        }
    }
    Ok((latency_ms, loss))
}

/// The link of the in-process network from `-- latency` / `-- loss`. The seed is fixed (1) so the same packets are lost
/// run after run; jitter comes with loss, so a lossy link also delays `unreliable` packets by up to a quarter of the
/// latency (the reliable channel never jitters, as on a real one).
fn network_conditioner(latency_ms: u64, loss: f64) -> engine::script::LinkConditioner {
    let latency = Duration::from_millis(latency_ms);
    engine::script::LinkConditioner {
        latency,
        jitter: if loss > 0.0 { Duration::from_millis(latency_ms / 4) } else { Duration::ZERO },
        loss: loss as f32,
        duplicate: 0.0,
        seed: 1,
    }
}

pub fn run_test(dir: &Path, file: &Path, opts: &Options) -> TestResult {
    let name = rel(dir, file);
    let started = Instant::now();
    let error_log = dir.join("error.log");
    let had_error_log = error_log.exists();
    let failed = |problem| TestResult {
        name: name.clone(),
        ok: false,
        error: Some(problem),
        step: None,
        diffs: Vec::new(),
        written: Vec::new(),
        missing: Vec::new(),
        game_seconds: 0.0,
        real_seconds: 0.0,
    };
    let fail = |code, message: String| failed(Problem { node: None, file: name.clone(), line: None, code, message });
    let package_access = match spark_project::packages::read_access(dir) {
        Ok(access) => access,
        Err(e) => return fail("SPK-1300", e),
    };
    let asset_memory_limit = match Manifest::load(dir) {
        Ok(m) => m.asset_memory_limit_bytes(),
        Err(e) => return failed(manifest_problem(&e)),
    };
    let count = match players(file) {
        Ok(n) => n,
        Err(e) => return fail("SPK-1000", e),
    };
    let (latency_ms, loss) = match network_options(file) {
        Ok(options) => options,
        Err(e) => return fail("SPK-1000", format!("'{name}': {e}")),
    };
    // Several players: one game per player, all on one in-process network, stepped together frame by frame. The link
    // comes from the header (`-- latency`, `-- loss`), and its clock is virtual: paused here, before any game starts, so
    // no packet is ever due against wall-clock time. `-- latency: 100` is then exactly 6 frames at 60 Hz.
    let lab = engine::script::NetLab::new(network_conditioner(latency_ms, loss));
    lab.pause_clock();
    let sync = testing::SyncPoints::default();
    let mut runs: Vec<(ScriptGame, World)> = (1..=count)
        .map(|player| {
            let mut game = ScriptGame::new(dir.join("main.luau"))
                .hot_reload(false)
                .asset_memory_limit(asset_memory_limit)
                .seed(Some(opts.seed.unwrap_or(0)))
                .net_lab(lab.clone())
                .test(file, name.clone())
                .test_player(player, count, sync.clone());
            let mut world = World::new();
            engine::physics::install(&mut world);
            game.start(&mut world);
            (game, world)
        })
        .collect();
    let max_frames = (opts.max_time / DT).ceil() as u64;
    let mut timeout = false;
    let mut quit_early = false;
    let finished = |g: &ScriptGame| matches!(g.test_status(), Some(TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled));
    loop {
        // The first error stops everything; otherwise all players run until every test task ended.
        if runs.iter().any(|(g, _)| g.error().is_some()) || runs.iter().all(|(g, _)| finished(g)) {
            break;
        }
        if runs.iter().any(|(_, w)| w.quit_requested()) {
            quit_early = true;
            break;
        }
        if runs[0].1.time.frame >= max_frames {
            timeout = true;
            break;
        }
        for (game, world) in &mut runs {
            for i in game.take_test_input() {
                i.apply(world);
            }
            run_frame(game, world, DT);
        }
        // One virtual step per frame, after every player stepped: this is what makes the frame counts of a laggy
        // handshake (or any latency) reproducible, run after run.
        lab.advance(Duration::from_secs_f64(f64::from(DT)));
    }
    if !had_error_log {
        let _ = std::fs::remove_file(&error_log);
    }
    // The player that failed (or the first) is the one reported.
    let at = runs
        .iter()
        .position(|(g, _)| g.error().is_some())
        .or_else(|| runs.iter().position(|(g, _)| g.test_status() != Some(TaskStatus::Done)))
        .unwrap_or(0);
    let who = |i: usize| if count > 1 { format!("player {}: ", i + 1) } else { String::new() };
    let mut r = TestResult {
        name: name.clone(),
        ok: false,
        error: None,
        step: runs[at].0.test_step(),
        diffs: Vec::new(),
        written: Vec::new(),
        missing: Vec::new(),
        game_seconds: runs[0].1.time.frame as f32 * DT,
        real_seconds: started.elapsed().as_secs_f32(),
    };
    let game = &runs[at].0;
    let problem = |message: String| Problem {
        node: None,
        file: name.clone(),
        line: None,
        code: "SPK-1000",
        message: format!("{}{message}", who(at)),
    };
    if let Some(e) = game.error() {
        let mut p = parse_error(e, &name);
        let failed_check = e.contains(FAIL_PREFIX);
        p.message = short_trace(&p.message.replacen(FAIL_PREFIX, "", 1), failed_check);
        if !failed_check {
            p.message = format!("game error: {}", p.message);
        }
        p.message = format!("{}{}", who(at), p.message);
        r.error = Some(p);
        return r;
    }
    if timeout {
        let hint = if runs[at].1.time.scale == 0.0 {
            "time.scale is 0, so game timers such as wait() and after() are paused"
        } else {
            "stuck? raise --max-time"
        };
        r.error = Some(problem(format!("the test did not finish within {} unscaled seconds ({hint})", opts.max_time)));
        return r;
    }
    if quit_early && game.test_status() != Some(TaskStatus::Done) {
        r.error = Some(problem("the game called quit() before the test finished".into()));
        return r;
    }
    if game.test_status() == Some(TaskStatus::Cancelled) {
        r.error = Some(problem("the test task was cancelled".into()));
        return r;
    }
    for (i, (game, world)) in runs.iter().enumerate() {
        // A failed object script does not stop the game (its object is skipped), but it is an error of the game all the same.
        let mut expected = game.test_expected_failures();
        for f in world.script_failures() {
            match expected.iter().position(|e| f.message.contains(e.as_str())) {
                Some(k) => {
                    expected.swap_remove(k);
                }
                None => {
                    let mut p = object_failure(f);
                    p.message = format!("{}object script failed: {}", who(i), short_trace(&p.message, false));
                    r.error = Some(p);
                    return r;
                }
            }
        }
        if let Some(e) = expected.first() {
            r.error = Some(Problem {
                node: None,
                file: name.clone(),
                line: None,
                code: "SPK-1000",
                message: format!("{}test.expect_script_error({}): no object script failed with that text", who(i), js(e)),
            });
            return r;
        }
    }
    if let Err(e) = package_access.verify() {
        return fail("SPK-1300", e);
    }
    // Snapshots; with several players each has its own: `p2.after_join`.
    for (i, (game, _)) in runs.iter().enumerate() {
        for (snap, text) in game.test_snapshots() {
            let path = snapshot_path(dir, &name, &snap);
            let (path, snap) = if count > 1 {
                // `duel.end.snap` -> `duel.p2.end.snap`: the player before the snapshot's own (cleaned) name.
                let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                let stem = test_stem(&name);
                let own = file.strip_prefix(&format!("{stem}.")).unwrap_or(&file).to_string();
                (path.with_file_name(format!("{stem}.p{}.{own}", i + 1)), format!("p{}.{snap}", i + 1))
            } else {
                (path, snap)
            };
            let cannot_write = |e: std::io::Error| Problem {
                node: None,
                file: rel(dir, &path),
                line: None,
                code: "SPK-1000",
                message: format!("cannot write: {e}"),
            };
            match std::fs::read_to_string(&path) {
                Ok(old) => {
                    let changes = testing::diff(&old, &text);
                    if changes.is_empty() {
                        continue;
                    }
                    if opts.update {
                        if let Err(e) = std::fs::write(&path, &text) {
                            r.error = Some(cannot_write(e));
                            return r;
                        }
                        r.written.push(snap);
                    } else {
                        r.diffs.push((snap, changes.iter().map(|c| c.to_string()).collect()));
                    }
                }
                Err(_) if opts.ci && !opts.update => r.missing.push(snap),
                Err(_) => {
                    let written = path.parent().map(std::fs::create_dir_all).transpose().and_then(|_| std::fs::write(&path, &text));
                    if let Err(e) = written {
                        r.error = Some(cannot_write(e));
                        return r;
                    }
                    r.written.push(snap);
                }
            }
        }
    }
    r.ok = r.diffs.is_empty() && r.missing.is_empty();
    r
}
/// Failed checks: no traceback (the location says it all). Game errors: only the game's own frames. The engine's
/// traceback is the last one in the message: a test that puts an earlier error (with its traceback) into its own
/// message keeps all of that text.
fn short_trace(msg: &str, failed_check: bool) -> String {
    let Some((head, trace)) = msg.rsplit_once("stack traceback:") else { return msg.trim().to_string() };
    let head = head.trim();
    if failed_check {
        return head.to_string();
    }
    let frames: Vec<&str> = trace
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("[C]") && !l.starts_with("test:") && !l.starts_with("[string"))
        .take(6)
        .collect();
    if frames.is_empty() { head.to_string() } else { format!("{head}\nstack: {}", frames.join(" <- ")) }
}

fn print_result(r: &TestResult) {
    let time = format!("{:.1} s game, {:.1} s real", r.game_seconds, r.real_seconds);
    if r.ok {
        println!("PASS {} ({time})", r.name);
    } else {
        println!("FAIL {} ({time})", r.name);
    }
    if let Some(e) = &r.error {
        match e.line {
            Some(l) => println!("  {}:{l}: {}", e.file, indent(&e.message)),
            None => println!("  {}: {}", e.file, indent(&e.message)),
        }
    }
    if !r.ok
        && let Some(s) = &r.step
    {
        println!("  at step: {s}");
    }
    for (snap, lines) in &r.diffs {
        println!("  snapshot '{snap}' changed ({} lines; if intended: spark test --update):", lines.len());
        for l in lines.iter().take(40) {
            println!("    {l}");
        }
        if lines.len() > 40 {
            println!("    ... {} more", lines.len() - 40);
        }
    }
    for s in &r.written {
        println!("  snapshot '{s}' written");
    }
    for s in &r.missing {
        println!("  snapshot '{s}' is missing (CI writes none: run `spark test` locally and commit tests/snapshots)");
    }
}

fn indent(s: &str) -> String {
    // Keep the first lines of a traceback, indented under the test.
    let lines: Vec<&str> = s.lines().take(8).collect();
    lines.join("\n    ")
}

fn js(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn to_json(results: &[TestResult]) -> String {
    let items: Vec<String> = results
        .iter()
        .map(|r| {
            let error = r.error.as_ref().map_or("null".into(), |e| {
                format!(
                    "{{\"file\":{},\"line\":{},\"code\":{},\"message\":{},\"node\":{}}}",
                    js(&e.file),
                    e.line.map_or("null".into(), |l| l.to_string()),
                    js(e.code),
                    js(&e.message),
                    e.node.as_deref().map_or("null".into(), js)
                )
            });
            let diffs: Vec<String> = r
                .diffs
                .iter()
                .map(|(n, l)| format!("{{\"snapshot\":{},\"changes\":[{}]}}", js(n), l.iter().map(|x| js(x)).collect::<Vec<_>>().join(",")))
                .collect();
            format!(
                "{{\"test\":{},\"ok\":{},\"error\":{error},\"step\":{},\"diffs\":[{}],\"missing\":[{}],\"game_seconds\":{:.2}}}",
                js(&r.name),
                r.ok,
                r.step.as_deref().map_or("null".into(), js),
                diffs.join(","),
                r.missing.iter().map(|s| js(s)).collect::<Vec<_>>().join(","),
                r.game_seconds
            )
        })
        .collect();
    let failed = results.iter().filter(|r| !r.ok).count();
    format!("{{\"ok\":{},\"passed\":{},\"failed\":{failed},\"tests\":[{}]}}", failed == 0, results.len() - failed, items.join(","))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_failure_message_that_quotes_a_traceback_keeps_its_text() {
        let quoted = "runtime error: boom
stack traceback:
	[C]: in ? | while spawning the fifth crate";
        let msg = format!(
            "{quoted}
stack traceback:
	[C]: in function 'error'
	tests/trim.luau:2: in main chunk"
        );
        let short = super::short_trace(&msg, true);
        assert!(short.ends_with("while spawning the fifth crate"), "{short}");
        assert!(!short.contains("tests/trim.luau:2: in main chunk"), "the engine's own traceback is dropped: {short}");
    }

    use super::*;

    fn game(files: &[(&str, &str)]) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("spark-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir.canonicalize().unwrap()
    }

    fn opts() -> Options {
        Options { filters: Vec::new(), update: false, max_time: 30.0, seed: None, ci: false }
    }

    const DOOR_GAME: &str = r#"
opened = false
function start()
    spawn(Mesh.cube(), "gray", { name = "door", position = vec3(0, 1, 0) })
end
function update(dt)
    if input.pressed("e") then
        opened = true
        find("door").position = vec3(0, 3, 0)
    end
end
"#;

    #[test]
    fn passing_test_with_input_and_snapshot() {
        let dir = game(&[
            ("main.luau", DOOR_GAME),
            (
                "tests/door.luau",
                "test.step('open')\nlocal d = test.find('door')\ntest.eq(opened, false)\ntest.tap('e')\ntest.eq(opened, true, 'door opened')\ntest.near(d.position, vec3(0, 3, 0))\ntest.snapshot('open', { opened = opened })\n",
            ),
        ]);
        let file = dir.join("tests/door.luau");
        // Under CI a missing snapshot fails and nothing is written.
        let r = run_test(&dir, &file, &Options { ci: true, ..opts() });
        assert!(!r.ok && r.missing == vec!["open".to_string()] && r.written.is_empty(), "{r:?}");
        assert!(!dir.join("tests/snapshots/door.open.snap").exists());
        let r = run_test(&dir, &file, &opts());
        assert!(r.ok, "{r:?}");
        assert_eq!(r.written, vec!["open".to_string()]);
        let snap = std::fs::read_to_string(dir.join("tests/snapshots/door.open.snap")).unwrap();
        assert!(snap.contains("obj \"door\" = pos (0.00, 3.00, 0.00)"), "{snap}");
        assert!(snap.contains("state.opened = true"), "{snap}");
        // Second run: same snapshot, nothing written.
        let r = run_test(&dir, &file, &opts());
        assert!(r.ok && r.written.is_empty(), "{r:?}");
        // The game changes: the snapshot diff fails the test.
        std::fs::write(dir.join("main.luau"), DOOR_GAME.replace("vec3(0, 3, 0)", "vec3(0, 5, 0)")).unwrap();
        std::fs::write(&file, "test.find('door') test.tap('e') test.snapshot('open', { opened = opened })\n").unwrap();
        let r = run_test(&dir, &file, &opts());
        assert!(!r.ok);
        assert_eq!(r.diffs.len(), 1, "{r:?}");
        assert!(r.diffs[0].1[0] == "~ obj \"door\": pos (0.00, 3.00, 0.00) -> (0.00, 5.00, 0.00)", "{:?}", r.diffs);
        // --update accepts it.
        let r = run_test(&dir, &file, &Options { update: true, ..opts() });
        assert!(r.ok && r.written == vec!["open".to_string()], "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_check_has_location_and_step() {
        let dir = game(&[
            ("main.luau", DOOR_GAME),
            ("tests/door.luau", "test.step('check')\ntest.wait(0.1)\ntest.eq(opened, true, 'door opened')\n"),
        ]);
        let r = run_test(&dir, &dir.join("tests/door.luau"), &opts());
        assert!(!r.ok);
        let e = r.error.unwrap();
        assert_eq!((e.file.as_str(), e.line), ("tests/door.luau", Some(3)), "{e:?}");
        assert!(e.message.starts_with("door opened: expected true, got false"), "{}", e.message);
        assert_eq!(r.step.as_deref(), Some("check"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scenarios_validate_the_manifest_and_enforce_the_decoded_texture_budget() {
        let dir = game(&[
            ("game.toml", "asset_memory_limit_kib = 0"),
            ("main.luau", "function start() Texture.load('tile.png') end"),
            ("tests/load.luau", "test.frames(1)"),
        ]);
        let run = || run_test(&dir, &dir.join("tests/load.luau"), &opts());
        let err = run().error.expect("invalid game.toml before running a scenario");
        assert_eq!((err.file.as_str(), err.code), ("game.toml", "SPK-1104"));
        assert!(err.message.contains("asset_memory_limit_kib"), "{err:?}");

        image::RgbaImage::new(32, 32).save(dir.join("tile.png")).unwrap();
        std::fs::write(dir.join("game.toml"), "asset_memory_limit_kib = 1").unwrap();
        let err = run().error.expect("a decoded 32x32 texture exceeds 1 KiB");
        assert!(err.message.contains("per-asset limit is 1024"), "{err:?}");
        std::fs::write(dir.join("game.toml"), "asset_memory_limit_kib = 64").unwrap();
        let passed = run();
        assert!(passed.ok, "{passed:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn game_error_fails_the_test() {
        let dir = game(&[
            ("main.luau", "function update(dt) if input.pressed('e') then local x = nil; x.y = 1 end end\n"),
            ("tests/t.luau", "test.tap('e')\ntest.wait(1)\n"),
        ]);
        let r = run_test(&dir, &dir.join("tests/t.luau"), &opts());
        let e = r.error.unwrap();
        assert!(e.message.starts_with("game error:"), "{e:?}");
        assert_eq!((e.file.as_str(), e.line), ("main.luau", Some(1)), "{e:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn object_script_failure_fails_the_test() {
        let main = "function start() spawn(Mesh.cube(), 'red', { name = 'box' }):attach_script('src/bad.luau') end\n";
        let bad = "local B = {}\nfunction B:update(dt) error('boom') end\nreturn B\n";
        let run = |script: &str, test: &str| {
            let dir = game(&[("main.luau", main), ("src/bad.luau", script), ("tests/t.luau", test)]);
            let r = run_test(&dir, &dir.join("tests/t.luau"), &opts());
            let _ = std::fs::remove_dir_all(&dir);
            r
        };
        let check = "test.wait(0.2)\ntest.expect(find('box') ~= nil)\n";
        let r = run(bad, check);
        assert!(!r.ok, "{r:?}");
        let e = r.error.as_ref().unwrap();
        assert!(e.file == "src/bad.luau" && e.line == Some(2) && e.node.is_some() && e.message.contains("boom"), "{e:?}");
        assert!(to_json(&[r]).contains("\"node\":\""));
        // Announced: the test of the isolation itself passes. Announced but not happening: it fails.
        let r = run(bad, &format!("test.expect_script_error('boom')\n{check}"));
        assert!(r.ok, "{r:?}");
        let r = run(bad, &format!("test.expect_script_error('other')\n{check}"));
        assert!(!r.ok && r.error.unwrap().message.contains("boom"));
        let good = "local B = {}\nfunction B:update(dt) end\nreturn B\n";
        assert!(run(good, check).ok);
        let r = run(good, &format!("test.expect_script_error('boom')\n{check}"));
        assert!(!r.ok && r.error.unwrap().message.contains("no object script failed"));
    }

    /// Widgets are found and pressed by the id the game gave them; a wrong id lists the ones on screen.
    #[test]
    fn widgets_are_found_and_clicked_by_id() {
        let main = "clicks = 0\nfunction render()\n    if ui.button(\"save\", 100, 50, 120, 40, \"Save\") then clicks += 1 end\n    ui.checkbox(7, 100, 120, 24, false)\nend\n";
        let dir = game(&[
            ("main.luau", main),
            (
                "tests/ok.luau",
                "test.wait_text(\"Save\")\nlocal w = test.widget(\"save\")\ntest.eq(w.kind, \"button\")\ntest.eq(w.text, \"Save\")\ntest.eq(test.widget(7).kind, \"checkbox\")\ntest.click_widget(\"save\")\ntest.frames(1)\ntest.eq(clicks, 1)\n",
            ),
            ("tests/bad.luau", "test.wait_text(\"Save\")\ntest.click_widget(\"saev\")\n"),
        ]);
        let r = run_test(&dir, &dir.join("tests/ok.luau"), &opts());
        assert!(r.ok, "{r:?}");
        let r = run_test(&dir, &dir.join("tests/bad.luau"), &opts());
        let message = r.error.expect("a wrong id fails").message;
        assert!(
            message.contains("no widget with id \"saev\"") && message.contains("button save") && message.contains("checkbox 7"),
            "{message}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    const WIDGET_GAME: &str = r##"
tab, choice, picked, open_modal = 1, 1, "", false
drawn_rows, table_rows = 0, 0
ask, answer = false, ""
clipboard.set("from the game")
function render()
    tab = ui.tabs("tabs", 10, 10, 400, 36, { "One", "Two", "Three" }, tab)
    if tab == 1 then
        drawn_rows = ui.list("rows", 10, 60, 300, 200, 100000, 24, function(i, y, w) ui.label(14, y + 4, "Row " .. i, 16) end)
    elseif tab == 2 then
        table_rows = ui.table("tbl", 10, 120, 400, 150, { { title = "Name" }, { title = "Size", width = 80 } }, 1000, 24, function(r, c, x, y, w, h)
            ui.label(x + 6, y + 4, c == 1 and ("file" .. r) or tostring(r * 10), 16)
        end)
        choice = ui.dropdown("color", 10, 60, 200, 32, { "Red", "Green", "Blue" }, choice)
    else
        picked = ui.tree("files", 10, 60, 300, 26, { { label = "src", children = { { label = "main.luau" } } }, { label = "docs" } }) or picked
        if ui.button("openm", 10, 220, 120, 32, "Open dialog") then open_modal = true end
        if ui.button("askb", 150, 220, 120, 32, "Ask") then ask = true end
    end
    if open_modal and ui.modal("dlg", 400, 200, "Hello", function(x, y, w, h) ui.label(x, y, "Body text", 18) end) then open_modal = false end
    if ask then answer = ui.confirm("ask", "Sure?", "Delete everything?") or answer; if answer ~= "" then ask = false end end
end
"##;

    const WIDGET_TEST: &str = r#"
test.wait_text("Row 1")
test.expect(drawn_rows >= 8 and drawn_rows < 40, "a list of 100000 rows draws only the visible ones, drew " .. drawn_rows)

test.step("tabs switch the page")
test.click_widget("tabs:2")
test.frames(2)
test.eq(tab, 2)
test.expect_text("file1")
test.expect(table_rows >= 5 and table_rows < 20, "a table draws only the visible rows, drew " .. table_rows)

test.step("a dropdown opens and picks")
test.click_widget("color")
test.frames(2)
test.click_widget("color:3")
test.frames(2)
test.eq(choice, 3)
test.expect_text("Blue")

test.step("a tree opens a node and picks a leaf")
test.click_widget("tabs:3")
test.frames(2)
test.click_widget("files:t:/src")
test.frames(2)
test.click_widget("files:n:/src/main.luau")
test.frames(2)
test.eq(picked, "/src/main.luau")

test.step("a modal shows and closes")
test.click_widget("openm")
test.frames(2)
test.expect_text("Body text")
test.click_widget("dlg:close")
test.frames(2)
test.expect(not test.sees("Body text"), "the dialog should be gone")

test.step("a confirm dialog answers once")
test.click_widget("askb")
test.frames(2)
test.expect_text("Delete everything?")
test.click_widget("ask:ok")
test.frames(2)
test.eq(answer, "ok")
test.expect(not test.sees("Delete everything?"))
test.eq(clipboard.get(), "from the game")
"#;

    /// The widgets built on `ui.scroll` and `ui.button`: tabs, dropdown, tree, modal, virtual list and table.
    #[test]
    fn tabs_dropdown_tree_modal_list_and_table_work() {
        let dir = game(&[("main.luau", WIDGET_GAME), ("tests/widgets.luau", WIDGET_TEST)]);
        let r = run_test(&dir, &dir.join("tests/widgets.luau"), &opts());
        assert!(r.ok, "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const DUEL_GAME: &str = r#"
score = 0
net.on("join", function(peer) end)
net.on("hit", function(peer, d) score += d.n end)
"#;

    const DUEL_TEST: &str = r#"-- A host and a client in one test.
-- players: 2
if test.player == 1 then net.host({ port = 7777 }) end
test.sync("hosting")
if test.player == 2 then net.join("127.0.0.1:7777") end
test.wait_until(function() return net.connected end, 5, "connected")
test.sync("connected")
test.eq(test.players, 2)
if test.player == 2 then net.send(1, "hit", { n = 3 }) end
if test.player == 1 then test.wait_until(function() return score == 3 end, 5, "the hit") end
test.sync("done")
test.snapshot("end", { score = score, id = net.id })
"#;

    /// `-- players: 2`: two instances on one in-process network, meeting at `test.sync`; each has its snapshots.
    #[test]
    fn a_test_runs_on_several_players() {
        let dir = game(&[("main.luau", DUEL_GAME), ("tests/duel.luau", DUEL_TEST)]);
        let r = run_test(&dir, &dir.join("tests/duel.luau"), &opts());
        assert!(r.ok, "{r:?}");
        assert_eq!(r.written, vec!["p1.end".to_string(), "p2.end".to_string()]);
        let host = std::fs::read_to_string(dir.join("tests/snapshots/duel.p1.end.snap")).unwrap();
        let client = std::fs::read_to_string(dir.join("tests/snapshots/duel.p2.end.snap")).unwrap();
        assert!(host.contains("state.score = 3") && host.contains("state.id = 1"), "{host}");
        assert!(client.contains("state.score = 0") && client.contains("state.id = 2"), "{client}");
        // A failed check says which player failed.
        std::fs::write(dir.join("tests/duel.luau"), DUEL_TEST.replace("score == 3", "score == 4")).unwrap();
        let r = run_test(&dir, &dir.join("tests/duel.luau"), &opts());
        let e = r.error.unwrap();
        assert!(e.message.starts_with("player 1: timed out after 5 s waiting for the hit"), "{e:?}");
        // A bad count is an error of the test file.
        std::fs::write(dir.join("tests/duel.luau"), "-- players: 0\n").unwrap();
        let r = run_test(&dir, &dir.join("tests/duel.luau"), &opts());
        assert!(r.error.unwrap().message.contains("from 1 to 16"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const LAG_GAME: &str = r#"
joined = 0
net.on("join", function(peer) joined += 1 end)
"#;

    const LAG_TEST: &str = r#"-- The client joins over a 100 ms link: the handshake costs whole frames.
-- players: 2
-- latency: 100
if test.player == 1 then net.host({ port = 7777 }) end
test.sync("hosting")
if test.player == 2 then net.join("127.0.0.1:7777") end
local frames = 0
test.wait_until(function() frames += 1 return net.connected end, 5, "connected")
test.wait_until(function() return joined == 1 end, 5, "the host to see the join")
test.sync("connected")
test.eq(test.players, 2)
test.snapshot("lag", { connected_after = frames, joined = joined })
"#;

    /// `-- latency: 100`: the client's join is seen by the host whole frames later, never on the frame it was asked for,
    /// and the same run always delivers on the same frame (the network's clock steps once per frame, not with wall time).
    #[test]
    fn a_laggy_join_costs_whole_frames() {
        // One full run of the test file: (frames the client needed to see net.connected, joined events the host saw).
        let run = || {
            let dir = game(&[("main.luau", LAG_GAME), ("tests/lag.luau", LAG_TEST)]);
            let r = run_test(&dir, &dir.join("tests/lag.luau"), &opts());
            assert!(r.ok, "{r:?}");
            assert_eq!(r.written, vec!["p1.lag".to_string(), "p2.lag".to_string()], "{r:?}");
            let snapshot = |player: &str| std::fs::read_to_string(dir.join(format!("tests/snapshots/lag.{player}.lag.snap"))).unwrap();
            let (host, client) = (snapshot("p1"), snapshot("p2"));
            let state = |text: &str, field: &str| -> String {
                let key = format!("state.{field} = ");
                text.lines()
                    .find_map(|l| l.trim().strip_prefix(key.as_str()))
                    .unwrap_or_else(|| panic!("no {field} in:\n{text}"))
                    .trim()
                    .to_string()
            };
            let seen = (state(&client, "connected_after").parse::<u32>().unwrap(), state(&host, "joined"));
            let _ = std::fs::remove_dir_all(&dir);
            seen
        };
        let (client_frames, host_joined) = run();
        assert_eq!(host_joined, "1", "the host saw the client join");
        // 100 ms of one-way lag is 6 frames at 60 Hz: the hello and the welcome alone cannot be read on the frame they
        // were sent, so net.connected is true a few frames after net.join, never on the next one.
        assert!(client_frames >= 3, "connected after {client_frames} frames, so the lag was not applied");
        // ... and it is frames, not wall-clock time: a real-time clock would need thousands of frames here.
        assert!(client_frames <= 24, "connected after {client_frames} frames: the clock is not virtual");
        let (again, _) = run();
        assert_eq!(client_frames, again, "the same run must deliver on the same frame");
    }

    /// `-- latency:` / `-- loss:` in the header are checked (the option, its range) and built into the link of the
    /// in-process network; a bad one fails the run with the file's name.
    #[test]
    fn network_header_options_are_parsed_and_built_into_the_lab() {
        let dir = game(&[("main.luau", ""), ("tests/net.luau", "")]);
        let file = dir.join("tests/net.luau");
        let write = |text: &str| std::fs::write(&file, text).unwrap();
        write("test.wait(0.1)\n");
        assert_eq!(network_options(&file).unwrap(), (0, 0.0), "no header: no lag, no loss");
        assert_eq!(network_conditioner(0, 0.0), engine::script::LinkConditioner::default(), "today's link");
        // Values on their own header lines, unknown comments ignored.
        write("-- players: 2\n-- latency: 100\n-- something else: 3\n-- loss: 0.05\ntest.wait(0.1)\n");
        assert_eq!(network_options(&file).unwrap(), (100, 0.05));
        let cond = network_conditioner(100, 0.05);
        assert_eq!(cond.latency, Duration::from_millis(100));
        assert_eq!(cond.jitter, Duration::from_millis(25), "a lossy link jitters by a quarter of the latency");
        assert_eq!((cond.loss, cond.duplicate, cond.seed), (0.05, 0.0, 1), "a fixed seed: the same packets are lost");
        for (text, want) in [
            ("-- latency: abc\n", "'-- latency: abc': milliseconds from 0 to 5000"),
            ("-- latency: 5001\n", "milliseconds from 0 to 5000"),
            ("-- loss: 2\n", "'-- loss: 2': a share of lost packets from 0 to 1"),
            ("-- loss: -0.1\n", "a share of lost packets from 0 to 1"),
        ] {
            write(text);
            let err = network_options(&file).expect_err("out of range");
            assert!(err.contains(want), "{err} should say {want}");
        }
        // The run reports the file first, then the option.
        write("-- latency: abc\ntest.wait(0.1)\n");
        let message = run_test(&dir, &file, &opts()).error.expect("a bad header fails the test").message;
        assert!(message.contains("'tests/net.luau': '-- latency: abc'"), "{message}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    const PREDICT_GAME: &str = r#"
local me = nil
local bot = nil
local t = 0

net.on("join", function(peer)
    if not net.is_host then return end
    local body = spawn(Mesh.cube(), "red", { name = "me" })
    net.replicate(body, { owner = peer, validate = function(who, position, rotation) return math.abs(position.x) <= 5 end })
    -- An object the joining client does not own: it must keep interpolating there, as before.
    if not bot then
        bot = spawn(Mesh.cube(), "blue", { name = "bot", position = vec3(0, 0, 6) })
        net.replicate(bot)
    end
end)

function fixed_update(dt)
    if net.is_host then
        t += dt
        local bot = find("bot")
        if bot then bot.position = vec3(0, 0, 6 + t) end
        return
    end
    me = me or find("me")
    if not me then return end
    if input.down("d") then me.position = me.position + vec3(3 * dt, 0, 0) end
    if input.pressed("f") then me.position = me.position + vec3(17, 0, 0) end
end
"#;

    /// W5-NET, end to end under `spark test`: two players over a 100 ms link that loses 5 % of the unreliable packets.
    /// (a) the client's own body moves on the frame of the key press while the host copy is still behind it (the ack says
    /// where the host has it) and the host catches up a whole link later; (b) a move the host's `validate` refuses is put
    /// back within a bounded number of frames and is never replayed; (c) an object the client does not own still
    /// interpolates, one small step per frame and never backwards.
    const PREDICT_TEST: &str = r#"-- The player's own body: predicted on the client, acknowledged and corrected by the host.
-- players: 2
-- latency: 100
-- loss: 0.05
if test.player == 1 then net.host({ port = 7777 }) else net.join("127.0.0.1:7777") end
test.wait_until(function() return net.connected end, 10, "connected")
test.sync("connected")

if test.player == 2 then
    local me = test.find("me", 10)
    test.wait_until(function() return net.prediction(me) ~= nil end, 10, "the host to acknowledge")
    local idle = net.prediction(me)

    test.step("the own body moves on the same frame as the input")
    local before = me.position.x
    test.press("d")
    test.frames(1)
    test.expect(me.position.x > before, "the own body did not move on the frame of the key press")
    local ack = net.prediction(me)
    test.expect(ack.position.x < me.position.x, "the host copy is not behind (" .. tostring(ack.position.x) .. " vs " .. tostring(me.position.x) .. ")")
    test.expect(ack.pending > 0, "the move was not kept as unconfirmed")
    local moved_to = me.position.x
    test.release("d")
    test.sync("moved")
    local frames = 0
    test.wait_until(function() frames += 1 return net.prediction(me).position.x >= moved_to end, 30, "the host to catch up")
    test.expect(frames >= 3, "the host copy did not lag: it caught up in " .. frames .. " frames")
    test.expect(math.abs(net.prediction(me).position.x - moved_to) <= 0.01, "the host copy did not converge on the move")
    test.sync("converged")

    test.step("a refused move is corrected within a bounded number of frames")
    local start = time.frame
    test.press("f")
    test.frames(1)
    test.expect(me.position.x > 10, "the illegal move was not predicted on the frame of the key press")
    test.release("f")
    test.wait_until(function() return me.position.x <= 5 end, 40, "the host to put the body back")
    local took = time.frame - start
    test.expect(took >= 3, "the correction came in " .. took .. " frames: the link is not lagging")
    test.expect(took <= 30, "the correction took " .. took .. " frames")
    test.sync("corrected")

    test.step("an object this client does not own still interpolates")
    local bot = test.find("bot", 10)
    test.frames(10)
    local z = bot.position.z
    local moved = 0
    for _ = 1, 30 do
        test.frames(1)
        local now = bot.position.z
        test.expect(now >= z - 0.001, "the interpolated copy went backwards")
        test.expect(now - z < 0.4, "the interpolated copy jumped " .. tostring(now - z) .. " m in one frame")
        if now > z then moved += 1 end
        z = now
    end
    test.expect(moved >= 4, "the remote object moved on only " .. moved .. " of 30 frames")
    test.expect(z > 6.1, "the remote object did not follow the host: z = " .. tostring(z))
    test.snapshot("owner", { sequence = idle.sequence })
else
    test.sync("connected")
    local me = test.find("me", 10)
    test.sync("moved")
    test.expect(math.abs(me.position.x) < 0.01, "the host moved its copy before the client's move arrived")
    test.wait_until(function() return me.position.x > 0.01 end, 40, "the host to apply the client's move")
    test.sync("converged")
    test.sync("corrected")
    test.expect(math.abs(me.position.x) <= 5.01, "the host accepted a move validate refuses: " .. tostring(me.position.x))
    test.snapshot("host", { x = me.position.x })
end
"#;

    #[test]
    fn the_own_body_is_predicted_and_corrected_over_a_laggy_lossy_link() {
        let dir = game(&[("main.luau", PREDICT_GAME), ("tests/predict.luau", PREDICT_TEST)]);
        let r = run_test(&dir, &dir.join("tests/predict.luau"), &opts());
        assert!(r.ok, "{r:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wait_until_times_out() {
        let dir =
            game(&[("main.luau", DOOR_GAME), ("tests/t.luau", "test.wait_until(function() return opened end, 0.5, 'door to open')\n")]);
        let r = run_test(&dir, &dir.join("tests/t.luau"), &opts());
        let e = r.error.unwrap();
        assert!(e.message.contains("timed out after 0.5 s waiting for door to open"), "{e:?}");
        assert!(r.game_seconds < 1.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scenario_waits_use_unscaled_time() {
        let dir = game(&[
            ("main.luau", "time.scale = 0\ntimer_fired = false\nafter(0.01, function() timer_fired = true end)"),
            (
                "tests/t.luau",
                r#"
local start = time.unscaled_elapsed
test.expect(test.wait(0.05) >= 0.05)
test.expect(time.unscaled_elapsed - start >= 0.05)
test.eq(time.elapsed, 0)
test.eq(timer_fired, false)
task(function()
    wait_frames(2)
    emit("ready", "payload")
end)
test.eq(test.wait_event("ready", 0.2), "payload")
test.wait_until(function() return false end, 0.1, "paused condition")
"#,
            ),
        ]);
        let mut options = opts();
        options.max_time = 1.0;
        let result = run_test(&dir, &dir.join("tests/t.luau"), &options);
        let _ = std::fs::remove_dir_all(&dir);
        let error = result.error.unwrap();
        assert!(error.message.contains("timed out after 0.1 s waiting for paused condition"), "{error:?}");
        assert!(result.game_seconds < options.max_time);
    }

    #[test]
    fn scenario_event_wait_times_out_when_paused() {
        let dir = game(&[("main.luau", "time.scale = 0"), ("tests/t.luau", "test.wait_event('missing', 0.1)")]);
        let mut options = opts();
        options.max_time = 1.0;
        let result = run_test(&dir, &dir.join("tests/t.luau"), &options);
        let _ = std::fs::remove_dir_all(&dir);
        let error = result.error.unwrap();
        assert!(error.message.contains("timed out after 0.1 s waiting for event 'missing'"), "{error:?}");
        assert!(result.game_seconds < options.max_time);
    }

    #[test]
    fn game_timer_runs_before_scenario_wait_finishes_on_same_frame() {
        let dir = game(&[
            ("main.luau", "after(0.05, function() timer_fired = true end)"),
            ("tests/t.luau", "test.wait(0.05)\ntest.eq(timer_fired, true)"),
        ]);
        let result = run_test(&dir, &dir.join("tests/t.luau"), &opts());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(result.ok, "{:?}", result.error);
    }

    #[test]
    fn scenario_limit_explains_paused_game_waits() {
        let dir = game(&[("main.luau", "time.scale = 0"), ("tests/t.luau", "wait(0.05)")]);
        let mut options = opts();
        options.max_time = 0.2;
        let result = run_test(&dir, &dir.join("tests/t.luau"), &options);
        let _ = std::fs::remove_dir_all(&dir);
        let error = result.error.unwrap();
        assert!(error.message.contains("0.2 unscaled seconds"), "{error:?}");
        assert!(error.message.contains("time.scale is 0"), "{error:?}");
    }

    #[test]
    fn rejects_colliding_snapshot_names() {
        let dir = game(&[("main.luau", ""), ("tests/t.luau", "test.snapshot('after door')\ntest.snapshot('after_door')")]);
        let result = run_test(&dir, &dir.join("tests/t.luau"), &opts());
        assert!(!result.ok);
        assert!(result.error.unwrap().message.contains("share a snapshot filename"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_colliding_multiplayer_snapshot_prefixes() {
        let dir = game(&[("main.luau", ""), ("tests/arena.luau", "-- players: 2"), ("tests/arena.p2.luau", "")]);
        let err = unique_test_stems(&dir, &test_files(&dir)).unwrap_err();
        assert!(err.contains("multiplayer snapshot filename"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_colliding_test_snapshot_stems() {
        let dir = game(&[("main.luau", ""), ("tests/ch3/bridge.luau", ""), ("tests/ch3.bridge.luau", "")]);
        let err = unique_test_stems(&dir, &test_files(&dir)).unwrap_err();
        assert!(err.contains("ch3/bridge.luau") && err.contains("ch3.bridge.luau"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_test_files() {
        let dir = game(&[
            ("main.luau", ""),
            ("tests/a.luau", ""),
            ("tests/ch1/b.luau", ""),
            ("tests/_helpers.luau", ""),
            ("tests/snapshots/x.luau", ""),
        ]);
        let names: Vec<String> = test_files(&dir).iter().map(|f| rel(&dir, f)).collect();
        assert_eq!(names, vec!["tests/a.luau", "tests/ch1/b.luau"]);
        assert_eq!(snapshot_path(&dir, "tests/ch1/b.luau", "after door"), dir.join("tests/snapshots/ch1.b.after_door.snap"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
