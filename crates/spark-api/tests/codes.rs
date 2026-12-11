//! The `SPK-` registry cannot drift from the code that emits it.
//!
//! The emitters keep their literals (a `&'static str` in a hot error path), and this test walks the source files:
//! a literal that is not in the registry fails, and a registry entry that no emitter contains also fails. The scan
//! stops at `mod tests`, so an assertion in a test cannot keep a removed production code alive.
//!
//! ## Why a walk and not a list
//!
//! This scan used to be a hand-written list of eight files (`EMITTERS`). A file that was not on the list was
//! invisible until somebody remembered to add it, which is exactly how `crates/spark-cli/src/map_cmd.rs` shipped
//! emitting `SPK-1403` while this test stayed green. The walk covers `crates/*/src/**/*.rs` in sorted order, so a
//! new emitter file is guarded the moment it exists. `REGISTRY_FILE` is skipped because it *is* the registry:
//! counting its declarations as emissions would let a registered-but-never-emitted code satisfy the reverse check
//! on its own, and the reverse check is the half that stops a code from being invented without an emitter.
//!
//! ## The boundary
//!
//! Only Rust sources under `crates/*/src` may **emit** a code. Everything else — `tools/`, `examples/`, `docs/` —
//! may only **cite** one that already exists, and `a_cited_code_outside_crates_is_registered` fails on an unknown
//! literal there (so a doc cannot promise a code the engine never emits, and a Python e2e script cannot assert one).
//! Those trees are scanned through a text-extension list instead of byte by byte, because they also hold PNG goldens
//! and model binaries. A new top-level directory is outside the emitter walk by construction: it must be added to
//! `CITED_TREES` (or the walk, if it is a crate) to be guarded.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use spark_api::codes::{Surface, codes, lookup};

/// The declaration site: skipped by the emitter walk, since every code appears in it by definition.
const REGISTRY_FILE: &str = "crates/spark-api/src/codes.rs";

/// Trees that may cite a code but never emit one, and the file types worth reading in them.
const CITED_TREES: &[&str] = &["tools", "examples", "docs"];
const CITED_EXTENSIONS: &[&str] = &["py", "ps1", "sh", "rs", "luau", "lua", "toml", "md", "json", "txt"];

/// The repository root, independent of the working directory the test runs in.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A source file without its test module: only the code that ships emits a code.
fn production(text: &str) -> &str {
    text.rfind("\nmod tests").map_or(text, |at| &text[..at])
}

/// The `SPK-` literals in one source text: four digits (`SPK-1102`) or an uppercase mnemonic (`SPK-CAM-FOV`).
fn codes_in(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (at, _) in text.match_indices("SPK-") {
        let rest = &text[at + "SPK-".len()..];
        let end = rest.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')).unwrap_or(rest.len());
        let body = rest[..end].trim_end_matches('-');
        let numbered = body.len() == 4 && body.bytes().all(|b| b.is_ascii_digit());
        let mnemonic = body.len() > 4
            && body.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && body.contains('-')
            && body.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-');
        if numbered || mnemonic {
            found.push(&text[at..at + "SPK-".len() + body.len()]);
        }
    }
    found
}

/// The literals of `text` that the registry does not know. Every call on a real emitter comes back empty; the
/// synthetic file in `the_guard_catches_a_new_emitter_file` is what proves the check is not vacuous.
fn unregistered(text: &str) -> Vec<&str> {
    codes_in(production(text)).into_iter().filter(|code| lookup(code).is_none()).collect()
}

/// True for a repo-relative path the emitter walk must read: a Rust source under `crates/<crate>/src`, not the
/// registry itself. This is a rule and not a list so that a file which does not exist yet can be tested too:
/// `the_guard_catches_a_new_emitter_file` feeds it synthetic paths.
fn is_emitter_path(relative: &str) -> bool {
    relative.starts_with("crates/")
        && relative.contains("/src/")
        && relative.ends_with(".rs")
        && !relative.contains("/tests/")
        && !relative.contains("/target/")
        && relative != REGISTRY_FILE
}

/// Every `crates/*/src/**/*.rs` file with its text, sorted by path: deterministic, and free of tests, build output
/// and non-Rust files.
fn emitters() -> Vec<(String, String)> {
    let root = root();
    let mut files = Vec::new();
    for krate in entries(&root.join("crates")) {
        let src = krate.join("src");
        if !src.is_dir() {
            continue;
        }
        for path in rust_files(&src) {
            let relative = relative(&root, &path);
            if !is_emitter_path(&relative) {
                continue;
            }
            files.push((relative, read(&path)));
        }
    }
    // Sort the paths as text, not as `Path`: component order (`src/a/b.rs` before `src/a.rs`) is not the order a
    // reader of the failure message expects, and the walk must be stable whatever the directory listing returns.
    files.sort_by(|left, right| left.0.cmp(&right.0));
    files
}

/// The text files under `top` (repo-relative) that may cite a code, sorted by path.
fn cited_files(top: &str) -> Vec<(String, String)> {
    let root = root();
    let dir = root.join(top);
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut all = Vec::new();
    walk(&dir, &mut all);
    all.sort();
    all.retain(|path| path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| CITED_EXTENSIONS.contains(&ext)));
    all.into_iter().map(|path| (relative(&root, &path), read(&path))).collect()
}

/// The `.rs` files below `dir`, recursively, sorted.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.retain(|path| path.extension().is_some_and(|ext| ext == "rs"));
    files.sort();
    files
}

/// Every file below `dir`, recursively. Directory entries are sorted, so the result is stable across runs.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for path in entries(dir) {
        if path.is_dir() {
            walk(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The entries of `dir`, sorted, with a message that names the directory instead of a bare `io::Error`.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()))
        .map(|entry| entry.unwrap_or_else(|error| panic!("cannot read an entry of {}: {error}", dir.display())).path())
        .collect();
    paths.sort();
    paths
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

#[test]
fn every_emitted_code_is_registered_and_unique() {
    let mut listed = BTreeSet::new();
    for code in codes() {
        assert!(listed.insert(code.code()), "{} is listed twice", code.code());
    }

    let files = emitters();
    assert!(files.len() >= 100, "the walk found {} files under crates/*/src; it is not scanning the workspace", files.len());
    let mut emitted = BTreeSet::new();
    for (file, text) in &files {
        let unknown = unregistered(text);
        assert!(unknown.is_empty(), "{file} emits {}, which the registry does not know", unknown.join(", "));
        for code in codes_in(production(text)) {
            emitted.insert(code.to_string());
        }
    }
    for code in codes() {
        assert!(emitted.contains(code.code()), "{} is in the registry but no emitter has it", code.code());
    }
}

/// The exact public order. Adding a code is intentional: put it at the end of its range and extend this list.
const EXPECTED: &[&str] = &[
    "SPK-1000",
    "SPK-1001",
    "SPK-1002",
    "SPK-1003",
    "SPK-1004",
    "SPK-1005",
    "SPK-1006",
    "SPK-1007",
    "SPK-1008",
    "SPK-1100",
    "SPK-1101",
    "SPK-1102",
    "SPK-1103",
    "SPK-1104",
    "SPK-1105",
    "SPK-1106",
    "SPK-1107",
    "SPK-1108",
    "SPK-1109",
    "SPK-1110",
    "SPK-1111",
    "SPK-1112",
    "SPK-1200",
    "SPK-1300",
    "SPK-1400",
    "SPK-1401",
    "SPK-1402",
    "SPK-1403",
    "SPK-1404",
    "SPK-1405",
    "SPK-1406",
    "SPK-1407",
    "SPK-1408",
    "SPK-1501",
    "SPK-1502",
    "SPK-1601",
    "SPK-1602",
    "SPK-1603",
    "SPK-1604",
    "SPK-1605",
    "SPK-1700",
    "SPK-1701",
    "SPK-1702",
    "SPK-ANIM-NO-CLIP",
    "SPK-ANIM-NO-INSTANCE",
    "SPK-ANIM-PAUSED",
    "SPK-ANIM-SPEED-ZERO",
    "SPK-CAM-FOV",
    "SPK-CAM-OUTSIDE",
    "SPK-DIAG-UNKNOWN-OBJECT",
    "SPK-DOC-DUP-NODE",
    "SPK-DRAW-NOTHING",
    "SPK-HIER-ORPHAN",
    "SPK-MESH-NO-BOUNDS",
    "SPK-PHYS-BLOCKED",
    "SPK-PHYS-IDLE",
    "SPK-PHYS-NO-BODY",
    "SPK-PHYS-NO-GRAVITY",
    "SPK-PHYS-NO-IMPULSE",
    "SPK-PHYS-SLEEPING",
    "SPK-RENDER-ALPHA",
    "SPK-RENDER-CULLED",
    "SPK-RENDER-LOD",
    "SPK-SCRIPT-ERROR",
    "SPK-SCRIPT-NONE",
    "SPK-SCRIPT-REPLACED",
    "SPK-TRS-NONFINITE",
    "SPK-TRS-ZERO-SCALE",
    "SPK-VIS-HIDDEN",
    "SPK-VIS-PARENT-HIDDEN",
];

/// The documented range for a code. A new number in a known range keeps its surface; a new range must be added here.
fn range_surface(code: &str) -> Surface {
    match code.strip_prefix("SPK-").and_then(|n| n.parse::<u32>().ok()) {
        Some(1000..=1099) => Surface::Runtime,
        Some(1100..=1199) => Surface::Check,
        Some(1200..=1299) => Surface::SceneLoad,
        Some(1300..=1399) => Surface::Packages,
        Some(1400) => Surface::Cli,
        Some(1401) => Surface::Logs,
        Some(1402) => Surface::StateDiff,
        Some(1403) => Surface::Map,
        Some(1404..=1405) => Surface::Snapshot,
        Some(1406..=1408) => Surface::Cli,
        Some(1501) => Surface::Render,
        Some(1502) => Surface::Render,
        Some(1600..=1699) => Surface::Assets,
        Some(1700..=1799) => Surface::Mcp,
        Some(other) => panic!("{code}: SPK-{other} has no documented range"),
        None => Surface::Diagnose,
    }
}

#[test]
fn codes_are_stable_and_sorted() {
    let actual: Vec<&str> = codes().iter().map(|code| code.code()).collect();
    assert_eq!(actual.as_slice(), EXPECTED, "the registry is a stable, sorted contract: append in range, never renumber");

    for pair in EXPECTED.windows(2) {
        assert!(pair[0] < pair[1], "{} must sort before {}", pair[0], pair[1]);
    }
    for code in codes() {
        assert_eq!(lookup(code.code()), Some(*code), "{} must be found under its own literal", code.code());
        assert_eq!(code.surface(), range_surface(code.code()), "{} is outside its documented range", code.code());
        assert!(!code.title().is_empty() && !code.cause().is_empty() && !code.fix().is_empty(), "{} has an empty field", code.code());
    }
}

/// The walk covers the right files, in a stable order: the property that makes it a guard and not a snapshot.
#[test]
fn the_walk_is_sorted_and_covers_every_rust_source_under_crates() {
    let files = emitters();
    let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
    assert!(paths.windows(2).all(|pair| pair[0] < pair[1]), "the walk must be sorted and free of duplicates");
    assert_eq!(paths.len(), paths.iter().collect::<BTreeSet<_>>().len(), "the walk must not visit a file twice");
    for path in &paths {
        assert!(is_emitter_path(path), "{path} is not a Rust source under crates/<crate>/src");
    }
    assert!(paths.contains(&"crates/spark-script/src/names.rs"), "the walk misses a known emitter");
    assert!(!paths.contains(&REGISTRY_FILE), "the registry must not count as its own emitter");
}

/// The guard's seam, exercised without scratch files in the tree: a file that did not exist when the list was written.
#[test]
fn the_guard_catches_a_new_emitter_file() {
    let shipped = "pub fn fail() -> String { format!(\"SPK-9999: a command added after the list\") }";
    let test_module = "\nmod tests {\n    #[test]\n    fn keeps_its_own_code() { assert!(\"SPK-8888\"); }\n}\n";
    let added = format!("{shipped}\n{test_module}");

    assert!(lookup("SPK-9999").is_none(), "the red proof must use a code the registry does not list");
    assert_eq!(unregistered(&added), ["SPK-9999"], "the guard must reject a code the registry does not know");
    assert_eq!(codes_in(production(&added)), ["SPK-9999"], "only the shipped half of a file counts");
    assert!(unregistered("pub fn known() -> String { format!(\"SPK-1300: known\") }\n").is_empty(), "a registered literal passes");

    // A path that did not exist when the list was written: the rule, not an entry in a list, decides.
    assert!(is_emitter_path("crates/spark-cli/src/new_cmd.rs"), "a new file under crates/*/src must be scanned");
    for rejected in [
        "crates/spark-cli/tests/new.rs",
        "crates/spark-cli/src/target/new.rs",
        "crates/spark-cli/src/new.py",
        "tools/new.rs",
        REGISTRY_FILE,
    ] {
        assert!(!is_emitter_path(rejected), "{rejected} must not be read as an emitter");
    }
}

/// The other half of the boundary: a script, an example or a doc may cite a code, never invent one.
#[test]
fn a_cited_code_outside_crates_is_registered() {
    let mut scanned = 0usize;
    let mut cited = BTreeSet::new();
    for top in CITED_TREES {
        for (file, text) in cited_files(top) {
            scanned += 1;
            for code in codes_in(&text) {
                assert!(lookup(code).is_some(), "{file} cites {code}, which the registry does not know");
                cited.insert(code.to_string());
            }
        }
    }
    assert!(scanned > 0, "no script, example or doc was scanned; the boundary check is vacuous");
    assert!(cited.contains("SPK-1300"), "tools/e2e/packages.py asserts SPK-1300, but the scan did not reach it");
}

#[test]
fn unknown_lookup_returns_none() {
    for unknown in ["", "SPK-", "SPK-100", "SPK-9999", "SPK-1499", "SPK-1799", "SPK-CAM", "spk-1000", "SPK-1000 "] {
        assert_eq!(lookup(unknown), None, "{unknown:?} must not resolve to a code");
    }
}
