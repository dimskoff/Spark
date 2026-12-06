//! `spark update [vX.Y.Z]`: replaces this spark executable with a release from GitHub.
//! Windows runs `install.ps1` (PowerShell), Linux / macOS run `install.sh` (curl or wget + tar).

/// The installers are release assets (see release.yml): an update runs the script that was published with the release,
/// not whatever sits on the `main` branch at that moment.
const RELEASES: &str = "https://github.com/AcelateOrg/Spark/releases";

fn installer_url(version: Option<&str>, file: &str) -> String {
    match version {
        Some(v) => format!("{RELEASES}/download/{v}/{file}"),
        None => format!("{RELEASES}/latest/download/{file}"),
    }
}
const FROM_SOURCE: &str = "  git clone https://github.com/AcelateOrg/Spark.git && cd Spark && cargo build --release -p spark-cli";

/// Downloads the installer (curl or wget, whichever exists; the installer needs one of them too), then runs it. Not piped into
/// `sh`: a failed download would feed it nothing, which is a success.
fn unix_script(url: &str) -> String {
    format!(
        "set -eu; f=$(mktemp); trap 'rm -f \"$f\"' EXIT; \
         if command -v curl >/dev/null 2>&1; then curl -fsSL '{url}' -o \"$f\"; \
         elif command -v wget >/dev/null 2>&1; then wget -qO \"$f\" '{url}'; \
         else echo 'spark update: needs curl or wget' >&2; exit 1; fi; \
         if [ ! -s \"$f\" ]; then echo 'spark update: the installer is empty' >&2; exit 1; fi; \
         sh \"$f\""
    )
}

/// Parses `[version]` -> `Some("v0.2.0")`, `None` = latest. `Err` = usage error.
fn parse_version(args: &[String]) -> Result<Option<String>, ()> {
    match args {
        [] => Ok(None),
        [v] if v.starts_with('-') => Err(()),
        [v] if v.starts_with('v') => Ok(Some(v.clone())),
        [v] => Ok(Some(format!("v{v}"))),
        _ => Err(()),
    }
}

/// Release asset for this OS / CPU (must match tools/release-matrix.toml and the installers).
pub fn asset_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("spark-windows-x64.zip"),
        ("linux", "x86_64") => Some("spark-linux-x64.tar.gz"),
        ("macos", "aarch64") => Some("spark-macos-arm64.tar.gz"),
        _ => None,
    }
}

pub fn run(args: &[String]) -> i32 {
    let Ok(version) = parse_version(args) else {
        eprintln!("usage: spark update [version]   e.g. spark update, spark update v0.2.0");
        return crate::util::EXIT_USAGE;
    };
    let Ok(exe) = std::env::current_exe() else {
        eprintln!("spark update: cannot find the spark executable");
        return crate::util::EXIT_USAGE;
    };
    let exe =
        exe.canonicalize().ok().and_then(|p| p.to_str().map(|s| std::path::PathBuf::from(s.trim_start_matches(r"\\?\")))).unwrap_or(exe);
    let Some(bin) = exe.parent() else { return 1 };
    if exe.components().any(|c| c.as_os_str() == "target") {
        eprintln!("spark update: this spark was built from source ({}).", exe.display());
        eprintln!("Update it with:  git pull && cargo build --release -p spark-cli");
        return 1;
    }
    if asset_name().is_none() {
        eprintln!(
            "spark update: no prebuilt release for {} {} (prebuilt: Windows x64, Linux x64, macOS arm64); build from source:",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        eprintln!("{FROM_SOURCE}");
        return 1;
    }
    println!("spark update: current version {}", engine::VERSION);
    let install_ps1 = installer_url(version.as_deref(), "install.ps1");
    let install_sh = installer_url(version.as_deref(), "install.sh");
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &format!("irm {install_ps1} | iex")]);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", &unix_script(&install_sh)]);
        c
    };
    // The folder is already on PATH (or the user runs spark by full path): leave PATH alone.
    cmd.env("SPARK_BIN", bin).env("SPARK_NO_PATH", "1");
    if let Some(v) = version {
        cmd.env("SPARK_VERSION", v);
    }
    let shell = if cfg!(windows) { "powershell" } else { "sh" };
    match cmd.status() {
        Ok(s) if s.success() => 0,
        Ok(_) => {
            eprintln!("spark update: the installer failed (see above). Or build from source:\n{FROM_SOURCE}");
            1
        }
        Err(e) => {
            eprintln!("spark update: cannot start {shell}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(parse_version(&s(&[])), Ok(None));
        assert_eq!(parse_version(&s(&["0.2.0"])), Ok(Some("v0.2.0".into())));
        assert_eq!(parse_version(&s(&["v0.2.0"])), Ok(Some("v0.2.0".into())));
        assert!(parse_version(&s(&["--help"])).is_err());
        assert!(parse_version(&s(&["a", "b"])).is_err());
    }

    /// With the real shell, from local files (no network). On Windows only where `sh` is found (Git).
    #[test]
    fn a_failed_download_is_a_failed_update() {
        let dir = std::env::temp_dir().join(format!("spark-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in [("good.sh", "exit 0\n"), ("bad.sh", "exit 3\n"), ("empty.sh", "")] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let base = dir.to_string_lossy().replace('\\', "/");
        let run = |name: &str| {
            let url = format!("file:///{}/{name}", base.trim_start_matches('/'));
            std::process::Command::new("sh").args(["-c", &unix_script(&url)]).stderr(std::process::Stdio::null()).status()
        };
        let curl = std::process::Command::new("sh").args(["-c", "command -v curl >/dev/null"]).status();
        if !curl.is_ok_and(|s| s.success()) {
            eprintln!("skipping: no sh with curl");
            return;
        }
        assert!(run("good.sh").unwrap().success());
        for bad in ["bad.sh", "empty.sh", "missing.sh"] {
            assert!(!run(bad).unwrap().success(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installer_comes_from_the_release_not_main() {
        assert_eq!(installer_url(Some("v0.2.0"), "install.sh"), "https://github.com/AcelateOrg/Spark/releases/download/v0.2.0/install.sh");
        assert!(installer_url(None, "install.ps1").contains("/releases/latest/download/"));
        assert!(!installer_url(None, "install.sh").contains("raw.githubusercontent"));
    }

    #[test]
    fn asset_names_match_the_desktop_gate() {
        let matrix = include_str!("../../../tools/release-matrix.toml");
        for asset in ["spark-windows-x64.zip", "spark-linux-x64.tar.gz", "spark-macos-arm64.tar.gz"] {
            let entry = format!("archive = \"{asset}\"");
            assert!(matrix.lines().any(|line| line == entry), "the desktop gate does not build {asset}");
        }
        let release = include_str!("../../../.github/workflows/release.yml");
        assert!(release.contains("uses: ./.github/workflows/ci.yml") && release.contains("sha256sum -c"));
        let ps = include_str!("../../../install.ps1");
        assert!(ps.contains("spark-windows-x64.zip"));
        let sh = include_str!("../../../install.sh");
        assert!(sh.contains("spark-$os-$arch.tar.gz"));
    }
}
