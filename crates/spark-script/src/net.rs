//! `net`: named messages between a host and its clients (ADR 0008).
//!
//! ```lua
//! net.host({ port = 7777 })                  -- or net.join("192.168.1.5:7777")
//! net.on("join", function(peer) net.send(peer, "hello", { map = "arena" }) end)
//! net.on("move", function(peer, data) print(peer, data.position) end)
//! net.send("all", "move", { position = vec3(1, 2, 3) })
//! ```
//! Messages are handled at the start of the frame, before `fixed_update`, in the order they arrived.

use std::cell::RefCell;

use mlua::{ErrorContext, Function, Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};
use spark_net::{Event, HostConfig, Net, Target};

use crate::convert::*;

const HANDLERS: &str = "spark.net.handlers";

/// Names `net.on` takes besides message names.
const BUILT_IN: [&str; 2] = ["join", "leave"];

#[derive(Default)]
struct State {
    net: Option<Net>,
    /// False in the editor's frozen preview.
    allowed: bool,
    /// The name of the game (`title` of game.toml): clients of another game are refused.
    game: String,
}

fn state(lua: &Lua) -> LuaResult<mlua::AppDataRef<'_, RefCell<State>>> {
    lua.app_data_ref::<RefCell<State>>().ok_or_else(|| rt("net is not available"))
}

fn net_err(what: &str, e: String) -> mlua::Error {
    rt(format!("{what}: {e}"))
}

struct NetRef;

impl UserData for NetRef {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("id", |lua, _| Ok(state(lua)?.borrow().net.as_ref().map(Net::id)));
        f.add_field_method_get("is_host", |lua, _| Ok(state(lua)?.borrow().net.as_ref().is_some_and(Net::is_host)));
        f.add_field_method_get("connected", |lua, _| Ok(state(lua)?.borrow().net.as_ref().is_some_and(|n| !n.is_closed())));
        f.add_field_method_get("port", |lua, _| Ok(state(lua)?.borrow().net.as_ref().map(Net::port)));
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_function("host", |lua, opts: Option<Table>| {
            check_allowed(lua, "net.host")?;
            let mut cfg = HostConfig { port: 7777, max_players: 8, public: false, game: String::new(), password: None };
            if let Some(t) = &opts {
                check_keys(t, "net.host", &["port", "max_players", "public", "password"])?;
                if let Some(p) = t.get::<Option<f64>>("port")? {
                    cfg.port = whole(p, 0, 65535, "net.host: port")? as u16;
                }
                if let Some(n) = t.get::<Option<f64>>("max_players")? {
                    cfg.max_players = whole(n, 1, spark_net::MAX_PLAYERS, "net.host: max_players")?;
                }
                cfg.public = t.get::<Option<bool>>("public")?.unwrap_or(false);
                cfg.password = t.get::<Option<String>>("password")?;
            }
            let s = state(lua)?;
            let mut s = s.borrow_mut();
            if s.net.as_ref().is_some_and(|n| !n.is_closed()) {
                return Err(rt("net.host: already hosting or joined; call net.close() first"));
            }
            cfg.game = s.game.clone();
            let net = Net::host(cfg).map_err(|e| net_err("net.host", e))?;
            let port = net.port();
            s.net = Some(net);
            Ok(port)
        });
        m.add_function("join", |lua, (addr, opts): (String, Option<Table>)| {
            check_allowed(lua, "net.join")?;
            let mut password = None;
            if let Some(t) = &opts {
                check_keys(t, "net.join", &["password"])?;
                password = t.get::<Option<String>>("password")?;
            }
            let s = state(lua)?;
            let mut s = s.borrow_mut();
            if s.net.as_ref().is_some_and(|n| !n.is_closed()) {
                return Err(rt("net.join: already hosting or joined; call net.close() first"));
            }
            let game = s.game.clone();
            // Connecting blocks (at most 5 s); it is not script time.
            let net = crate::untimed(|| Net::join(&addr, &game, password.as_deref())).map_err(|e| net_err("net.join", e))?;
            s.net = Some(net);
            Ok(())
        });
        m.add_function("send", |lua, (to, name, data): (Value, String, Value)| {
            let target = match &to {
                Value::String(s) if s.to_str().is_ok_and(|s| s == "all") => Target::All,
                Value::Integer(i) if *i > 0 => Target::Peer(*i as u32),
                Value::Number(n) if *n > 0.0 && n.fract() == 0.0 && *n <= f64::from(u32::MAX) => Target::Peer(*n as u32),
                other => return Err(rt(format!("net.send: the first argument is \"all\" or a peer number, got {}", other.type_name()))),
            };
            let json = crate::save::to_json_for(&data, &format!("net.send(\"{name}\")"), "send")?;
            let s = state(lua)?;
            let s = s.borrow();
            let net =
                s.net.as_ref().filter(|n| !n.is_closed()).ok_or_else(|| rt("net.send: not connected (net.host or net.join first)"))?;
            net.send(target, &name, &json).map_err(|e| net_err("net.send", e))
        });
        m.add_function("on", |lua, (name, f): (String, Option<Function>)| {
            if !BUILT_IN.contains(&name.as_str()) {
                spark_net::check_name(&name).map_err(|e| net_err("net.on", e))?;
            }
            let handlers: Table = lua.named_registry_value(HANDLERS)?;
            handlers.raw_set(name, f)
        });
        m.add_function("peers", |lua, ()| Ok(state(lua)?.borrow().net.as_ref().map(Net::peers).unwrap_or_default()));
        m.add_function("kick", |lua, peer: f64| {
            let s = state(lua)?;
            let s = s.borrow();
            let net = s.net.as_ref().ok_or_else(|| rt("net.kick: not hosting"))?;
            net.kick(whole(peer, 1, u32::MAX, "net.kick: peer")?).map_err(|e| net_err("net.kick", e))
        });
        m.add_function("close", |lua, ()| {
            if let Some(n) = state(lua)?.borrow_mut().net.take() {
                n.close();
            }
            Ok(())
        });
        m.add_meta_method(MetaMethod::Index, |_, _, k: String| -> LuaResult<Value> {
            let known = ["id", "is_host", "connected", "port", "host", "join", "send", "on", "peers", "kick", "close"];
            Err(rt(format!("net has no member '{k}'{}", hint(&k, &known))))
        });
    }
}

/// " (did you mean 'x'?)" or nothing.
fn hint(name: &str, known: &[&str]) -> String {
    crate::names::suggest(name, known.iter().copied()).map(|s| format!(" (did you mean '{s}'?)")).unwrap_or_default()
}

/// A whole number from `lo` to `hi`.
fn whole(v: f64, lo: u32, hi: u32, what: &str) -> LuaResult<u32> {
    if v.fract() == 0.0 && v >= f64::from(lo) && v <= f64::from(hi) {
        Ok(v as u32)
    } else {
        Err(rt(format!("{what}: a whole number from {lo} to {hi}, got {v}")))
    }
}

/// Unknown option keys are errors with a suggestion.
fn check_keys(t: &Table, what: &str, allowed: &[&str]) -> LuaResult<()> {
    for pair in t.clone().pairs::<Value, Value>() {
        let (k, _) = pair?;
        let k = k.to_string()?;
        if !allowed.contains(&k.as_str()) {
            return Err(rt(format!("{what}: unknown option '{k}'{} (allowed: {})", hint(&k, allowed), allowed.join(", "))));
        }
    }
    Ok(())
}

/// The name clients must match: `title` of game.toml, else the name of the game folder.
fn game_name(root: &std::path::Path) -> String {
    let title = spark_core::vfs::read_string(&root.join("game.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("title").and_then(|v| v.as_str()).map(str::to_string));
    title.unwrap_or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "game".into()))
}

/// Turns `net.host` / `net.join` on or off (the editor's frozen preview).
pub(crate) fn allow(lua: &Lua, on: bool) {
    if let Some(s) = lua.app_data_ref::<RefCell<State>>() {
        s.borrow_mut().allowed = on;
    }
}

fn check_allowed(lua: &Lua, what: &str) -> LuaResult<()> {
    if state(lua)?.borrow().allowed {
        Ok(())
    } else {
        Err(rt(format!("{what}: no network in the editor's preview (press Play to run the game)")))
    }
}

/// Installs `net`.
pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let game = with(lua, |w| Ok(game_name(&w.assets.root)))?;
    lua.set_app_data(RefCell::new(State { net: None, allowed: true, game }));
    lua.set_named_registry_value(HANDLERS, lua.create_table()?)?;
    g.set("net", NetRef)
}

/// Hands what arrived to the handlers of `net.on`. A message nobody handles is dropped with a one-time warning.
pub(crate) fn dispatch(lua: &Lua) -> LuaResult<()> {
    let events = match lua.app_data_ref::<RefCell<State>>() {
        Some(s) => match s.borrow().net.as_ref() {
            Some(n) => n.poll(),
            None => return Ok(()),
        },
        None => return Ok(()),
    };
    if events.is_empty() {
        return Ok(());
    }
    let handlers: Table = lua.named_registry_value(HANDLERS)?;
    for e in events {
        match e {
            Event::Join(peer) => {
                if let Some(f) = handlers.raw_get::<Option<Function>>("join")? {
                    f.call::<()>(peer).map_err(|e| e.context("in net.on(\"join\")"))?;
                }
            }
            Event::Leave(peer, reason) => {
                if let Some(f) = handlers.raw_get::<Option<Function>>("leave")? {
                    f.call::<()>((peer, reason)).map_err(|e| e.context("in net.on(\"leave\")"))?;
                }
            }
            Event::Message { from, name, data } => match handlers.raw_get::<Option<Function>>(name.as_str())? {
                Some(f) => {
                    let value = crate::save::json_to_lua(lua, &data)?;
                    f.call::<()>((from, value)).map_err(|e| e.context(format!("in net.on(\"{name}\")")))?;
                }
                None => log::warn!("net: a '{name}' message from peer {from} has no net.on(\"{name}\", ...) handler"),
            },
        }
    }
    Ok(())
}
