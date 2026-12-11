//! Stable asset ids (GUID) and the import cache: two references to one asset are one copy, unloading is observable, and
//! renaming a file on disk does not break a scene.
//!
//! The sidecar text is `<Assets::root>/spark.import_cache`: a comment line, `version\t1`, then one asset per line,
//! `<32 hex guid>\t<relative/path>\t<sha256 hex or ->`, sorted by guid.

use std::path::{Path, PathBuf};

use spark_core::assets::guid::{AssetGuid, GuidEntry, GuidStore, IMPORT_CACHE_FILE, guid_of_reference, is_guid_reference};
use spark_core::{Assets, Color, ImageData, ImportStats};

const WALL: &str = "tex/wall.png";

/// The pixels the PNG of a color decodes to (the image is sRGB, so this is not the color's 0..1 value as bytes).
fn red() -> [u8; 4] {
    Color::RED.to_rgba8()
}

fn white() -> [u8; 4] {
    Color::WHITE.to_rgba8()
}

/// A fresh game folder with a real PNG under `tex/wall.png`.
fn game_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spark-asset-identity-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    ImageData::solid(Color::RED).save_png(&dir.join(WALL)).expect("write a png");
    dir
}

fn assets_in(dir: &Path) -> Assets {
    let mut assets = Assets::new();
    assets.root = dir.to_path_buf();
    assets
}

/// One triangle as a .glb (positions 0..36, indices 36..42), so a model can be loaded from a file.
fn triangle_glb() -> Vec<u8> {
    const JSON: &str = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
"buffers":[{"byteLength":44}],
"bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],
"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}]}"#;
    let mut bin = Vec::new();
    for point in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        for coordinate in point {
            bin.extend_from_slice(&coordinate.to_le_bytes());
        }
    }
    for index in [0u16, 1, 2] {
        bin.extend_from_slice(&index.to_le_bytes());
    }
    bin.extend_from_slice(&[0, 0]);
    let mut json = JSON.as_bytes().to_vec();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// Two references, one copy: the id reference and the path alias are the same asset, decoded once.
#[test]
fn two_references_to_one_file_are_one_copy() {
    let dir = game_dir("two-refs");
    let mut assets = assets_in(&dir);

    let guid = assets.register_asset(WALL).expect("register the wall");
    assert_eq!(guid, AssetGuid::from_path(WALL), "the id is the hash of the project path");
    assert_eq!(guid.to_string(), guid.hex());
    assert_eq!(guid.hex().len(), 32);
    assert_eq!(guid.reference(), format!("guid:{}", guid.hex()));
    assert!(is_guid_reference(&guid.reference()) && !is_guid_reference(WALL));
    assert_eq!(guid_of_reference(&guid.reference()), Some(guid));
    assert_eq!(guid_of_reference("guid:nothex"), None);
    assert_eq!(guid.hex().parse::<AssetGuid>(), Ok(guid), "a guid is its 32 hex digits");

    let by_guid = assets.load_texture_ref(&guid.reference()).expect("load by id");
    let by_path = assets.load_texture_ref(WALL).expect("load by path");
    assert_eq!(by_guid, by_path, "one asset, one handle");
    assert_eq!(assets.texture(by_guid).map(|image| image.pixel(0, 0)), Some(red()));
    assert_eq!(assets.import_stats(), ImportStats { decoded: 1, shared: 1, live: 1 }, "decoded once, shared once");

    // Every caller of the plain loader follows an id reference too (that is what makes the mesh, animation and
    // script call sites rename safe), and it is the same handle.
    assert_eq!(assets.load_texture(&guid.reference()).expect("load by id with the plain loader"), by_guid);
    assert_eq!(assets.import_stats(), ImportStats { decoded: 1, shared: 1, live: 1 }, "the plain loader is not counted");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Unloading a reference is visible: the pixels are gone, the path is forgotten, and a later load decodes again.
#[test]
fn unloading_a_reference_is_observable() {
    let dir = game_dir("unload");
    std::fs::write(dir.join("tri.glb"), triangle_glb()).expect("write a glb");
    let mut assets = assets_in(&dir);

    let texture = assets.load_texture_ref(WALL).expect("load the wall");
    assert_eq!(assets.texture(texture).map(|image| image.pixel(0, 0)), Some(red()));
    assert!(assets.unload_reference(WALL), "the reference loaded it");
    // `free_texture` keeps the id and its slot (the renderer draws it untextured), so the pixels are what changes.
    assert_eq!(assets.texture(texture).map(|image| image.pixel(0, 0)), Some(white()), "the pixels are gone");
    assert_eq!(assets.texture_path(texture), None, "the path mapping is forgotten");
    assert_eq!(assets.import_stats().live, 0);
    assert!(!assets.unload_reference(WALL), "nothing left to unload");

    let again = assets.load_texture_ref(WALL).expect("load the wall again");
    assert_ne!(again, texture, "a load after an unload is a new handle");
    assert_eq!(assets.texture(again).map(|image| image.pixel(0, 0)), Some(red()));
    assert_eq!(assets.import_stats().decoded, 2, "the file was decoded twice");
    assert_eq!(assets.import_stats().live, 1);

    // A model is dropped outright (`model(id)` is None afterwards).
    let model = assets.load_model_ref("tri.glb").expect("load the model");
    assert!(assets.model(model).is_some());
    assert_eq!(assets.import_stats().live, 2);
    assert!(assets.unload_reference("tri.glb"));
    assert!(assets.model(model).is_none(), "the model is gone");
    assert_eq!(assets.import_stats().live, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A rename on disk: the cache follows the sha256, and a `guid:` reference loads the moved file.
#[test]
fn a_rename_on_disk_does_not_break_the_reference() {
    let dir = game_dir("rename");

    // `spark assets --update`: hash the file, record it in the sidecar.
    let mut store = GuidStore::load(&dir).expect("no sidecar yet");
    assert_eq!(store.entries().count(), 0, "a missing sidecar is an empty store");
    let guid = store.persist(WALL).expect("persist the wall");
    assert_eq!(guid, AssetGuid::from_path(WALL));
    store.save().expect("write the sidecar");
    let first = std::fs::read(dir.join(IMPORT_CACHE_FILE)).expect("the sidecar exists");
    let text = String::from_utf8(first.clone()).expect("the sidecar is text");
    assert!(
        text.starts_with("# spark import cache: stable asset ids (GUID). Written by `spark assets --update`; safe to commit."),
        "{text}"
    );
    assert!(text.contains("\nversion\t1\n"), "{text}");
    assert_eq!(text.lines().count(), 3, "header, version, one asset:\n{text}");
    // The writer is canonical: a second save with no change writes the same bytes.
    store.save().expect("save again");
    assert_eq!(std::fs::read(dir.join(IMPORT_CACHE_FILE)).expect("still there"), first, "the sidecar does not churn");

    // Rename the file on disk.
    std::fs::create_dir_all(dir.join("props")).expect("make a folder");
    std::fs::rename(dir.join(WALL), dir.join("props/renamed-wall.png")).expect("rename");
    assert!(!dir.join(WALL).exists());

    // A fresh store finds it by the recorded sha256 and rewrites the entry in memory.
    let mut fresh = GuidStore::load(&dir).expect("read the sidecar");
    let resolved = fresh.resolve(&guid.reference()).expect("resolve after the rename");
    assert!(resolved.moved, "the file moved");
    assert_eq!(resolved.path, "props/renamed-wall.png");
    assert_eq!(fresh.entry(guid).map(|entry| entry.path.clone()), Some("props/renamed-wall.png".to_string()));

    // And a fresh engine loads the id reference without caring about the name.
    let mut assets = assets_in(&dir);
    let texture = assets.load_texture_ref(&guid.reference()).expect("a guid reference must load after a rename");
    assert_eq!(assets.texture(texture).map(|image| image.pixel(0, 0)), Some(red()));
    assert_eq!(assets.texture_path(texture).as_deref(), Some("props/renamed-wall.png"));
    // The alias the old scene used still loads: the path is resolved through the same entry.
    let mut alias = assets_in(&dir);
    let id = alias.load_texture_ref(WALL).expect("a path alias must still load after the rename");
    assert_eq!(alias.texture_path(id).as_deref(), Some("props/renamed-wall.png"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sidecar text: save -> parse gives the same entries, a malformed line is an error naming it, and a missing file
/// is an empty store.
#[test]
fn the_sidecar_round_trips_and_refuses_a_bad_line() {
    let dir = game_dir("sidecar");
    ImageData::solid(Color::RED).save_png(&dir.join("tex").join("props.png")).expect("write a png");

    let mut store = GuidStore::load(&dir).expect("empty");
    let wall = store.persist(WALL).expect("persist the wall");
    let props = store.persist("tex/props.png").expect("persist the props");
    assert_ne!(wall, props);
    store.save().expect("write");
    let loaded = GuidStore::load(&dir).expect("read back");
    let entries: Vec<(AssetGuid, GuidEntry)> = loaded.entries().map(|(guid, entry)| (guid, entry.clone())).collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries, store.entries().map(|(guid, entry)| (guid, entry.clone())).collect::<Vec<_>>(), "same entries");
    assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0), "sorted by guid");
    assert!(entries.iter().all(|(_, entry)| entry.sha256.as_deref().is_some_and(|sha| sha.len() == 64)));
    assert_eq!(loaded.guid_of_path(WALL), Some(wall));
    assert_eq!(loaded.guid_for_path(WALL), Some(wall));
    assert!(loaded.is_persisted(wall));
    assert_eq!(loaded.persisted_guid_of(WALL), Some(wall));

    // An entry without a sha256 is followed by its file name, and an ambiguous name is an error naming the guid.
    let text = format!("# a cache\nversion\t1\n{}\tgone/wall.png\t-\n", wall.hex());
    let mut by_name = GuidStore::from_text(&dir, &text).expect("parse");
    let moved = by_name.resolve(&wall.reference()).expect("one file has that name");
    assert!(moved.moved);
    assert_eq!(moved.path, WALL);
    ImageData::solid(Color::RED).save_png(&dir.join("elsewhere").join("wall.png")).expect("a second file with that name");
    let mut ambiguous = GuidStore::from_text(&dir, &text).expect("parse");
    let error = ambiguous.resolve(&wall.reference()).expect_err("two files have that name");
    assert!(error.contains(&wall.hex()) && error.contains("gone/wall.png"), "the error names the guid and the old path: {error}");

    // A malformed line is an error that names it (never a panic).
    let bad = format!("version\t1\n{}\ttex/wall.png\tnot-a-sha\n", wall.hex());
    let error = GuidStore::from_text(&dir, &bad).expect_err("a bad sha256 field");
    assert!(error.contains("line 2"), "the error names the line: {error}");
    let error = GuidStore::from_text(&dir, "version\t2\n").expect_err("a version this engine does not read");
    assert!(error.contains("line 1") && error.contains('2'), "{error}");
    std::fs::write(dir.join(IMPORT_CACHE_FILE), "version\t1\nnonsense\n").expect("write a bad sidecar");
    let error = GuidStore::load(&dir).expect_err("a malformed sidecar");
    assert!(error.contains("line 2") && error.contains(IMPORT_CACHE_FILE), "{error}");
    std::fs::remove_file(dir.join(IMPORT_CACHE_FILE)).expect("remove");
    assert!(GuidStore::load(&dir).expect("a missing sidecar is an empty store").is_empty());

    // An unknown id is an error that names it ...
    let mut assets = assets_in(&dir);
    let unknown = AssetGuid::from_path("nowhere.png");
    let error = assets.load_texture_ref(&unknown.reference()).expect_err("the cache does not know it");
    assert!(error.contains(&unknown.hex()) && error.contains("import cache"), "{error}");
    // ... and an entry whose file is gone names the id *and* the path it last meant (no panic).
    let missing = AssetGuid::from_path("gone/thing.png");
    let sidecar = format!("version\t1\n{}\tgone/thing.png\t{}\n", missing.hex(), "0".repeat(64));
    std::fs::write(dir.join(IMPORT_CACHE_FILE), sidecar).expect("write a sidecar for a gone file");
    let mut assets = assets_in(&dir);
    let error = assets.load_texture_ref(&missing.reference()).expect_err("the file is gone");
    assert!(
        error.contains(&missing.hex()) && error.contains("gone/thing.png"),
        "the error names the id and the path it last meant: {error}"
    );
    assert!(assets.load_texture_ref(&missing.reference()).is_err(), "and it stays an error, not a panic");
    let _ = std::fs::remove_dir_all(&dir);
}
