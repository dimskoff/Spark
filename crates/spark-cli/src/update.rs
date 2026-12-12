//! The preview keeps `spark update [version]` for compatibility but never runs a self-update.

use crate::util::{EXIT_FAILED, EXIT_USAGE};

pub fn run(args: &[String]) -> i32 {
    let args: Vec<&String> = args.iter().filter(|arg| arg.as_str() != "--self").collect();
    if args.len() > 1 || args.first().is_some_and(|arg| arg.starts_with('-')) {
        eprintln!("usage: spark update --self [version] (self-update is disabled in this preview)");
        return EXIT_USAGE;
    }
    eprintln!("spark update: self-update is disabled in this preview. No installer was downloaded or run.");
    eprintln!(
        "Build from source or install a published archive manually after checking its SHA-256. See https://github.com/dimskoff/Spark#install"
    );
    EXIT_FAILED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_keeps_usage_errors() {
        assert_eq!(run(&["--unknown".into()]), EXIT_USAGE);
        assert_eq!(run(&["v0.2.0".into(), "extra".into()]), EXIT_USAGE);
    }

    #[test]
    fn asset_names_match_the_desktop_gate() {
        let matrix = include_str!("../../../tools/release-matrix.toml");
        for asset in ["spark-windows-x64.zip", "spark-linux-x64.tar.gz", "spark-macos-arm64.tar.gz"] {
            let entry = format!("archive = \"{asset}\"");
            assert!(matrix.lines().any(|line| line == entry), "the desktop gate does not build {asset}");
        }
        let ps = include_str!("../../../install.ps1");
        assert!(ps.contains("spark-windows-x64.zip"));
        let sh = include_str!("../../../install.sh");
        assert!(sh.contains("spark-$os-$arch.tar.gz"));
    }
}
