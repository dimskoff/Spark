//! Shared helpers for the machine-readable side of the CLI.
//!
//! Contract of every command (documented in `docs/SPARK_API.md`, "Command line"):
//! exit code `0` = ok, `1` = the game, a test or a check failed, `2` = bad usage or a broken environment.
//! With `--json` the command prints exactly one JSON object on stdout and nothing else.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

pub const EXIT_OK: i32 = 0;
pub const EXIT_FAILED: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

/// Removes `flag` from `args`; true if it was there.
pub fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != flag);
    args.len() != before
}

/// Value of `--name VALUE`, removed from `args`. `Err` when the value is missing.
pub fn take_value(args: &mut Vec<String>, name: &str) -> Result<Option<String>, String> {
    let Some(i) = args.iter().position(|a| a == name) else { return Ok(None) };
    if i + 1 >= args.len() {
        return Err(format!("{name} needs a value"));
    }
    let v = args.remove(i + 1);
    args.remove(i);
    Ok(Some(v))
}

/// Prints one JSON object (the only thing on stdout in `--json` mode).
pub fn print_json(v: &Value) {
    println!("{}", serde_json::to_string(v).unwrap_or_else(|_| "{}".into()));
}

/// `{"ok":false,"error":..}` for usage / environment errors in `--json` mode.
pub fn json_error(command: &str, message: &str) -> Value {
    json!({ "command": command, "ok": false, "exit_code": EXIT_USAGE, "error": message })
}

/// Result of running this executable again with other arguments.
pub struct Child {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Killed after the time limit of [`run_limited`].
    pub timed_out: bool,
}

/// Runs `spark <args>` as a child process (same executable) and captures its output. Used to give commands
/// that print human text a `--json` envelope, and by the MCP server.
pub fn run_self(args: &[String], cwd: Option<&Path>) -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the spark executable: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    run_limited(cmd, None)
}

/// Runs `cmd` with its output captured. Past `limit` it is killed and fails with a message on stderr: one hung child must
/// not block its caller (the MCP server answers one request at a time) for ever.
pub fn run_limited(mut cmd: Command, limit: Option<std::time::Duration>) -> Result<Child, String> {
    use std::io::Read;
    let mut child =
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start spark: {e}"))?;
    // Both pipes are read on threads: a child that fills one of them would otherwise never end.
    let read = |p: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = std::time::Instant::now();
    let mut killed = false;
    let status = loop {
        match child.try_wait().map_err(|e| format!("spark: {e}"))? {
            Some(s) => break s,
            None if limit.is_some_and(|l| started.elapsed() > l) => {
                let _ = child.kill();
                killed = true;
                break child.wait().map_err(|e| format!("spark: {e}"))?;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    };
    let stdout = out.join().unwrap_or_default();
    let mut stderr = err.join().unwrap_or_default();
    if killed {
        let secs = limit.unwrap_or_default().as_secs();
        stderr.push_str(&format!("\nstopped after {secs} s: the run took too long (a loop that never ends, or too many frames)\n"));
        return Ok(Child { code: EXIT_FAILED, stdout, stderr, timed_out: true });
    }
    Ok(Child { code: status.code().unwrap_or(EXIT_FAILED), stdout, stderr, timed_out: false })
}

/// Files below `dir`, sorted per folder. Links and junctions are not followed (a junction to a parent folder would
/// repeat the walk until the path limit, and files outside the game would be read or rewritten), and the walk stops
/// 64 folders deep. `enter(name)` says whether a folder is entered, `keep(path, name)` whether a file is listed.
pub fn walk_files(dir: &Path, enter: &dyn Fn(&str) -> bool, keep: &dyn Fn(&Path, &str) -> bool, out: &mut Vec<PathBuf>) {
    fn go(dir: &Path, depth: u32, enter: &dyn Fn(&str) -> bool, keep: &dyn Fn(&Path, &str) -> bool, out: &mut Vec<PathBuf>) {
        if depth > 64 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.path());
        for e in entries {
            // `DirEntry::file_type` does not follow links: a link or junction is neither a folder nor a file here.
            let Ok(kind) = e.file_type() else { continue };
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if kind.is_dir() {
                if enter(&name) {
                    go(&path, depth + 1, enter, keep, out);
                }
            } else if kind.is_file() && keep(&path, &name) {
                out.push(path);
            }
        }
    }
    go(dir, 0, enter, keep, out);
}

/// Last `n` lines (log output of a child can be long; agents need the end).
pub fn tail(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Strips the `\\?\` prefix Windows adds to canonical paths (agents and humans copy paths).
pub fn plain_path(p: &Path) -> String {
    let s = p.display().to_string();
    s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
}

/// Runs `command args` as a child and wraps its human output in a JSON envelope:
/// `{"command","ok","exit_code","stdout","stderr", ...extra}`.
pub fn envelope(command: &str, args: &[String], extra: Value) -> i32 {
    let mut all = vec![command.to_string()];
    all.extend(args.iter().cloned());
    match run_self(&all, None) {
        Ok(c) => {
            let mut v = json!({
                "command": command,
                "ok": c.code == 0,
                "exit_code": c.code,
                "stdout": c.stdout.trim_end(),
                "stderr": tail(&c.stderr, 40),
            });
            if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            print_json(&v);
            c.code
        }
        Err(e) => {
            print_json(&json_error(command, &e));
            EXIT_USAGE
        }
    }
}

/// Writes `text` to `path` through a temporary file in the same folder and a rename: a crash or a full disk leaves the
/// old file, never a truncated one.
pub fn write_atomic(path: &std::path::Path, text: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.spark-tmp", std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(text)?;
        f.sync_all()
    });
    let r = written.and_then(|()| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        let mut a: Vec<String> = ["x", "--json", "--out", "p.png", "y"].iter().map(|s| s.to_string()).collect();
        assert!(take_flag(&mut a, "--json"));
        assert!(!take_flag(&mut a, "--json"));
        assert_eq!(take_value(&mut a, "--out").unwrap().as_deref(), Some("p.png"));
        assert_eq!(a, ["x", "y"]);
        let mut b: Vec<String> = vec!["--out".into()];
        assert!(take_value(&mut b, "--out").is_err());
        assert_eq!(tail("a\nb\nc", 2), "b\nc");
    }

    #[test]
    fn the_walk_does_not_follow_a_link_to_a_parent() {
        let dir = std::env::temp_dir().join(format!("spark-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("main.luau"), "").unwrap();
        std::fs::write(dir.join("src/a.luau"), "").unwrap();
        let link = dir.join("src").join("loop");
        #[cfg(windows)]
        let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&dir).output().is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(&dir, &link).is_ok();
        assert!(made, "cannot make the link");
        let mut out = Vec::new();
        walk_files(&dir, &|_| true, &|_, n| n.ends_with(".luau"), &mut out);
        assert_eq!(out, vec![dir.join("main.luau"), dir.join("src").join("a.luau")]);
        // A junction is removed as a link (its target stays).
        #[cfg(windows)]
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hung_child_is_stopped_after_the_limit() {
        #[cfg(windows)]
        let cmd = {
            let mut c = Command::new("ping");
            c.args(["-n", "60", "127.0.0.1"]);
            c
        };
        #[cfg(not(windows))]
        let cmd = {
            let mut c = Command::new("sleep");
            c.arg("60");
            c
        };
        let started = std::time::Instant::now();
        let c = run_limited(cmd, Some(std::time::Duration::from_millis(300))).unwrap();
        assert!(c.timed_out && c.code != 0, "{}", c.stderr);
        assert!(c.stderr.contains("stopped after"), "{}", c.stderr);
        assert!(started.elapsed() < std::time::Duration::from_secs(20), "it waited for the child");
    }
}
