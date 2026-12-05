//! `scene.load`, `scene.save` and `spawn("x.prefab", props)`: levels and prefabs (docs/SCENE_FORMAT.md, ADR 0003).
//!
//! ```lua
//! local roots = scene.load("levels/arena.scene", { replace = true })
//! local door = spawn("prefabs/door.prefab", { position = vec3(4, 0, -2) })
//! scene.save("levels/arena.scene")
//! ```
//!
//! Paths are game-relative and stay inside the game folder, like every other file API. Reading works from a packed
//! (shipped) game; writing does not: `scene.save` is for games run from their folder.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use mlua::{Lua, Table, Value};
use spark_scene::{FsLoader, finish_replacing, load_scene_staged, save_scene_as, spawn_prefab};

use crate::convert::*;
use crate::types::{Obj, apply_props};

/// The level name after `scene.restore` (no file can have it).
pub(crate) const RESTORED: &str = "<scene.restore>";

/// True for the first argument of `spawn` that names a prefab file.
pub(crate) fn is_prefab_path(s: &str) -> bool {
    s.to_ascii_lowercase().ends_with(".prefab")
}

/// Runs `f` with the prefab files of the game folder of `world`: parsed once and read again when the file on disk
/// changes (a nested prefab is a file of its own, so it is watched like the others).
fn with_files<R>(lua: &Lua, f: impl FnOnce(&mut spark_core::World, &mut FsLoader) -> LuaResult<R>) -> LuaResult<R> {
    if lua.app_data_ref::<RefCell<FsLoader>>().is_none() {
        lua.set_app_data(RefCell::new(FsLoader::new(PathBuf::new(), true)));
    }
    let cell = lua.app_data_ref::<RefCell<FsLoader>>().ok_or_else(|| rt("scene: prefab cache is not available"))?;
    let mut files = cell.try_borrow_mut().map_err(|_| rt("scene: prefab files are busy (nested call)"))?;
    with(lua, |w| {
        files.set_root(&w.assets.root);
        f(w, &mut files)
    })
}

/// Hot reload of prefabs: when a prefab file that this game read (a prefab it spawned or that a scene it loaded uses,
/// directly or through other prefabs) changed on disk, the live instances that depend on it are rebuilt in place.
/// Errors are logged and the previous instances keep running. Nothing happens until the game read a prefab.
pub(crate) fn reload_prefabs(lua: &Lua) -> LuaResult<()> {
    if lua.app_data_ref::<RefCell<FsLoader>>().is_none() {
        return Ok(());
    }
    let report = with_files(lua, |w, files| Ok(crate::untimed(|| spark_scene::reload_prefabs(w, files))))?;
    if !report.files.is_empty() {
        log::info!("prefab reloaded: {} ({} instance(s) rebuilt)", report.files.join(", "), report.instances.len());
    }
    for m in &report.warnings {
        log::warn!("prefab reload: {m}");
    }
    for m in &report.errors {
        log::error!("prefab reload: {m}");
    }
    Ok(())
}

fn want_scene(what: &str, path: &str) -> LuaResult<()> {
    if path.to_ascii_lowercase().ends_with(".scene") {
        return Ok(());
    }
    let hint = if is_prefab_path(path) {
        if what == "scene.load" { " (a prefab is created with spawn(\"x.prefab\"))" } else { " (prefabs are written by the editor)" }
    } else {
        ""
    };
    Err(rt(format!("{what}: '{path}' must be a .scene file{hint}")))
}

fn load_opts(opts: Option<Table>) -> LuaResult<bool> {
    let mut replace = false;
    let Some(t) = opts else { return Ok(replace) };
    for pair in t.pairs::<String, Value>() {
        let (k, v) = pair?;
        match k.as_str() {
            "replace" => replace = to_bool(&v, "scene.load option 'replace'")?,
            _ => return Err(rt(format!("scene.load: unknown option '{k}' (allowed: replace)"))),
        }
    }
    Ok(replace)
}

/// `spawn("x.prefab", props?)`: `second` is the props table (the material slot of `spawn` has no meaning for a prefab).
pub(crate) fn spawn_prefab_call(lua: &Lua, path: &str, second: Value, third: Option<Table>) -> LuaResult<Obj> {
    let props = match (second, third) {
        (Value::Nil, props) => props,
        (Value::Table(t), None) => Some(t),
        (other, _) => {
            return Err(rt(format!(
                "spawn(\"{path}\", props): a prefab takes a table of properties as its second argument, got {}",
                other.type_name()
            )));
        }
    };
    with_files(lua, |w, files| {
        // Reading the prefab and loading its models is file work: it does not count as script time (the watchdog).
        let (root, warnings) = crate::untimed(|| spawn_prefab(w, path, files)).map_err(|e| rt(format!("spawn(\"{path}\"): {e}")))?;
        for m in warnings {
            log::warn!("spawn(\"{path}\"): {m}");
        }
        if let Err(e) = apply_props(w, root, props) {
            w.scene.destroy(root);
            return Err(e);
        }
        Ok(Obj(root))
    })
}

/// Writes `text` to `path` through a temp file and a rename, so a crash leaves the old file or the new one.
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create '{}': {e}", dir.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let err = |e: std::io::Error| format!("cannot write '{}': {e}", tmp.display());
    let mut f = std::fs::File::create(&tmp).map_err(err)?;
    f.write_all(text.as_bytes()).map_err(err)?;
    f.sync_all().map_err(err)?;
    drop(f);
    std::fs::rename(&tmp, path).map_err(|e| format!("cannot write '{}': {e}", path.display()))
}

/// The objects of the old level: their scripts get `on_destroy` while the objects still exist, then they go.
fn leave(lua: &Lua, replaced: Vec<spark_core::ObjectId>) -> LuaResult<()> {
    let mut said = Ok(());
    for &oid in &replaced {
        if let Err(e) = crate::object_scripts::before_destroy(lua, oid) {
            said = said.and(Err(e));
        }
    }
    // The old level goes in any case: it has no node ids any more.
    with(lua, |w| {
        finish_replacing(w, replaced);
        Ok(())
    })?;
    said
}

pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let scene = lua.create_table()?;
    scene.set(
        "load",
        lua.create_function(|lua, (path, opts): (String, Option<Table>)| {
            want_scene("scene.load", &path)?;
            let replace = load_opts(opts)?;
            let loaded = with_files(lua, |w, files| {
                // A level may load many models: like `Model.load`, that time is not charged to the script watchdog.
                crate::untimed(|| {
                    let file = files.read(&path).map_err(|e| rt(format!("scene.load: {e}")))?;
                    let loaded = load_scene_staged(w, &file, files, replace).map_err(|e| rt(format!("scene.load(\"{path}\"): {e}")))?;
                    w.note_scene_loaded(&path, replace);
                    Ok(loaded)
                })
            })?;
            leave(lua, loaded.replaced)?;
            for m in &loaded.warnings {
                log::warn!("scene.load(\"{path}\"): {m}");
            }
            Ok(loaded.roots.into_iter().map(Obj).collect::<Vec<_>>())
        })?,
    )?;
    scene.set(
        "save",
        lua.create_function(|lua, path: String| {
            want_scene("scene.save", &path)?;
            if spark_core::vfs::is_packed() {
                return Err(rt(format!(
                    "scene.save(\"{path}\"): a packed game (spark build) cannot write its own files; scene.save works when the game runs from its folder"
                )));
            }
            // What object scripts changed in their props goes into the file too.
            crate::object_scripts::store_props(lua)?;
            let saved = with_files(lua, |w, files| {
                let full = w.assets.resolve(&path).map_err(|e| rt(format!("scene.save: {e}")))?;
                // The name and comment of the file that is being replaced stay.
                let old = files.read(&path).ok();
                let (name, comment) = old.map(|f| (f.name, f.comment)).unwrap_or_default();
                let saved = save_scene_as(w, files, &name, &comment).map_err(|e| rt(format!("scene.save(\"{path}\"): {e}")))?;
                // The durable write (fsync) can take long on a busy disk; it is not a script that hangs.
                crate::untimed(|| write_atomic(&full, &saved.text)).map_err(|e| rt(format!("scene.save(\"{path}\"): {e}")))?;
                Ok(saved)
            })?;
            for m in &saved.warnings {
                log::warn!("scene.save(\"{path}\"): {m}");
            }
            Ok(saved.warnings)
        })?,
    )?;
    scene.set(
        "snapshot",
        lua.create_function(|lua, ()| {
            crate::object_scripts::store_props(lua)?;
            let saved =
                with_files(lua, |w, files| save_scene_as(w, files, "snapshot", &[]).map_err(|e| rt(format!("scene.snapshot: {e}"))))?;
            for m in &saved.warnings {
                log::warn!("scene.snapshot: {m}");
            }
            Ok(saved.text)
        })?,
    )?;
    scene.set(
        "restore",
        lua.create_function(|lua, text: String| {
            let loaded = with_files(lua, |w, files| {
                crate::untimed(|| {
                    let file = spark_scene::parse(&text).map_err(|e| rt(format!("scene.restore: {e}")))?;
                    let loaded = load_scene_staged(w, &file.file, files, true).map_err(|e| rt(format!("scene.restore: {e}")))?;
                    // The world is no scene file any more: the editor must not apply edits of one to it.
                    w.note_scene_loaded(RESTORED, true);
                    Ok(loaded)
                })
            })?;
            leave(lua, loaded.replaced)?;
            for m in &loaded.warnings {
                log::warn!("scene.restore: {m}");
            }
            Ok(loaded.roots.into_iter().map(Obj).collect::<Vec<_>>())
        })?,
    )?;
    g.set("scene", scene)?;
    Ok(())
}
