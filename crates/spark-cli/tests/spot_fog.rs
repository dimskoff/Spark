//! End to end: a spot light's cone is visible in the volumetric fog, the searchlight the render settings docs promise.
//!
//! The camera looks straight down the beam, which is the case that used to render nothing: the fog's cone test sampled
//! the point of the view ray closest to the lamp, and for a ray along the beam that point is perpendicular to the spot
//! axis, so the cone weight was zero for every pixel.
//!
//! The run draws every frame, so it needs a GPU adapter: a missing one is a SKIP (and a failure under
//! `SPARK_REQUIRE_GPU_TESTS`), the same policy as `crates/spark-cli/tests/report.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const SPARK: &str = env!("CARGO_BIN_EXE_spark");

fn temp_dir() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-spot-fog-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create the temp folder");
    dir
}

fn spark(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(SPARK).args(args).current_dir(dir).output().expect("run spark");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn gpu_guard() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn gpu(dir: &Path) -> bool {
    let (code, _, stderr) = spark(dir, &["inspect", ".", "--frames", "1", "--size", "160x120", "--json"]);
    if code == 0 {
        return true;
    }
    assert!(
        std::env::var_os("SPARK_REQUIRE_GPU_TESTS").is_none(),
        "required GPU test unavailable: no adapter for a headless visual run\n{stderr}"
    );
    eprintln!("SKIP (no GPU adapter): a spot's fog cone needs a headless renderer\n{stderr}");
    false
}

/// A searchlight on the view axis in fog, with `vol` the volumetric scattering strength.
fn write_game(dir: &Path, vol: &str) {
    std::fs::create_dir_all(dir).expect("create the game folder");
    let main = format!(
        "function start()\n\
         \x20   background(\"#02040a\")\n\
         \x20   ambient(\"#0a0e18\")\n\
         \x20   sun(vec3(-0.2, -1, 0.1), \"white\", 0.0)\n\
         \x20   fog(\"#4a5468\", 0, 30)\n\
         \x20   spawn(Mesh.box(30, 0.3, 30), Material.pbr(\"#606060\", 0, 0.9), {{ position = vec3(0, -0.15, 0) }})\n\
         \x20   spawn(Mesh.box(30, 10, 0.4), Material.pbr(\"#404040\", 0, 0.9), {{ position = vec3(0, 5, -14) }})\n\
         \x20   local s = light({{ type = \"spot\", color = \"#ffe0a0\", intensity = 80.0, range = 25,\n\
         \x20       position = vec3(0, 2.2, -4), shadows = false, angle = 30, softness = 0.4 }})\n\
         \x20   s:look_at(vec3(0, 2.2, -14))\n\
         \x20   graphics.volumetric_light = {vol}\n\
         \x20   camera.position = vec3(0, 2.2, 4)\n\
         \x20   camera:look_at(vec3(0, 2.2, -14))\n\
         end\n\
         function update(dt) end\n"
    );
    std::fs::write(dir.join("main.luau"), main).expect("write main.luau");
    std::fs::write(dir.join("game.toml"), "title = \"Spot fog\"\n").expect("write game.toml");
}

fn shot(dir: &Path, out: &str) {
    let (code, stdout, stderr) = spark(dir, &["screenshot", ".", "--frames", "60", "--size", "320x240", "--out", out, "--json"]);
    assert_eq!(code, 0, "screenshot {out} failed:\n{stdout}\n{stderr}");
}

#[test]
fn a_spot_lights_its_cone_in_the_fog() {
    let dir = temp_dir();
    write_game(&dir, "0.0");
    let _gpu = gpu_guard();
    if !gpu(&dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }
    shot(&dir, "off.png");
    write_game(&dir, "1.0");
    shot(&dir, "on.png");

    let off = image::open(dir.join("off.png")).expect("read off.png").to_rgba8();
    let on = image::open(dir.join("on.png")).expect("read on.png").to_rgba8();
    assert_eq!((off.width(), off.height()), (on.width(), on.height()), "both shots have the same viewport");
    let total = (off.width() * off.height()) as usize;
    let mut changed = 0usize;
    let mut sum = 0u64;
    for (a, b) in off.pixels().zip(on.pixels()) {
        let d = (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0);
        if d > 2 {
            changed += 1;
        }
        sum += u64::from(d);
    }
    assert!(
        changed * 200 >= total,
        "the spot's cone must show in the fog: volumetric_light 0 -> 1 changed {changed} of {total} pixels \
         (mean {:.3}), so the searchlight cone is missing",
        sum as f64 / total as f64
    );
    let _ = std::fs::remove_dir_all(&dir);
}
