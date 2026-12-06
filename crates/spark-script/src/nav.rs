//! `nav`: bake a layered grid or polygon mesh; query it or let objects follow its routes.

use mlua::{Lua, Table, Value};
use spark_core::nav::{self, NavArea, NavLink, NavMode, NavSpec};

use crate::convert::*;

fn object(v: &Value, what: &str) -> LuaResult<spark_core::ObjectId> {
    crate::types::to_parent(v, what)?.ok_or_else(|| rt(format!("{what}: expected an object")))
}

fn mode(mode: Option<&str>, default: NavMode) -> LuaResult<NavMode> {
    match mode {
        None => Ok(default),
        Some("grid") => Ok(NavMode::Grid),
        Some("mesh") => Ok(NavMode::Mesh),
        Some(s) => Err(rt(format!("nav: expected mode 'grid' or 'mesh', got '{s}'"))),
    }
}

fn check_keys(t: &Table, keys: &[&str], what: &str) -> LuaResult<()> {
    for entry in t.pairs::<String, Value>() {
        let (k, _) = entry?;
        if !keys.contains(&k.as_str()) {
            return Err(rt(format!("{what}: unknown key '{k}' (allowed: {})", keys.join(", "))));
        }
    }
    Ok(())
}

fn area(t: Table) -> LuaResult<NavArea> {
    let at = "nav.bake_mesh: area";
    check_keys(&t, &["name", "min", "max", "cost"], at)?;
    Ok(NavArea {
        name: to_str(&t.get("name")?, at)?,
        min: to_vec3(&t.get("min")?, at)?,
        max: to_vec3(&t.get("max")?, at)?,
        cost: t.get::<ONum>("cost")?.0.unwrap_or(1.0),
    })
}

fn link(t: Table) -> LuaResult<NavLink> {
    let at = "nav.bake_mesh: link";
    check_keys(&t, &["from", "to", "bidirectional", "cost"], at)?;
    Ok(NavLink {
        from: to_vec3(&t.get("from")?, at)?,
        to: to_vec3(&t.get("to")?, at)?,
        bidirectional: match t.get::<Value>("bidirectional")? {
            Value::Nil => true,
            v => to_bool(&v, at)?,
        },
        cost: t.get::<ONum>("cost")?.0.unwrap_or(1.0),
    })
}

fn bake_surface(lua: &Lua, opts: Table, mesh: bool) -> LuaResult<usize> {
    let mut s = NavSpec::default();
    let (mut areas, mut links) = (Vec::new(), Vec::new());
    let name = if mesh { "nav.bake_mesh" } else { "nav.bake" };
    for pair in opts.pairs::<String, Value>() {
        let (k, v) = pair?;
        let at = format!("{name}: {k}");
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
            "areas" | "links" if mesh => {
                let Value::Table(t) = v else { return Err(rt(format!("{at}: expected a list"))) };
                let max = if k == "areas" { 128 } else { 4096 };
                if t.raw_len() > max {
                    return Err(rt(format!("{at}: at most {max} entries")));
                }
                for item in t.sequence_values::<Table>() {
                    if k == "areas" {
                        areas.push(area(item?)?);
                    } else {
                        links.push(link(item?)?);
                    }
                }
            }
            _ => {
                let extra = if mesh { ", areas, links" } else { "" };
                return Err(rt(format!(
                    "{name}: unknown option '{k}' (allowed: min, max, cell, radius, height, step, slope, ignore, layers{extra})"
                )));
            }
        }
    }
    with(lua, |w| {
        // Large bakes are engine work, not a script that hangs.
        if mesh {
            let mesh = crate::untimed(|| nav::bake_mesh(w, &s, &areas, &links)).map_err(rt)?;
            let n = mesh.polygons().len();
            w.nav.set_mesh(mesh);
            Ok(n)
        } else {
            let grid = crate::untimed(|| nav::bake(w, &s)).map_err(rt)?;
            let n = grid.len();
            w.nav.set_grid(grid);
            Ok(n)
        }
    })
}

pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let t = lua.create_table()?;
    t.set("bake", lua.create_function(|lua, opts: Table| bake_surface(lua, opts, false))?)?;
    t.set("bake_mesh", lua.create_function(|lua, opts: Table| bake_surface(lua, opts, true))?)?;
    t.set(
        "polygons",
        lua.create_function(|lua, (first, count): (Option<usize>, Option<usize>)| {
            let first = first.unwrap_or(1).checked_sub(1).ok_or_else(|| rt("nav.polygons: first is 1-based"))?;
            let count = count.unwrap_or(1024).min(4096);
            with(lua, |w| {
                let mut out = Vec::new();
                if let Some(m) = w.nav.mesh() {
                    for &p in m.polygons().iter().skip(first).take(count) {
                        let info = lua.create_table()?;
                        info.set("vertices", lua.create_sequence_from(p.vertices().map(vv))?)?;
                        info.set("area", m.area_name(p))?;
                        out.push(info);
                    }
                }
                lua.create_sequence_from(out)
            })
        })?,
    )?;
    t.set(
        "path",
        lua.create_function(|lua, (from, to, surface): (Value, Value, Option<String>)| {
            with(lua, |w| {
                let (a, b) = (to_point(w, &from, "nav.path: from")?, to_point(w, &to, "nav.path: to")?);
                Ok(w.nav.path(a, b, mode(surface.as_deref(), w.nav.mode())?).map(|p| p.into_iter().map(vv).collect::<Vec<_>>()))
            })
        })?,
    )?;
    t.set(
        "nearest",
        lua.create_function(|lua, (p, ONum(reach), surface): (Value, ONum, Option<String>)| {
            with(lua, |w| {
                let p = to_point(w, &p, "nav.nearest")?;
                Ok(w.nav.nearest(p, reach.unwrap_or(5.0).clamp(0.0, 100.0), mode(surface.as_deref(), w.nav.mode())?).map(vv))
            })
        })?,
    )?;
    t.set(
        "go",
        lua.create_function(|lua, (obj, to, opts): (Value, Value, Option<Table>)| {
            let id = object(&obj, "nav.go")?;
            let (mut speed, mut radius, mut stop, mut turn) = (3.0, 0.4, 0.1, true);
            let mut surface = None;
            for pair in opts.iter().flat_map(|t| t.pairs::<String, Value>()) {
                let (k, v) = pair?;
                let at = format!("nav.go: {k}");
                match k.as_str() {
                    "speed" => speed = positive(to_num(&v, &at)?, &at)?,
                    "radius" => radius = non_negative(to_num(&v, &at)?, &at)?,
                    "stop" => stop = non_negative(to_num(&v, &at)?, &at)?,
                    "turn" => turn = to_bool(&v, &at)?,
                    "mode" => surface = Some(to_str(&v, &at)?),
                    _ => return Err(rt(format!("nav.go: unknown option '{k}' (allowed: speed, radius, stop, turn, mode)"))),
                }
            }
            with(lua, |w| {
                if !w.scene.contains(id) {
                    return Err(dead());
                }
                let to = to_point(w, &to, "nav.go: target")?;
                let mode = mode(surface.as_deref(), w.nav.mode())?;
                Ok(nav::go_on(w, id, to, speed, radius, stop, turn, mode))
            })
        })?,
    )?;
    t.set(
        "route",
        lua.create_function(|lua, obj: Value| {
            let id = object(&obj, "nav.route")?;
            with(lua, |w| Ok(w.nav.agent(id).map(|a| a.ahead().iter().copied().map(vv).collect::<Vec<_>>())))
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
