//! `nav`: a walkable grid of the level, paths and walking objects (see `spark_core::nav`).

use mlua::{Lua, Table, Value};
use spark_core::nav::{self, NavSpec};

use crate::convert::*;

fn object(v: &Value, what: &str) -> LuaResult<spark_core::ObjectId> {
    crate::types::to_parent(v, what)?.ok_or_else(|| rt(format!("{what}: expected an object")))
}

pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let t = lua.create_table()?;
    t.set(
        "bake",
        lua.create_function(|lua, opts: Table| {
            let mut s = NavSpec::default();
            for pair in opts.pairs::<String, Value>() {
                let (k, v) = pair?;
                let at = format!("nav.bake: {k}");
                match k.as_str() {
                    "min" => s.min = to_vec3(&v, &at)?,
                    "max" => s.max = to_vec3(&v, &at)?,
                    "cell" => s.cell = positive(to_num(&v, &at)?, &at)?,
                    "radius" => s.radius = positive(to_num(&v, &at)?, &at)?,
                    "height" => s.height = positive(to_num(&v, &at)?, &at)?,
                    "step" => s.step = non_negative(to_num(&v, &at)?, &at)?,
                    "slope" => s.slope = radians(to_num(&v, &at)?, std::f32::consts::FRAC_PI_2, &at)?,
                    "ignore" => s.query.ignore = crate::types::to_parent(&v, &at)?,
                    "layers" => match &v {
                        Value::Table(l) => s.query.layers = l.clone().sequence_values::<String>().collect::<LuaResult<_>>()?,
                        v => s.query.layers = vec![to_str(v, &at)?],
                    },
                    _ => {
                        return Err(rt(format!(
                            "nav.bake: unknown option '{k}' (allowed: min, max, cell, radius, height, step, slope, ignore, layers)"
                        )));
                    }
                }
            }
            with(lua, |w| {
                // A large level takes a while; that is not a script that hangs.
                w.nav.grid = crate::untimed(|| nav::bake(w, &s)).map_err(rt)?;
                Ok(w.nav.grid.len())
            })
        })?,
    )?;
    t.set(
        "path",
        lua.create_function(|lua, (from, to): (Value, Value)| {
            with(lua, |w| {
                let (a, b) = (to_point(w, &from, "nav.path: from")?, to_point(w, &to, "nav.path: to")?);
                Ok(w.nav.grid.path(a, b).map(|p| p.into_iter().map(vv).collect::<Vec<_>>()))
            })
        })?,
    )?;
    t.set(
        "nearest",
        lua.create_function(|lua, (p, ONum(reach)): (Value, ONum)| {
            with(lua, |w| {
                let p = to_point(w, &p, "nav.nearest")?;
                Ok(w.nav.grid.nearest(p, reach.unwrap_or(5.0).clamp(0.0, 100.0)).map(vv))
            })
        })?,
    )?;
    t.set(
        "go",
        lua.create_function(|lua, (obj, to, opts): (Value, Value, Option<Table>)| {
            let id = object(&obj, "nav.go")?;
            let (mut speed, mut radius, mut stop, mut turn) = (3.0, 0.4, 0.1, true);
            for pair in opts.iter().flat_map(|t| t.pairs::<String, Value>()) {
                let (k, v) = pair?;
                let at = format!("nav.go: {k}");
                match k.as_str() {
                    "speed" => speed = positive(to_num(&v, &at)?, &at)?,
                    "radius" => radius = non_negative(to_num(&v, &at)?, &at)?,
                    "stop" => stop = non_negative(to_num(&v, &at)?, &at)?,
                    "turn" => turn = to_bool(&v, &at)?,
                    _ => return Err(rt(format!("nav.go: unknown option '{k}' (allowed: speed, radius, stop, turn)"))),
                }
            }
            with(lua, |w| {
                if !w.scene.contains(id) {
                    return Err(dead());
                }
                let to = to_point(w, &to, "nav.go: target")?;
                Ok(nav::go(w, id, to, speed, radius, stop, turn))
            })
        })?,
    )?;
    t.set(
        "stop",
        lua.create_function(|lua, obj: Value| {
            let id = object(&obj, "nav.stop")?;
            with(lua, |w| Ok(w.nav.stop(id)))
        })?,
    )?;
    t.set(
        "arrived",
        lua.create_function(|lua, obj: Value| {
            let id = object(&obj, "nav.arrived")?;
            with(lua, |w| Ok(w.nav.agent(id).is_some_and(|a| a.arrived())))
        })?,
    )?;
    t.set(
        "walking",
        lua.create_function(|lua, obj: Value| {
            let id = object(&obj, "nav.walking")?;
            with(lua, |w| Ok(w.nav.agent(id).is_some_and(|a| !a.arrived())))
        })?,
    )?;
    g.set("nav", t)
}
