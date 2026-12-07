//! `spark profile path/to/game [--frames N] [--json]`: per-system CPU frame time of a headless run.
//!
//! The game runs through the same headless path as `spark check`: `ScriptGame` + `World` + `run_frame`, no window and
//! no GPU. Profiling is enabled only for this run, so the per-phase `engine::FrameProfile` measures real frames.
//! The JSON is the export an AI agent, the editor (W6-PROFILER) and other tools read:
//!
//! ```text
//! {"frames":N,"mean_ms":X,"systems":[{"name":"physics","calls":N,"mean_ms":X,"last_ms":Y,"share":0.42},...]}
//! ```

use std::path::{Path, PathBuf};

use engine::script::ScriptGame;
use engine::{FrameReport, Game, World, run_frame};

use crate::manifest::Manifest;

const USAGE: &str = "usage: spark profile path/to/game [--frames N] [--json]   (default 60 frames)";
/// `Instant` pairs measured once at startup, so the report states the profiler's own cost instead of guessing.
const CALIBRATION_PASSES: u32 = 512;

/// A finished profiled run: the report plus what the run reached.
#[derive(Debug, Clone)]
pub struct ProfiledRun {
    pub report: FrameReport,
    /// Frames that ran (may be less than requested when the game called `quit()` or failed).
    pub frames: u32,
    pub objects: usize,
    /// Script error that stopped the run, if any.
    pub error: Option<String>,
}

pub fn run(args: &[String]) -> i32 {
    let mut game: Option<PathBuf> = None;
    let mut frames = 60u32;
    let json = args.iter().any(|a| a == "--json");
    let usage = |msg: String| -> i32 {
        if json {
            crate::util::print_json(&crate::util::json_error("profile", &msg));
        }
        eprintln!("spark profile: {msg}\n{USAGE}");
        crate::util::EXIT_USAGE
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => {}
            "--frames" => match it.next().and_then(|n| n.parse::<u32>().ok()) {
                Some(n) => frames = n,
                None => return usage("--frames needs a whole number, e.g. --frames 120".into()),
            },
            "--help" | "-h" => {
                println!("{USAGE}");
                return crate::util::EXIT_OK;
            }
            _ if game.is_none() && !a.starts_with("--") => game = Some(PathBuf::from(a)),
            _ => return usage(format!("unexpected argument '{a}'")),
        }
    }
    let game = game.unwrap_or_else(|| PathBuf::from("."));
    match profile(&game, frames) {
        Ok(run) => {
            if json {
                println!("{}", run.report.to_json());
            } else {
                print_human(&run);
            }
            if let Some(e) = &run.error {
                eprintln!("spark profile: script error after {}/{} frames: {e}", run.frames, frames);
                crate::util::EXIT_FAILED
            } else {
                crate::util::EXIT_OK
            }
        }
        Err(e) => usage(e),
    }
}

/// Runs the game at `path` headless with profiling on. `frames` may be 0 (start only, no measured frame).
pub fn profile(path: &Path, frames: u32) -> Result<ProfiledRun, String> {
    let main = if path.is_dir() { path.join("main.luau") } else { path.to_path_buf() };
    let Some(parent) = main.parent() else {
        return Err(format!("game folder not found: {}", path.display()));
    };
    let dir = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
    let dir = dir.canonicalize().map_err(|e| format!("game folder not found: {}: {e}", dir.display()))?;
    let main = dir.join(main.file_name().unwrap_or_default());
    if !main.is_file() {
        return Err(format!("no main.luau in '{}' (create a game with: spark new {})", dir.display(), path.display()));
    }
    let asset_memory_limit = Manifest::load(&dir).ok().and_then(|m| m.asset_memory_limit_kib.map(|kib| kib * 1024));
    let mut game = ScriptGame::new(main).hot_reload(false).asset_memory_limit(asset_memory_limit).seed(Some(0));
    let mut world = World::new();
    engine::physics::install(&mut world);
    world.profile.set_enabled(true);
    world.profile.calibrate(CALIBRATION_PASSES);
    game.start(&mut world);
    let mut ran = 0u32;
    while ran < frames && game.error().is_none() && !world.quit_requested() {
        run_frame(&mut game, &mut world, 1.0 / 60.0);
        ran += 1;
    }
    let report = world.profile.report();
    Ok(ProfiledRun { report, frames: ran, objects: world.scene.len(), error: game.error().map(str::to_string) })
}

fn print_human(run: &ProfiledRun) {
    let report = &run.report;
    println!("spark profile: {} frames, mean {:.3} ms, {} objects", report.frames, report.mean_ms(), run.objects);
    println!(
        "  timer overhead {:.4} ms/frame (measured {:.1} ns per timed phase, {} calibration passes)",
        report.timer_overhead_per_frame().as_secs_f64() * 1000.0,
        report.timer_overhead.as_secs_f64() * 1e9,
        CALIBRATION_PASSES
    );
    println!("  {:<14}{:>8}{:>12}{:>12}{:>9}", "system", "calls", "mean ms", "last ms", "share");
    for system in &report.systems {
        println!(
            "  {:<14}{:>8}{:>12.3}{:>12.3}{:>9.1}%",
            system.name,
            system.calls,
            system.mean_ms(),
            system.last_ms(),
            system.share * 100.0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(files: &[(&str, &str)]) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("spark-profile-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    /// The CLI path measures a real run: scripts and physics are named and actually ran.
    #[test]
    fn headless_run_reports_scripts_and_physics() {
        let dir = game(&[
            ("main.luau", "local n = 0\nfunction update(dt) n = n + 1 end\nfunction render() end\n"),
            ("game.toml", "title = \"Profile\"\n"),
        ]);
        let run = profile(&dir, 5).expect("profile runs");
        assert!(run.error.is_none(), "{:?}", run.error);
        assert_eq!(run.frames, 5);
        assert_eq!(run.report.frames, 5, "every frame was timed");
        let scripts = run.report.system("scripts").expect("scripts is reported");
        let physics = run.report.system("physics").expect("physics is reported");
        assert!(scripts.calls > 0, "{scripts:?}");
        assert!(physics.calls > 0, "{physics:?}");
        let json: serde_json::Value = serde_json::from_str(&run.report.to_json()).expect("valid JSON");
        assert_eq!(json["frames"], 5);
        let names: Vec<&str> = json["systems"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"scripts") && names.contains(&"physics"), "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
