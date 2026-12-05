//! Asynchronous loading for game code: `Texture.load_async(path)` and `Model.load_async(path)` return a `Loading` handle
//! (`ready`, `progress`, `error`, `cancel()`, `get()`) instead of stalling the frame.
//!
//! - Textures: a worker thread reads and decodes the file; the frame thread only uploads the finished image.
//! - Models: a worker reads and decodes the model; the frame thread publishes at most one prepared model per frame.
//! - At most [`MAX_WORKERS`] workers run at the same time; the rest wait in order.
//! - `cancel()` stops a job that has not finished (a worker already reading finishes quietly and its result is dropped).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use mlua::{Lua, UserData, UserDataFields, UserDataMethods, Value};
use spark_core::assets::PreparedModel;
use spark_core::{ImageData, ModelId, TextureId};

use crate::convert::*;
use crate::model::LuaModel;
use crate::types::LuaTexture;

/// Worker threads that decode at the same time.
pub const MAX_WORKERS: usize = 4;
const MAX_PENDING: usize = 256;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Texture,
    Model,
    /// A UTF-8 text file (`jobs.read_text`).
    Text,
}

/// The largest text file `jobs.read_text` reads.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct JobState {
    /// 0 queued, then the stages of the job, 1 when it is usable.
    progress: f32,
    done: bool,
    error: Option<String>,
    cancelled: bool,
    texture: Option<TextureId>,
    model: Option<ModelId>,
    text: Option<String>,
}

type Shared = Rc<RefCell<JobState>>;

enum Msg {
    /// The file was read (`0..1` of the work of the thread).
    Read,
    Image(ImageData),
    Text(String),
    Model(Box<PreparedModel>),
    Failed(String),
}

struct Job {
    state: Shared,
    kind: Kind,
    /// The path as the game wrote it.
    path: String,
    full: PathBuf,
    started: bool,
    finished_thread: bool,
    rx: Option<mpsc::Receiver<Msg>>,
    cancel: Arc<AtomicBool>,
    /// A decoded image waiting for the frame thread.
    image: Option<ImageData>,
    prepared: Option<Box<PreparedModel>>,
}

#[derive(Default)]
struct Loader {
    jobs: Vec<Job>,
}

type SharedLoader = RefCell<Loader>;

/// The handle a script holds.
pub struct LuaLoading {
    state: Shared,
    kind: Kind,
    path: String,
}

impl UserData for LuaLoading {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("ready", |_, this| {
            let s = this.state.borrow();
            Ok(s.done && s.error.is_none())
        });
        f.add_field_method_get("progress", |_, this| Ok(this.state.borrow().progress));
        f.add_field_method_get("failed", |_, this| Ok(this.state.borrow().error.is_some()));
        f.add_field_method_get("cancelled", |_, this| Ok(this.state.borrow().cancelled));
        f.add_field_method_get("error", |_, this| Ok(this.state.borrow().error.clone()));
        f.add_field_method_get("path", |_, this| Ok(this.path.clone()));
        f.add_field_method_get("kind", |_, this| {
            Ok(match this.kind {
                Kind::Texture => "texture",
                Kind::Model => "model",
                Kind::Text => "text",
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("cancel", |_, this, ()| {
            let mut s = this.state.borrow_mut();
            if s.done {
                return Ok(false);
            }
            s.cancelled = true;
            s.done = true;
            s.error = Some("cancelled".into());
            Ok(true)
        });
        m.add_method("get", |lua, this, ()| {
            let s = this.state.borrow();
            if let Some(e) = &s.error {
                return Err(rt(format!("loading '{}' failed: {e}", this.path)));
            }
            if !s.done {
                return Err(rt(format!(
                    "'{}' is still loading ({:.0} %): wait for `handle.ready` first, e.g. wait_until(function() return handle.ready end)",
                    this.path,
                    s.progress * 100.0
                )));
            }
            match (s.texture, s.model, &s.text) {
                (Some(t), _, _) => lua.create_userdata(LuaTexture(t)).map(Value::UserData),
                (_, Some(m), _) => lua.create_userdata(LuaModel(m)).map(Value::UserData),
                (_, _, Some(text)) => lua.create_string(text.as_bytes()).map(Value::String),
                _ => Err(rt("nothing was loaded")),
            }
        });
        m.add_meta_method(mlua::MetaMethod::ToString, |_, this, ()| {
            let s = this.state.borrow();
            let what = match (&s.error, s.done) {
                (Some(e), _) => format!("failed: {e}"),
                (None, true) => "ready".to_string(),
                (None, false) => format!("{:.0} %", s.progress * 100.0),
            };
            Ok(format!("Loading({}, {what})", this.path))
        });
    }
}

fn start(lua: &Lua, kind: Kind, path: String) -> mlua::Result<LuaLoading> {
    if path.contains('#') {
        return Err(rt(format!("load_async: '{path}' names a texture inside a model: load the model, then read its textures")));
    }
    // A stable asset id (`a0001`) names the file of spark.assets.toml.
    let path = with(lua, |w| crate::resolve_id(w, &path).map_err(rt))?;
    let full = with(lua, |w| w.assets.resolve(&path).map_err(|e| rt(format!("load_async: {e}"))))?;
    let state: Shared = Rc::default();
    let job = Job {
        state: state.clone(),
        kind,
        path: path.clone(),
        full,
        started: false,
        finished_thread: false,
        rx: None,
        cancel: Arc::new(AtomicBool::new(false)),
        image: None,
        prepared: None,
    };
    let loader = lua.app_data_ref::<SharedLoader>().ok_or_else(|| rt("load_async: not available here"))?;
    let mut loader = loader.borrow_mut();
    if loader.jobs.len() >= MAX_PENDING {
        return Err(rt(format!("load_async: {MAX_PENDING} jobs are pending; wait for an existing job")));
    }
    loader.jobs.push(job);
    Ok(LuaLoading { state, kind, path })
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data::<SharedLoader>(RefCell::new(Loader::default()));
    let globals = lua.globals();
    let texture: mlua::Table = globals.get("Texture")?;
    texture.set("load_async", lua.create_function(|lua, path: String| start(lua, Kind::Texture, path))?)?;
    let jobs = lua.create_table()?;
    jobs.set("read_text", lua.create_function(|lua, path: String| start(lua, Kind::Text, path))?)?;
    globals.set("jobs", jobs)?;
    let model: mlua::Table = globals.get("Model")?;
    model.set("load_async", lua.create_function(|lua, path: String| start(lua, Kind::Model, path))?)?;
    Ok(())
}

fn spawn_worker(job: &mut Job) {
    let (tx, rx) = mpsc::channel();
    job.rx = Some(rx);
    job.started = true;
    let (full, cancel, kind) = (job.full.clone(), job.cancel.clone(), job.kind);
    let worker = std::thread::Builder::new().name("spark-loader".into()).spawn(move || {
        if kind == Kind::Text && spark_core::vfs::size(&full).is_some_and(|size| size > MAX_TEXT_BYTES as u64) {
            let _ = tx.send(Msg::Failed(format!("'{}' is larger than {} MiB", full.display(), MAX_TEXT_BYTES >> 20)));
            return;
        }
        let stamp = spark_core::vfs::modified(&full);
        let bytes = match spark_core::vfs::read(&full) {
            Ok(b) => b,
            Err(e) => {
                let _ = tx.send(Msg::Failed(e));
                return;
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let _ = tx.send(Msg::Read);
        match kind {
            Kind::Texture => {
                let result = ImageData::decode(&bytes).map_err(|e| format!("cannot load image '{}': {e}", full.display()));
                let _ = tx.send(match result {
                    Ok(img) => Msg::Image(img),
                    Err(e) => Msg::Failed(e),
                });
            }
            Kind::Model => {
                let result = PreparedModel::from_bytes(full, stamp, &bytes);
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(match result {
                        Ok(model) => Msg::Model(Box::new(model)),
                        Err(error) => Msg::Failed(error),
                    });
                }
            }
            Kind::Text => {
                let _ = tx.send(match String::from_utf8(bytes) {
                    Ok(text) if text.len() <= MAX_TEXT_BYTES => Msg::Text(text),
                    Ok(_) => Msg::Failed(format!("'{}' is larger than {} MiB", full.display(), MAX_TEXT_BYTES >> 20)),
                    Err(_) => Msg::Failed(format!("'{}' is not UTF-8 text", full.display())),
                });
            }
        }
    });
    if let Err(error) = worker {
        let mut state = job.state.borrow_mut();
        state.done = true;
        state.error = Some(format!("could not start the loading thread: {error}"));
        job.finished_thread = true;
    }
}

/// Once per frame on the frame thread: starts queued workers, takes what they finished, uploads textures and builds at
/// most one model.
pub(crate) fn pump(lua: &Lua) -> mlua::Result<()> {
    let Some(loader) = lua.app_data_ref::<SharedLoader>() else { return Ok(()) };
    let mut loader = loader.borrow_mut();
    if loader.jobs.is_empty() {
        return Ok(());
    }
    // A cancelled worker still uses a slot until it disconnects.
    loader.jobs.retain(|j| {
        let cancelled = j.state.borrow().cancelled;
        if cancelled {
            j.cancel.store(true, Ordering::Relaxed);
        }
        !cancelled || (j.started && !j.finished_thread)
    });
    let mut running = loader.jobs.iter().filter(|j| j.started && (!j.finished_thread || j.prepared.is_some())).count();
    for job in loader.jobs.iter_mut() {
        if !job.started && running < MAX_WORKERS {
            spawn_worker(job);
            running += 1;
        }
    }
    let mut models_built = 0;
    for job in loader.jobs.iter_mut() {
        if let Some(rx) = &job.rx {
            loop {
                let msg = match rx.try_recv() {
                    Ok(msg) => msg,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        if !job.finished_thread {
                            let mut state = job.state.borrow_mut();
                            if !state.done {
                                state.error = Some("the loading thread stopped".into());
                                state.done = true;
                            }
                            job.finished_thread = true;
                        }
                        break;
                    }
                };
                let mut s = job.state.borrow_mut();
                if s.cancelled {
                    continue;
                }
                match msg {
                    Msg::Read => s.progress = s.progress.max(0.4),
                    Msg::Image(img) => {
                        s.progress = s.progress.max(0.8);
                        job.image = Some(img);
                        job.finished_thread = true;
                    }
                    Msg::Text(text) => {
                        s.text = Some(text);
                        s.progress = 1.0;
                        s.done = true;
                        job.finished_thread = true;
                    }
                    Msg::Model(model) => {
                        s.progress = s.progress.max(0.8);
                        job.prepared = Some(model);
                        job.finished_thread = true;
                    }
                    Msg::Failed(e) => {
                        s.error = Some(e);
                        s.done = true;
                        job.finished_thread = true;
                    }
                }
            }
        }
        if job.state.borrow().done {
            continue;
        }
        if let Some(image) = job.image.take() {
            let path = job.path.clone();
            let id = with(lua, |w| {
                let t = w.assets.insert_loaded_texture(&path, image).map_err(rt)?;
                w.assets.pin_texture(t);
                Ok(t)
            });
            let mut s = job.state.borrow_mut();
            match id {
                Ok(t) => {
                    s.texture = Some(t);
                    s.progress = 1.0;
                }
                Err(e) => s.error = Some(e.to_string()),
            }
            s.done = true;
        } else if models_built < 1
            && let Some(model) = job.prepared.take()
        {
            models_built += 1;
            let path = job.path.clone();
            let id = with(lua, |w| {
                let id = w.assets.insert_prepared_model(&path, *model).map_err(rt)?;
                w.assets.pin_model(id);
                Ok(id)
            });
            let mut s = job.state.borrow_mut();
            match id {
                Ok(m) => {
                    s.model = Some(m);
                    s.progress = 1.0;
                }
                Err(e) => s.error = Some(e.to_string()),
            }
            s.done = true;
        }
    }
    loader.jobs.retain(|j| !j.state.borrow().done || !j.finished_thread);
    Ok(())
}
