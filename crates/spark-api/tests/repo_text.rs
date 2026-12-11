//! Text files of the repository are plain UTF-8: no byte order mark and no double-encoded text.
//!
//! Both have happened here: a file read as Windows-1251 and written back as UTF-8 turns `·` into `В·`, `→` into
//! `в†’` and box-drawing characters into rows of `в”Ђ` (shown as is in the editor UI); a BOM in front of a source
//! file is harmless to rustc but breaks tools that compare the first bytes. This test keeps them out.
//! (It lives next to the other repository consistency test, `generated.rs`.)

use std::path::{Path, PathBuf};

/// Folders that are not sources (build output, version control, generated per-run files).
/// `.claude`: worktrees and settings of coding agents, not part of the repository.
const SKIP_DIRS: &[&str] = &["target", ".git", ".claude", "dist", "screenshots", "node_modules"];

/// Extensions of the text files that are checked.
const TEXT: &[&str] = &["rs", "toml", "md", "luau", "lua", "wgsl", "yml", "yaml", "json", "sh", "ps1", "txt", "scene", "prefab", "lock"];

/// What UTF-8 punctuation, arrows, box drawing, symbols and emoji look like after a Windows-1251 round trip: the lead
/// bytes `C2`, `C3`, `E2 80`, `E2 86`, `E2 94`, `E2 97`, `E2 9A` and `F0 9F` read as Cyrillic letters. None of these
/// pairs occurs in real Russian text (`Ђ`, `љ`, `џ` are Serbian letters; `в†`, `в”` and `Г—` are not words).
const DOUBLE_ENCODED: &[&str] = &["В·", "В°", "Г—", "вЂ", "в†", "в”", "в—", "вљ", "рџ"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !SKIP_DIRS.contains(&name.as_str()) {
                text_files(&path, out);
            }
        } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| TEXT.contains(&x)) {
            out.push(path);
        }
    }
}

#[test]
fn text_files_are_utf8_without_bom_or_double_encoding() {
    let root = root();
    let mut files = Vec::new();
    text_files(&root, &mut files);
    assert!(files.len() > 100, "the walk found the repository ({} files)", files.len());
    let this_file = Path::new(file!()).file_name().unwrap();
    let mut problems = Vec::new();
    for path in files {
        let rel = path.strip_prefix(&root).unwrap_or(&path).display().to_string().replace('\\', "/");
        let bytes = std::fs::read(&path).unwrap();
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            problems.push(format!("{rel}: starts with a UTF-8 byte order mark (save it as UTF-8 without BOM)"));
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            problems.push(format!("{rel}: is not valid UTF-8"));
            continue;
        };
        // This file spells the patterns out.
        if path.file_name() == Some(this_file) {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            if let Some(bad) = DOUBLE_ENCODED.iter().find(|p| line.contains(**p)) {
                problems.push(format!("{rel}:{}: double-encoded text ('{bad}...'): the file was re-saved through Windows-1251", n + 1));
                break;
            }
        }
    }
    assert!(problems.is_empty(), "{} file(s) need fixing:\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn the_double_encoding_patterns_are_what_a_cp1251_round_trip_makes() {
    // UTF-8 bytes of the characters the editor and the docs use, read as Windows-1251: each starts with a pattern.
    for (ch, seen) in
        [("·", "В·"), ("°", "В°"), ("×", "Г—"), ("–", "вЂ“"), ("…", "вЂ¦"), ("→", "в†’"), ("─", "в”Ђ"), ("○", "в—‹"), ("⚙", "вљ™")]
    {
        assert!(DOUBLE_ENCODED.iter().any(|p| seen.starts_with(p)), "{ch} -> {seen}");
    }
    // Ordinary Russian (and a word that happens to be valid UTF-8 when read back) is not flagged.
    for ok in ["Привет, мир", "Её дом", "в конце", "Версия 0.1 — альфа", "5 В · 2 А"] {
        assert!(!DOUBLE_ENCODED.iter().any(|p| ok.contains(p)), "{ok}");
    }
}
