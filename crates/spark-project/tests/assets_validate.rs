//! RND-AUTOFIX: an invalid asset corpus never reaches the packer.
//!
//! `spark assets --validate` is the one call that says whether a game may be packed, so this test builds the clean
//! corpus `spark assets --update` writes (a main script, a scene that names a texture by path and by id, and the
//! assets themselves), then plants one defect at a time on a fresh copy of it and asserts the report names that
//! defect exactly once - in the right file, and for a cache row on the right line - and nothing else. The set of
//! codes a report holds is the set of defects planted, so a class fires exactly when it is planted.
//!
//! A planting that only edits a source file runs the update again afterwards, the way an author would: the cache is
//! then what `spark assets --update` would write, and the only defect left for the validator is the planted one.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use spark_project::assets::validate::{self, Finding, Report};
use spark_project::assets::{self, AssetGuid, GuidStore, Registry};

/// The main script: two references, both of them valid. It does not name `assets/hero.png`: that file is the one
/// the missing-file defect deletes, and a second reference to it would make that class fire twice.
const MAIN_CODE: &[u8] = b"-- the corpus of crates/spark-project/tests/assets_validate.rs
local level = scene.load('scenes/level.scene')
local floor = Texture.load('assets/tiles.png')
";
const MAIN: &str = "main.luau";
const SCENE: &str = "scenes/level.scene";
const HERO: &str = "assets/hero.png";
const TILES: &str = "assets/tiles.png";

/// The registry and the import cache, as `spark assets --update` names them.
const REGISTRY_FILE: &str = assets::REGISTRY_FILE;
const CACHE_FILE: &str = assets::IMPORT_CACHE_FILE;

/// A sha256 no file of the corpus has: 64 lowercase hex digits, so the cache row is well formed but wrong.
const STALE_SHA: &str = "0f1e2d3c4b5a69780f1e2d3c4b5a69780f1e2d3c4b5a69780f1e2d3c4b5a6978";

/// A `guid:` reference no cache row (and no registry row) knows.
const UNKNOWN_GUID: &str = "guid:0badc0de0badc0de0badc0de0badc0de";

/// The scene of the corpus: the hero texture named by path and by its stable id, a second texture, plus `extra`.
fn scene_text(extra: &str) -> String {
    let hero = AssetGuid::from_path(HERO).reference();
    format!("# level one: the hero texture named both ways\ntexture = \"{HERO}\"\nhero = \"{hero}\"\ntiles = \"{TILES}\"\n{extra}")
}

/// Makes the registry and the import cache exactly as `spark assets --update` would.
fn update(dir: &Path) {
    let scan = assets::scan(dir).expect("scan the corpus");
    let (registry, _) = assets::reconcile(&Registry::default(), &scan);
    registry.save(dir).expect("write spark.assets.toml");
    let mut store = GuidStore::load(dir).expect("read spark.import_cache");
    for entry in &scan {
        store.register(&entry.path, Some(entry.sha256.clone()));
    }
    store.save().expect("write spark.import_cache");
}

/// A game folder with `files`, its registry and its import cache already written by an update.
fn game(files: &[(&str, &[u8])]) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("spark-assets-validate-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    for (rel, bytes) in files {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a corpus file has a folder")).expect("create the corpus folder");
        std::fs::write(path, bytes).expect("write a corpus file");
    }
    update(&dir);
    dir
}

/// A fresh copy of the clean corpus.
fn corpus() -> PathBuf {
    let scene = scene_text("");
    game(&[(MAIN, MAIN_CODE), (SCENE, scene.as_bytes()), (HERO, b"hero texture bytes"), (TILES, b"tiles texture bytes")])
}

/// One defect a game author can plant by hand.
#[derive(Clone, Copy, Debug)]
enum Defect {
    /// `spark.import_cache` records a sha256 the file does not have.
    StaleCache,
    /// `assets/hero.png` was deleted and its cache row stayed.
    MissingFile,
    /// A scene names `guid:<32 hex>` that no cache row knows.
    UnknownGuid,
    /// `spark.assets.toml` calls the texture an audio file.
    WrongKind,
    /// Two cache rows claim one guid.
    DuplicateGuid,
    /// A scene names `assets/gone.png`, which does not exist.
    MissingPath,
}

/// The 1-based line of `file` that contains `needle`.
fn line_of(dir: &Path, file: &str, needle: &str) -> u32 {
    let text = std::fs::read_to_string(dir.join(file)).expect("read the file the finding is in");
    let line = text.lines().position(|line| line.contains(needle)).expect("the planted text is in the file");
    u32::try_from(line + 1).expect("a file has fewer lines than a u32")
}

/// Appends one line to `file`.
fn append(dir: &Path, file: &str, line: &str) {
    let path = dir.join(file);
    let mut text = std::fs::read_to_string(&path).expect("read the file to plant a reference in");
    text.push_str(line);
    text.push('\n');
    std::fs::write(&path, text).expect("write the file with the planted reference");
}

/// Plants `defect` in `dir`, by hand, the way an author (or a broken tool) would.
fn plant(dir: &Path, defect: Defect) {
    match defect {
        Defect::StaleCache => {
            let cache = dir.join(CACHE_FILE);
            let text = std::fs::read_to_string(&cache).expect("read spark.import_cache");
            let mut out = String::new();
            let mut rewritten = false;
            for line in text.lines() {
                if line.split('\t').nth(1) == Some(HERO) {
                    let fields: Vec<&str> = line.split('\t').collect();
                    assert_eq!(fields.len(), 3, "a cache row is a guid, a path and a sha256: {line:?}");
                    writeln!(out, "{}\t{}\t{STALE_SHA}", fields[0], fields[1]).expect("write a cache line");
                    rewritten = true;
                } else {
                    writeln!(out, "{line}").expect("write a cache line");
                }
            }
            assert!(rewritten, "the cache has a row for {HERO}: {text}");
            std::fs::write(&cache, out).expect("write spark.import_cache");
        }
        Defect::MissingFile => {
            std::fs::remove_file(dir.join(HERO)).expect("delete assets/hero.png");
        }
        Defect::UnknownGuid => {
            append(dir, SCENE, &format!("unknown = \"{UNKNOWN_GUID}\""));
            update(dir); // the scene was edited: the cache is what the next --update writes
        }
        Defect::WrongKind => {
            let registry = dir.join(REGISTRY_FILE);
            let text = std::fs::read_to_string(&registry).expect("read spark.assets.toml");
            let mut out = String::new();
            let mut hero_row = false;
            let mut rewritten = false;
            for line in text.lines() {
                if line.starts_with("[[asset]]") {
                    hero_row = false;
                } else if line.starts_with("path = ") {
                    hero_row = line.contains(HERO);
                } else if hero_row && line.starts_with("kind = ") {
                    out.push_str("kind = \"audio\"\n");
                    rewritten = true;
                    continue;
                }
                writeln!(out, "{line}").expect("write a registry line");
            }
            assert!(rewritten, "the registry has a kind for {HERO}: {text}");
            std::fs::write(&registry, out).expect("write spark.assets.toml");
        }
        Defect::DuplicateGuid => {
            let cache = dir.join(CACHE_FILE);
            let text = std::fs::read_to_string(&cache).expect("read spark.import_cache");
            let mut out = String::new();
            let mut duplicated = false;
            for line in text.lines() {
                writeln!(out, "{line}").expect("write a cache line");
                if !duplicated && line.split('\t').nth(1) == Some(HERO) {
                    let fields: Vec<&str> = line.split('\t').collect();
                    assert_eq!(fields.len(), 3, "a cache row is a guid, a path and a sha256: {line:?}");
                    // One guid, a second path: two rows claim the same asset.
                    writeln!(out, "{}\tassets/hero-old.png\t{}", fields[0], fields[2]).expect("write a cache line");
                    duplicated = true;
                }
            }
            assert!(duplicated, "the cache has a row for {HERO}: {text}");
            std::fs::write(&cache, out).expect("write spark.import_cache");
        }
        Defect::MissingPath => {
            append(dir, SCENE, "missing = \"assets/gone.png\"");
            update(dir); // the scene was edited: the cache is what the next --update writes
        }
    }
}

/// The one finding whose code is `code`.
fn only<'a>(report: &'a Report, code: &str) -> &'a Finding {
    let found: Vec<&Finding> = report.findings.iter().filter(|finding| finding.code == code).collect();
    assert_eq!(found.len(), 1, "the report names {code} exactly once:\n{report:#?}");
    found[0]
}

#[test]
fn an_invalid_asset_never_reaches_the_packer() {
    // 1. The clean corpus is clean before the validator is asked: every reference of it resolves, by path and by id.
    let clean = corpus();
    let scan = assets::scan(&clean).expect("scan the clean corpus");
    let registry = Registry::load(&clean).expect("read the clean registry");
    let store = GuidStore::load(&clean).expect("read the clean import cache");
    let cache: Vec<(AssetGuid, String)> = store.entries().map(|(guid, entry)| (guid, entry.path.clone())).collect();
    let identity = assets::identity_index(Some(&registry), Some(&cache));
    let references = assets::references_with_identity(&clean, &scan, Some(&registry), &identity).expect("read the clean references");
    assert_eq!(references.len(), 5, "the corpus names its assets five times:\n{references:#?}");
    for reference in &references {
        assert!(reference.resolved.is_some(), "every reference of the clean corpus resolves:\n{reference:#?}");
    }

    // It then validates in one call, with a summary of what was read, and says the same thing twice.
    let report = validate::validate(&clean).expect("a clean corpus validates");
    assert!(report.ok(), "a clean corpus has no error-severity finding:\n{report:#?}");
    assert!(report.findings.is_empty(), "a clean corpus has no finding:\n{report:#?}");
    assert!(
        report.cache_rows > 0 && report.registry_rows > 0 && report.references > 0,
        "one call counts the rows and references it read:\n{report:#?}"
    );
    assert_eq!(validate::validate(&clean).expect("a second run validates"), report, "two runs print the same report");
    let _ = std::fs::remove_dir_all(&clean);

    // 2. One defected copy per class: the report names exactly the planted class, and no other.
    let planted = |defect: Defect, expected: &[&'static str]| -> (PathBuf, Report) {
        let dir = corpus();
        plant(&dir, defect);
        let report = validate::validate(&dir).expect("a planted corpus still validates");
        let found: BTreeSet<&'static str> = report.findings.iter().map(|finding| finding.code).collect();
        let wanted: BTreeSet<&'static str> = expected.iter().copied().collect();
        assert_eq!(found, wanted, "planting {defect:?} must produce exactly {wanted:?}:\n{report:#?}");
        assert!(!report.ok(), "planting {defect:?} makes the corpus invalid:\n{report:#?}");
        for finding in &report.findings {
            assert!(!finding.cause.is_empty(), "every finding says what is wrong:\n{finding:#?}");
            assert!(!finding.repair.is_empty(), "every finding says how to repair it:\n{finding:#?}");
        }
        (dir, report)
    };

    // (a) A cache row whose sha256 is not the file's.
    let (dir, report) = planted(Defect::StaleCache, &[validate::CODE_CACHE_STALE]);
    let stale = only(&report, validate::CODE_CACHE_STALE);
    assert_eq!(stale.file, CACHE_FILE, "the stale row is in the import cache");
    assert_eq!(stale.line, Some(line_of(&dir, CACHE_FILE, HERO)), "the finding is on the row of that file");
    let scan = assets::scan(&dir).expect("scan the corpus");
    let hero = scan.iter().find(|entry| entry.path == HERO).expect("hero.png is still there");
    assert_ne!(hero.sha256, STALE_SHA, "the planted hash is not the file's, so the row is stale");
    let _ = std::fs::remove_dir_all(&dir);

    // (b) A cache row whose file is gone; the scene's path reference to it is broken by the same deletion.
    let (dir, report) = planted(Defect::MissingFile, &[validate::CODE_CACHE_FILE_MISSING, validate::CODE_PATH_MISSING]);
    let missing = only(&report, validate::CODE_CACHE_FILE_MISSING);
    assert_eq!(missing.file, CACHE_FILE, "the row that lost its file is in the import cache");
    assert_eq!(missing.line, Some(line_of(&dir, CACHE_FILE, HERO)), "the finding is on the row of that file");
    let broken = only(&report, validate::CODE_PATH_MISSING);
    assert_eq!(broken.file, SCENE, "the path reference that lost its file is in the scene");
    assert_eq!(broken.line, Some(line_of(&dir, SCENE, HERO)), "the finding is on the line that names the file");
    let _ = std::fs::remove_dir_all(&dir);

    // (c) A guid: reference no cache row knows.
    let (dir, report) = planted(Defect::UnknownGuid, &[validate::CODE_GUID_UNKNOWN]);
    let unknown = only(&report, validate::CODE_GUID_UNKNOWN);
    assert_eq!(unknown.file, SCENE, "the unknown id is named by the scene");
    assert_eq!(unknown.line, Some(line_of(&dir, SCENE, UNKNOWN_GUID)), "the finding is on the line that names the id");
    let _ = std::fs::remove_dir_all(&dir);

    // (d) A registry row whose kind is not the kind of its extension.
    let (dir, report) = planted(Defect::WrongKind, &[validate::CODE_KIND_MISMATCH]);
    let mismatch = only(&report, validate::CODE_KIND_MISMATCH);
    assert_eq!(mismatch.file, REGISTRY_FILE, "the wrong kind is in the registry");
    assert!(mismatch.cause.contains("hero.png"), "the finding names the row it is about:\n{mismatch:#?}");
    // Registry::parse re-derives the kind from the extension, so the planted kind lives in the toml text alone.
    let text = std::fs::read_to_string(dir.join(REGISTRY_FILE)).expect("read spark.assets.toml");
    let hero_row = text.split("[[asset]]").find(|row| row.contains(HERO)).expect("the hero row is in the registry");
    assert!(hero_row.contains("kind = \"audio\""), "the registry now calls the texture an audio file:\n{hero_row}");
    let registry = Registry::load(&dir).expect("a registry with a wrong kind still parses");
    assert!(registry.id_of(HERO).is_some(), "the hero row still reads");
    let _ = std::fs::remove_dir_all(&dir);

    // (e) Two cache rows claiming one guid.
    let (dir, report) = planted(Defect::DuplicateGuid, &[validate::CODE_GUID_DUPLICATE]);
    let duplicate = only(&report, validate::CODE_GUID_DUPLICATE);
    assert_eq!(duplicate.file, CACHE_FILE, "the duplicate guid is in the import cache");
    let line = duplicate.line.expect("a duplicated cache row is reported on its line");
    let cache = std::fs::read_to_string(dir.join(CACHE_FILE)).expect("read spark.import_cache");
    let row = cache.lines().nth(line as usize - 1).expect("the reported line is in the import cache");
    let hero_guid = AssetGuid::from_path(HERO).hex();
    assert!(row.contains(&hero_guid), "line {line} of the import cache claims {hero_guid}: {row:?}");
    assert_eq!(cache.matches(&hero_guid).count(), 2, "two rows claim the guid:\n{cache}");
    let _ = std::fs::remove_dir_all(&dir);

    // (f) A path reference to a file that does not exist.
    let (dir, report) = planted(Defect::MissingPath, &[validate::CODE_PATH_MISSING]);
    let gone = only(&report, validate::CODE_PATH_MISSING);
    assert_eq!(gone.file, SCENE, "the reference to a missing file is in the scene");
    assert_eq!(gone.line, Some(line_of(&dir, SCENE, "assets/gone.png")), "the finding is on the line that names the file");
    let _ = std::fs::remove_dir_all(&dir);
}
