//! Asset references in a scene: `guid:<32 lowercase hex>` and the project path (the alias) name the same asset, so
//! both keep loading when the file is renamed; an old path-based scene registers its assets in the import cache at
//! load time and is written with `guid:` references once that cache is persisted, with no `format_version` change.

use std::path::{Path, PathBuf};

use spark_core::doc::{capture, instantiate};
use spark_core::{AssetGuid, Color, GuidStore, ImageData, TextureId, World};
use spark_scene::{ErrorKind, FORMAT_VERSION, FsLoader, load_scene, parse, to_string};

/// The asset the test level uses: a real PNG, because loading decodes it.
const WALL: &str = "tex/wall.png";

fn game_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("spark-scene-guid-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    ImageData::solid(Color::WHITE).save_png(&dir.join(WALL)).unwrap();
    dir
}

/// The stable id an asset gets from its project path (the import cache records the same one).
fn wall_guid() -> AssetGuid {
    AssetGuid::from_path(WALL)
}

/// A v2 scene whose material names the wall texture, by `reference` (a path or `guid:<hex>`).
fn scene_with(reference: &str) -> String {
    format!(
        "[scene]\nformat_version = {FORMAT_VERSION}\n\n[[node]]\nid = \"wall\"\nname = \"Wall\"\n\n\
         [node.mesh]\nprimitive = \"quad\"\n\n[node.material]\ntexture = \"{reference}\"\n"
    )
}

/// A world over the game folder (assets resolve relative to it).
fn world(root: &Path) -> World {
    let mut w = World::new();
    w.assets.root = root.to_path_buf();
    w.assets.confine = true;
    w
}

fn load(w: &mut World, root: &Path, text: &str) -> Result<(), String> {
    let file = parse(text).map_err(|e| e.to_string())?.file;
    let mut files = FsLoader::new(root, true);
    load_scene(w, &file, &mut files, true).map(|_| ()).map_err(|e| e.to_string())
}

/// The texture the "Wall" node's material holds.
fn wall_texture(w: &World) -> Option<TextureId> {
    w.scene.find("Wall").and_then(|node| w.scene[node].material.texture)
}

#[test]
fn a_guid_reference_and_its_path_alias_both_survive_a_rename() {
    let dir = game_dir("rename");
    // The project's import cache knows the asset (what `spark assets --update` records).
    let mut store = GuidStore::load(&dir).unwrap();
    store.persist(WALL).unwrap();
    store.save().unwrap();

    let by_guid = scene_with(&wall_guid().reference());
    let by_path = scene_with(WALL);

    let mut first = world(&dir);
    load(&mut first, &dir, &by_guid).unwrap_or_else(|e| panic!("a guid reference must load: {e}"));
    assert!(wall_texture(&first).is_some(), "the material names the wall texture");

    // Rename the file on disk: the id in the scene is what names the asset, not the path.
    std::fs::rename(dir.join(WALL), dir.join("tex/renamed-wall.png")).unwrap();

    let mut by_guid_again = world(&dir);
    load(&mut by_guid_again, &dir, &by_guid).unwrap_or_else(|e| panic!("a guid reference must still load after the rename: {e}"));
    assert!(wall_texture(&by_guid_again).is_some(), "the wall texture follows the renamed file");

    // A scene left path-based is not broken by the rename either: the path is the alias of the id it shares.
    let mut alias = world(&dir);
    load(&mut alias, &dir, &by_path).unwrap_or_else(|e| panic!("the path alias must still load after the rename: {e}"));
    assert!(wall_texture(&alias).is_some(), "the alias resolves to the renamed file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_path_reference_migrates_to_a_guid_reference_on_the_next_save() {
    let dir = game_dir("migrate");
    let text = scene_with(WALL);

    // 1. An old path-based v2 scene (no import cache) loads; the load registers the id in memory.
    let mut w = world(&dir);
    load(&mut w, &dir, &text).expect("an old path-based scene loads");
    assert!(wall_texture(&w).is_some(), "the texture loads from the path");
    assert_eq!(w.assets.guid_store().guid_of_path(WALL), Some(wall_guid()), "the load registered the id in memory");
    assert!(w.assets.persisted_guid_of(WALL).is_none(), "a path loaded now is not persisted in the cache");

    // 2. `spark assets --update` hashes the file and writes the import cache.
    w.assets.guid_store_mut().persist(WALL).unwrap();
    w.assets.save_import_cache().unwrap();

    // 3. The next save writes the reference as a GUID; the version does not change.
    let saved = to_string(&capture(&mut w)).unwrap();
    let wanted = format!("texture = \"{}\"", wall_guid().reference());
    assert!(saved.contains(&wanted), "the save must write {wanted}:\n{saved}");
    assert!(saved.contains(&format!("format_version = {FORMAT_VERSION}")), "the text stays v2:\n{saved}");

    // 4. The new text loads, and the reference is a plain string that round-trips byte for byte.
    let file = parse(&saved).unwrap().file;
    let material = file.nodes.iter().find(|n| n.id.as_str() == "wall").and_then(|n| n.component("material")).unwrap();
    assert_eq!(
        material.field("texture"),
        Some(&spark_reflect::Value::Asset(wall_guid().reference())),
        "the reader keeps `guid:` as one string, it does not turn it into a path"
    );
    let mut other = world(&dir);
    instantiate(&file, &mut other).unwrap();
    assert!(wall_texture(&other).is_some(), "the migrated text loads");
    assert_eq!(to_string(&file).unwrap(), saved, "a GUID reference is written back unchanged");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_malformed_guid_reference_is_rejected_where_an_asset_is_named() {
    // 32 lowercase hex digits are required: anything else would load as a file name.
    let bad = parse(&scene_with("guid:nothex")).expect_err("a malformed GUID reference is not a path");
    assert_eq!(bad.kind, ErrorKind::Invalid);
    assert_eq!(bad.line, Some(12), "the error points at the key: {bad}");
    assert!(bad.message.contains("a GUID reference is `guid:` and 32 lowercase hex digits"), "{bad}");

    // A prefab instance and a script name a file: a GUID reference means nothing there.
    let prefab = format!("[scene]\nformat_version = {FORMAT_VERSION}\n\n[[node]]\nid = \"a\"\nprefab = \"{}\"\n", wall_guid().reference());
    let bad = parse(&prefab).expect_err("a prefab is a path, not an asset reference");
    assert_eq!(bad.kind, ErrorKind::Invalid);
    assert_eq!(bad.line, Some(6), "{bad}");
    assert!(bad.message.contains("`prefab` is a file path"), "{bad}");

    let script = format!(
        "[scene]\nformat_version = {FORMAT_VERSION}\n\n[[node]]\nid = \"a\"\n\n[node.script]\npath = \"{}\"\n",
        wall_guid().reference()
    );
    let bad = parse(&script).expect_err("a script is a path, not an asset reference");
    assert_eq!(bad.kind, ErrorKind::Invalid);
    assert_eq!(bad.line, Some(8), "{bad}");
    assert!(bad.message.contains("the script `path` is a file path"), "{bad}");
}
