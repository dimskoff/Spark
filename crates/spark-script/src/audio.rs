//! Sound for scripts: `sound.play(path, opts)`, handles, mixer buses, master volume.

use mlua::{Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};
use spark_core::{BusEffects, BusId, PlayParams, SoundId, SoundSource};

use crate::convert::*;

/// Handle returned by `sound.play`.
#[derive(Clone, Copy)]
pub(crate) struct LuaSound(pub SoundId);

impl UserData for LuaSound {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("id", |_, this| Ok(this.0.0));
        f.add_field_method_get("playing", |lua, this| with(lua, |w| Ok(w.audio.is_playing(this.0))));
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("stop", |lua, this, ONum(fade): ONum| {
            with(lua, |w| {
                w.audio.stop(this.0, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("set_volume", |lua, this, (Num(v), ONum(fade)): (Num, ONum)| {
            with(lua, |w| {
                w.audio.set_volume(this.0, non_negative(v, "sound:set_volume")?, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("set_pitch", |lua, this, (Num(v), ONum(fade)): (Num, ONum)| {
            with(lua, |w| {
                w.audio.set_pitch(this.0, positive(v, "sound:set_pitch")?, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("set_pan", |lua, this, Num(v): Num| {
            with(lua, |w| {
                w.audio.set_pan(this.0, pan(v, "sound:set_pan")?);
                Ok(())
            })
        });
        m.add_method("set_position", |lua, this, v: Value| {
            let src = to_source(&v, "sound:set_position")?;
            with(lua, |w| {
                if !w.audio.is_spatial(this.0) {
                    return Err(rt("sound:set_position: only for 3D sounds (play with { at = position_or_object })"));
                }
                w.audio.set_source(this.0, src);
                Ok(())
            })
        });
        m.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(format!("Sound#{}", this.0.0)));
    }
}

/// Handle returned by `sound.bus(name)`.
#[derive(Clone)]
pub(crate) struct LuaBus(pub BusId, pub String);

impl UserData for LuaBus {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("name", |_, this| Ok(this.1.clone()));
        f.add_field_method_get("volume", |lua, this| with(lua, |w| Ok(w.audio.bus_volume(this.0))));
        f.add_field_method_set("volume", |lua, this, Num(v): Num| {
            with(lua, |w| {
                w.audio.set_bus_volume(this.0, non_negative(v, "bus.volume")?, 0.0);
                Ok(())
            })
        });
        f.add_field_method_get("paused", |lua, this| with(lua, |w| Ok(w.audio.bus_paused(this.0))));
        f.add_field_method_set("paused", |lua, this, v: bool| {
            with(lua, |w| {
                w.audio.pause_bus(this.0, v, 0.0);
                Ok(())
            })
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("effects", |lua, this, (opts, ONum(fade)): (Table, ONum)| {
            let mut e: BusEffects = with(lua, |w| Ok(w.audio.bus_effects(this.0)))?;
            for pair in opts.pairs::<String, Value>() {
                let (k, v) = pair?;
                let what = format!("bus effect '{k}'");
                match (k.as_str(), &v) {
                    ("lowpass", Value::Boolean(false)) => e.lowpass = BusEffects::default().lowpass,
                    ("lowpass", v) => e.lowpass = positive(to_num(v, &what)?, &what)?,
                    ("reverb", v) => e.reverb = non_negative(to_num(v, &what)?, &what)?,
                    ("room", v) => e.room = non_negative(to_num(v, &what)?, &what)?,
                    _ => return Err(rt(format!("unknown {what} (allowed: lowpass, reverb, room)"))),
                }
            }
            with(lua, |w| {
                w.audio.set_bus_effects(this.0, e, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("set_volume", |lua, this, (Num(v), ONum(fade)): (Num, ONum)| {
            with(lua, |w| {
                w.audio.set_bus_volume(this.0, non_negative(v, "bus:set_volume")?, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("stop", |lua, this, ONum(fade): ONum| {
            with(lua, |w| {
                w.audio.stop_bus(this.0, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("pause", |lua, this, ONum(fade): ONum| {
            with(lua, |w| {
                w.audio.pause_bus(this.0, true, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_method("resume", |lua, this, ONum(fade): ONum| {
            with(lua, |w| {
                w.audio.pause_bus(this.0, false, fade_of(fade)?);
                Ok(())
            })
        });
        m.add_meta_method(MetaMethod::ToString, |_, this, ()| Ok(format!("Bus({})", this.1)));
        m.add_meta_method(MetaMethod::Eq, |_, this, other: mlua::UserDataRef<LuaBus>| Ok(this.0 == other.0));
    }
}

fn bus_of(lua: &Lua, v: &Value, what: &str) -> LuaResult<BusId> {
    match v {
        Value::UserData(ud) if ud.is::<LuaBus>() => Ok(ud.borrow::<LuaBus>()?.0),
        Value::String(s) => {
            let name = s.to_str()?.trim().to_string();
            if name.is_empty() {
                return Err(rt(format!("{what}: bus name is empty")));
            }
            with(lua, |w| {
                // A name one letter away from a bus that exists is a typo, not a new bus that nobody listens to.
                let names: Vec<String> = w.audio.bus_names().iter().map(|n| n.to_string()).collect();
                if !names.contains(&name)
                    && let Some(near) = spark_core::names::closest(&name, names.iter().map(String::as_str))
                {
                    return Err(rt(format!("{what}: no bus '{name}' (did you mean '{near}'?); buses: {}", names.join(", "))));
                }
                Ok(w.audio.bus(&name))
            })
        }
        _ => Err(rt(format!("{what}: expected a bus name like \"music\" or sound.bus(...)"))),
    }
}

/// A fade time: missing is none, negative is an error.
fn fade_of(fade: Option<f32>) -> LuaResult<f32> {
    non_negative(fade.unwrap_or(0.0), "fade")
}

/// Stereo position: -1 (left) .. 1 (right).
fn pan(v: f32, what: &str) -> LuaResult<f32> {
    if (-1.0..=1.0).contains(&v) { Ok(v) } else { Err(rt(format!("{what}: pan is -1 (left) .. 1 (right), got {v}"))) }
}

const PLAY_KEYS: &str = "volume, pitch, pan, loop, fade_in, at, range, occlusion, bus";

fn to_source(v: &Value, what: &str) -> LuaResult<SoundSource> {
    match v {
        Value::UserData(ud) if ud.is::<crate::types::Obj>() => Ok(SoundSource::Object(ud.borrow::<crate::types::Obj>()?.0)),
        _ => Ok(SoundSource::Point(to_vec3(v, what).map_err(|_| rt(format!("{what}: expected a position vec3(...) or an Object")))?)),
    }
}

struct Spatial {
    at: Option<SoundSource>,
    range: f32,
    occlusion: bool,
}

fn params(lua: &Lua, opts: Option<Table>) -> LuaResult<(PlayParams, Spatial)> {
    let mut p = PlayParams::default();
    let mut s = Spatial { at: None, range: 20.0, occlusion: false };
    let Some(t) = opts else { return Ok((p, s)) };
    for pair in t.pairs::<String, Value>() {
        let (k, v) = pair?;
        let what = format!("sound.play option '{k}'");
        match k.as_str() {
            "volume" => p.volume = non_negative(to_num(&v, &what)?, &what)?,
            "pitch" => p.pitch = positive(to_num(&v, &what)?, &what)?,
            "pan" => p.pan = pan(to_num(&v, &what)?, &what)?,
            "loop" => p.looped = to_bool(&v, &what)?,
            "fade_in" => p.fade_in = non_negative(to_num(&v, &what)?, &what)?,
            "at" => s.at = Some(to_source(&v, &what)?),
            "range" => s.range = positive(to_num(&v, &what)?, &what)?,
            "occlusion" => s.occlusion = to_bool(&v, &what)?,
            "bus" => p.bus = Some(bus_of(lua, &v, &what)?),
            _ => return Err(rt(format!("unknown {what} (allowed: {PLAY_KEYS})"))),
        }
    }
    Ok((p, s))
}

pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let sound = lua.create_table()?;
    sound.set(
        "play",
        lua.create_function(|lua, (path, opts): (String, Option<Table>)| {
            let (p, s) = params(lua, opts)?;
            with(lua, |w| {
                let full = w.assets.resolve(&path).map_err(|e| rt(format!("sound.play: {e}")))?;
                if !spark_core::vfs::is_file(&full) {
                    return Err(rt(format!("sound.play: file not found: '{path}' (looked at {})", full.display())));
                }
                Ok(LuaSound(match s.at {
                    Some(src) => {
                        // The object may be destroyed before the sound starts.
                        let at = match src {
                            SoundSource::Object(o) if !w.scene.contains(o) => return Err(dead()),
                            SoundSource::Object(o) => w.scene.world_position(o),
                            SoundSource::Point(p) => p,
                        };
                        let id = w.audio.play_at(full, p, src, s.range);
                        w.audio.note_position(id, at);
                        w.audio.set_occlusion(id, s.occlusion);
                        id
                    }
                    None => w.audio.play(full, p),
                }))
            })
        })?,
    )?;
    sound.set(
        "stop_all",
        lua.create_function(|lua, ONum(fade): ONum| {
            with(lua, |w| {
                w.audio.stop_all(fade_of(fade)?);
                Ok(())
            })
        })?,
    )?;
    sound.set("enabled", lua.create_function(|lua, ()| with(lua, |w| Ok(w.audio.has_backend())))?)?;
    sound.set(
        "bus",
        lua.create_function(|lua, name: Value| {
            let id = bus_of(lua, &name, "sound.bus")?;
            let label = with(lua, |w| Ok(w.audio.bus_names()[id.0 as usize].to_string()))?;
            Ok(LuaBus(id, label))
        })?,
    )?;
    let meta = lua.create_table()?;
    meta.set(
        "__index",
        lua.create_function(|lua, (_, k): (Table, String)| match k.as_str() {
            "volume" => with(lua, |w| Ok(Value::Number(w.audio.master_volume() as f64))),
            _ => Err(rt(format!("sound.{k} does not exist (use sound.play, sound.bus, sound.stop_all, sound.volume, sound.enabled)"))),
        })?,
    )?;
    meta.set(
        "__newindex",
        lua.create_function(|lua, (_, k, v): (Table, String, Value)| match k.as_str() {
            "volume" => {
                let v = non_negative(to_num(&v, "sound.volume")?, "sound.volume")?;
                with(lua, |w| {
                    w.audio.set_master_volume(v);
                    Ok(())
                })
            }
            _ => Err(rt(format!("sound.{k} can't be set (only sound.volume)"))),
        })?,
    )?;
    sound.set_metatable(Some(meta))?;
    g.set("sound", sound)?;
    Ok(())
}
