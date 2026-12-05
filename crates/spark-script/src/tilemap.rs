//! `Tilemap`: 2D levels of tiles. Drawn with `draw.tilemap`, collided with `map:move(...)`.

use std::collections::HashSet;

use mlua::{Lua, MetaMethod, Table, UserData, UserDataFields, UserDataMethods, Value};
use serde_json::Value as Json;
use spark_core::{Align, SpriteParams, TextureId, Vec2};

use crate::convert::*;

/// Most tiles of a map.
const MAX_TILES: usize = 4_000_000;
/// Half-tile steps of one `tilemap:move` (a move of 5000 tiles).
const MAX_MOVE_STEPS: f32 = 10_000.0;
/// Steps times tiles under the box of one `tilemap:move`.
const MAX_MOVE_WORK: f32 = 2_000_000.0;

/// One grid of tiles; 0 is empty, `n` is the n-th tile of the set (from 1, row by row).
#[derive(Clone, Debug, Default, PartialEq)]
struct Tiles {
    columns: usize,
    rows: usize,
    tile: Vec2,
    /// Tiles per row of the texture (0 = as many as fit).
    set_columns: usize,
    layers: Vec<(String, Vec<u32>)>,
    solid: HashSet<u32>,
}

/// What a moving box touched.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Hits {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
}

impl Tiles {
    fn get(&self, layer: usize, c: i64, r: i64) -> u32 {
        if c < 0 || r < 0 || c >= self.columns as i64 || r >= self.rows as i64 {
            return 0;
        }
        self.layers.get(layer).map_or(0, |l| l.1[r as usize * self.columns + c as usize])
    }

    fn is_solid(&self, c: i64, r: i64) -> bool {
        !self.solid.is_empty() && (0..self.layers.len()).any(|l| self.solid.contains(&self.get(l, c, r)))
    }

    /// A solid tile touches the open box.
    fn blocked(&self, min: Vec2, max: Vec2) -> bool {
        let lo = (min / self.tile).floor();
        let hi = (max / self.tile).ceil();
        (lo.y as i64..hi.y as i64).any(|r| (lo.x as i64..hi.x as i64).any(|c| self.is_solid(c, r)))
    }

    /// Moves a box (top-left `at`) by `by`, one axis after the other, and stops at solid tiles.
    fn slide(&self, at: Vec2, size: Vec2, by: Vec2) -> Result<(Vec2, Hits), String> {
        let (mut p, mut hits) = (at, Hits::default());
        // Never further than half a tile at once: nothing is skipped. A move of thousands of tiles in one call (or a box
        // of thousands of tiles) is a mistake, not something to do slowly or to cut short.
        let steps = ((by.abs() / self.tile).max_element() * 2.0).ceil().max(1.0);
        let cells = ((size / self.tile).ceil() + 1.0).element_product();
        if steps > MAX_MOVE_STEPS || steps * cells > MAX_MOVE_WORK {
            return Err(format!(
                "tilemap:move: moving {} x {} by ({}, {}) on tiles of {} x {} is too much for one call; move less at once",
                size.x, size.y, by.x, by.y, self.tile.x, self.tile.y
            ));
        }
        let d = by / steps;
        for _ in 0..steps as usize {
            let x = Vec2::new(p.x + d.x, p.y);
            if d.x != 0.0 && self.blocked(x, x + size) {
                // Flush with the tile.
                let edge = if d.x > 0.0 {
                    ((x.x + size.x) / self.tile.x).floor() * self.tile.x - size.x
                } else {
                    (x.x / self.tile.x).ceil() * self.tile.x
                };
                let flush = Vec2::new(edge, p.y);
                if !self.blocked(flush, flush + size) && (edge - p.x).abs() <= d.x.abs() + 1e-3 {
                    p = flush;
                }
                if d.x > 0.0 { hits.right = true } else { hits.left = true }
            } else {
                p = x;
            }
            let y = Vec2::new(p.x, p.y + d.y);
            if d.y != 0.0 && self.blocked(y, y + size) {
                let edge = if d.y > 0.0 {
                    ((y.y + size.y) / self.tile.y).floor() * self.tile.y - size.y
                } else {
                    (y.y / self.tile.y).ceil() * self.tile.y
                };
                let flush = Vec2::new(p.x, edge);
                if !self.blocked(flush, flush + size) && (edge - p.y).abs() <= d.y.abs() + 1e-3 {
                    p = flush;
                }
                if d.y > 0.0 { hits.down = true } else { hits.up = true }
            } else {
                p = y;
            }
        }
        Ok((p, hits))
    }

    /// A map of the Tiled editor, exported as JSON (`.tmj` / `.json`) with plain (CSV) layer data and one tile set.
    fn from_tiled(json: &Json) -> Result<(Self, Option<String>), String> {
        let num = |v: &Json, k: &str| v.get(k).and_then(Json::as_u64).ok_or_else(|| format!("'{k}' is missing"));
        let (columns, rows) = (num(json, "width")? as usize, num(json, "height")? as usize);
        let tile = Vec2::new(num(json, "tilewidth")? as f32, num(json, "tileheight")? as f32);
        if columns.saturating_mul(rows) > MAX_TILES || columns * rows == 0 || tile.min_element() <= 0.0 {
            return Err("the size of the map is not usable".into());
        }
        // What is not supported is refused with what to do, never drawn wrong.
        if json.get("infinite").and_then(Json::as_bool) == Some(true) {
            return Err("infinite maps are not supported: make the map fixed-size (Tiled: Map > Map Properties > Infinite)".into());
        }
        let sets = json.get("tilesets").and_then(Json::as_array).map_or(0, Vec::len);
        if sets > 1 {
            return Err(format!("the map has {sets} tile sets; one is supported: merge them into one image"));
        }
        let set = json.get("tilesets").and_then(|s| s.get(0)).ok_or("the map has no tile set")?;
        if set.get("source").is_some() {
            return Err("the tile set is a file of its own: embed it in the map (Tiled: Map > Embed Tilesets)".into());
        }
        for k in ["margin", "spacing"] {
            if set.get(k).and_then(Json::as_u64).unwrap_or(0) != 0 {
                return Err(format!("the tile set has a {k}: only tile sets without margin and spacing are supported"));
            }
        }
        let first = num(set, "firstgid")? as u32;
        let mut solid = HashSet::new();
        for t in set.get("tiles").and_then(Json::as_array).into_iter().flatten() {
            let is =
                |p: &Json| p.get("name").and_then(Json::as_str) == Some("solid") && p.get("value").and_then(Json::as_bool) == Some(true);
            if t.get("properties").and_then(Json::as_array).is_some_and(|p| p.iter().any(is)) {
                solid.insert(num(t, "id")? as u32 + 1);
            }
        }
        let mut layers = Vec::new();
        for l in json.get("layers").and_then(Json::as_array).into_iter().flatten() {
            match l.get("type").and_then(Json::as_str) {
                Some("tilelayer") => {}
                Some("group") => {
                    let name = l.get("name").and_then(Json::as_str).unwrap_or_default();
                    return Err(format!("layer '{name}' is a group: groups are not supported, move its layers out of it"));
                }
                // Object and image layers carry no tiles.
                _ => continue,
            }
            let name = l.get("name").and_then(Json::as_str).unwrap_or_default().to_string();
            let data = l.get("data").and_then(Json::as_array).ok_or_else(|| format!("layer '{name}': save the map with CSV layer data"))?;
            if data.len() != columns * rows {
                return Err(format!("layer '{name}' has {} tiles, the map needs {}", data.len(), columns * rows));
            }
            // The upper bits say how a tile is turned: that is not supported, the tile itself is.
            let tiles = data.iter().map(|v| match v.as_u64().unwrap_or(0) as u32 & 0x0FFF_FFFF {
                g if g >= first => g - first + 1,
                _ => 0,
            });
            layers.push((name, tiles.collect()));
        }
        let set_columns = set.get("columns").and_then(Json::as_u64).unwrap_or(0) as usize;
        let image = set.get("image").and_then(Json::as_str).map(str::to_string);
        Ok((Self { columns, rows, tile, set_columns, layers, solid }, image))
    }
}

pub(crate) struct LuaTilemap {
    tiles: Tiles,
    texture: TextureId,
}

fn layer_index(t: &Tiles, v: Option<String>, what: &str) -> LuaResult<usize> {
    match v {
        None => Ok(0),
        Some(n) => t.layers.iter().position(|l| l.0 == n).ok_or_else(|| {
            rt(format!("{what}: no layer '{n}' (layers: {})", t.layers.iter().map(|l| l.0.as_str()).collect::<Vec<_>>().join(", ")))
        }),
    }
}

/// Columns and rows in scripts count from 1.
fn cell(t: &Tiles, c: i64, r: i64, what: &str) -> LuaResult<usize> {
    if c < 1 || r < 1 || c > t.columns as i64 || r > t.rows as i64 {
        return Err(rt(format!("{what}: tile ({c}, {r}) is outside of the map ({} x {})", t.columns, t.rows)));
    }
    Ok((r as usize - 1) * t.columns + c as usize - 1)
}

impl UserData for LuaTilemap {
    fn add_fields<F: UserDataFields<Self>>(f: &mut F) {
        f.add_field_method_get("columns", |_, t| Ok(t.tiles.columns));
        f.add_field_method_get("rows", |_, t| Ok(t.tiles.rows));
        f.add_field_method_get("width", |_, t| Ok(t.tiles.columns as f32 * t.tiles.tile.x));
        f.add_field_method_get("height", |_, t| Ok(t.tiles.rows as f32 * t.tiles.tile.y));
        f.add_field_method_get("layers", |_, t| Ok(t.tiles.layers.iter().map(|l| l.0.clone()).collect::<Vec<_>>()));
    }

    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method("get", |_, t, (c, r, layer): (i64, i64, Option<String>)| {
            let l = layer_index(&t.tiles, layer, "tilemap:get")?;
            Ok(t.tiles.get(l, c - 1, r - 1))
        });
        m.add_method_mut("set", |_, t, (c, r, tile, layer): (i64, i64, u32, Option<String>)| {
            let l = layer_index(&t.tiles, layer, "tilemap:set")?;
            let i = cell(&t.tiles, c, r, "tilemap:set")?;
            t.tiles.layers[l].1[i] = tile;
            Ok(())
        });
        m.add_method("cell", |_, t, (Num(x), Num(y)): (Num, Num)| {
            let p = (Vec2::new(x, y) / t.tiles.tile).floor();
            Ok((p.x as i64 + 1, p.y as i64 + 1))
        });
        m.add_method("solid", |_, t, (c, r): (i64, i64)| Ok(t.tiles.is_solid(c - 1, r - 1)));
        m.add_method_mut("set_solid", |_, t, (tile, on): (u32, bool)| {
            if on {
                t.tiles.solid.insert(tile);
            } else {
                t.tiles.solid.remove(&tile);
            }
            Ok(())
        });
        m.add_method("move", |lua, t, (Num(x), Num(y), Num(w), Num(h), Num(dx), Num(dy)): (Num, Num, Num, Num, Num, Num)| {
            let size = Vec2::new(positive(w, "tilemap:move: width")?, positive(h, "tilemap:move: height")?);
            let (p, hits) = t.tiles.slide(Vec2::new(x, y), size, Vec2::new(dx, dy)).map_err(rt)?;
            let out = lua.create_table()?;
            for (k, v) in [("left", hits.left), ("right", hits.right), ("up", hits.up), ("down", hits.down)] {
                out.set(k, v)?;
            }
            Ok((p.x, p.y, out))
        });
        m.add_meta_method(MetaMethod::ToString, |_, t, ()| Ok(format!("Tilemap({} x {})", t.tiles.columns, t.tiles.rows)));
    }
}

/// `layers = { { name = "ground", data = {...} }, { name = "walls", data = {...} } }`: drawn in this order. The form
/// `{ ground = {...} }` is accepted for one layer only (a table of names has no order).
fn layer_list(l: &Table) -> LuaResult<Vec<(String, Table)>> {
    let list = l.raw_len();
    if list > 0 {
        let mut out = Vec::with_capacity(list);
        for (i, v) in l.clone().sequence_values::<Value>().enumerate() {
            let Value::Table(t) = v? else {
                return Err(rt(format!("Tilemap.new: layers[{}] must be {{ name = \"...\", data = {{...}} }}", i + 1)));
            };
            let name: Option<String> = t.get("name")?;
            let data: Option<Table> = t.get("data")?;
            match (name, data) {
                (Some(n), Some(d)) => out.push((n, d)),
                _ => return Err(rt(format!("Tilemap.new: layers[{}] needs a name and data", i + 1))),
            }
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    for pair in l.pairs::<String, Table>() {
        out.push(pair?);
    }
    if out.len() > 1 {
        let names: Vec<&str> = out.iter().map(|o| o.0.as_str()).collect();
        return Err(rt(format!(
            "Tilemap.new: layers {{ {} = ... }} have no order; give them as a list: layers = {{ {{ name = \"{}\", data = ... }}, ... }}",
            names.join(", "),
            names[0]
        )));
    }
    Ok(out)
}

fn new(lua: &Lua, opts: Table) -> LuaResult<LuaTilemap> {
    let mut t = Tiles { tile: Vec2::splat(16.0), ..Default::default() };
    let (mut texture, mut data, mut layers) = (None, None, Vec::new());
    for pair in opts.pairs::<String, Value>() {
        let (k, v) = pair?;
        let at = format!("Tilemap.new: {k}");
        match (k.as_str(), v) {
            ("texture", v) => texture = Some(with(lua, |w| crate::draw::texture_of(w, &v, &at))?),
            ("tile", v) => t.tile = Vec2::splat(positive(to_num(&v, &at)?, &at)?),
            ("columns", v) => t.columns = positive(to_num(&v, &at)?, &at)? as usize,
            ("set_columns", v) => t.set_columns = positive(to_num(&v, &at)?, &at)? as usize,
            ("solid", Value::Table(s)) => t.solid = s.sequence_values::<u32>().collect::<LuaResult<_>>()?,
            ("data", Value::Table(d)) => data = Some(d),
            ("layers", Value::Table(l)) => layers = layer_list(&l)?,
            (k, _) => return Err(rt(format!("Tilemap.new: bad option '{k}' (texture, tile, columns, set_columns, solid, data, layers)"))),
        }
    }
    let texture = texture.ok_or_else(|| rt("Tilemap.new: needs a texture"))?;
    if let Some(d) = data {
        layers.insert(0, ("main".into(), d));
    }
    if t.columns == 0 || layers.is_empty() {
        return Err(rt("Tilemap.new: needs columns and data (or layers)"));
    }
    for (name, d) in layers {
        let tiles = d.sequence_values::<u32>().collect::<LuaResult<Vec<_>>>()?;
        let rows = tiles.len() / t.columns;
        if tiles.is_empty() || tiles.len() % t.columns != 0 || tiles.len() > MAX_TILES || (t.rows != 0 && rows != t.rows) {
            return Err(rt(format!(
                "Tilemap.new: layer '{name}' has {} tiles, that are no full rows of {} (or not as many as before)",
                tiles.len(),
                t.columns
            )));
        }
        t.rows = rows;
        t.layers.push((name, tiles));
    }
    Ok(LuaTilemap { tiles: t, texture })
}

fn load(lua: &Lua, path: String) -> LuaResult<LuaTilemap> {
    let err = |e: String| rt(format!("Tilemap.load(\"{path}\"): {e}"));
    let full = with(lua, |w| w.assets.resolve(&path).map_err(err))?;
    let text = crate::untimed(|| spark_core::vfs::read_string(&full)).map_err(err)?;
    let json: Json = serde_json::from_str(&text).map_err(|e| err(e.to_string()))?;
    let (tiles, image) = Tiles::from_tiled(&json).map_err(err)?;
    // The image is named relative to the map.
    let image = image.ok_or_else(|| err("the tile set has no image".into()))?;
    let dir = path.replace('\\', "/").rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let mut parts: Vec<&str> = Vec::new();
    let joined = format!("{dir}{}", image.replace('\\', "/"));
    for p in joined.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    let texture = with(lua, |w| crate::pinned_texture(w, &parts.join("/")).map_err(err))?;
    Ok(LuaTilemap { tiles, texture })
}

/// `draw.tilemap(map, x, y, { scale, layer, color, filter })`: only the tiles on the screen are drawn.
fn draw(lua: &Lua, (map, x, y, opts): (mlua::UserDataRef<LuaTilemap>, Value, Value, Option<Table>)) -> LuaResult<()> {
    // A NaN position would put every tile on the screen.
    let (x, y) = (to_num(&x, "draw.tilemap x")?, to_num(&y, "draw.tilemap y")?);
    let mut p = SpriteParams { align: Align::TOP_LEFT, ..Default::default() };
    let (mut scale, mut layer) = (1.0, None);
    for pair in opts.iter().flat_map(|t| t.pairs::<String, Value>()) {
        let (k, v) = pair?;
        let at = format!("draw.tilemap: {k}");
        match k.as_str() {
            "scale" => scale = positive(to_num(&v, &at)?, &at)?,
            "layer" => layer = Some(layer_index(&map.tiles, Some(to_str(&v, &at)?), "draw.tilemap")?),
            "color" => p.color = to_color(&v, &at)?,
            "filter" => p.nearest = Some(to_filter(&v, &at)? == spark_core::TextureFilter::Nearest),
            _ => return Err(rt(format!("draw.tilemap: unknown option '{k}' (allowed: scale, layer, color, filter)"))),
        }
    }
    let t = &map.tiles;
    with(lua, |w| {
        let size = w.assets.texture(map.texture).map(|i| (i.width, i.height)).unwrap_or((1, 1));
        let set_columns = if t.set_columns > 0 { t.set_columns } else { (size.0 as f32 / t.tile.x).floor().max(1.0) as usize };
        // The part of the map on the screen (the corners of the screen in map coordinates).
        let inverse = w.canvas.transform().inverse();
        let screen = w.canvas.size();
        let corners = [Vec2::ZERO, Vec2::new(screen.x, 0.0), screen, Vec2::new(0.0, screen.y)];
        let cells = corners.map(|c| (inverse.transform_point2(c) - Vec2::new(x, y)) / (t.tile * scale));
        let lo = cells.iter().copied().reduce(Vec2::min).unwrap_or_default().floor().max(Vec2::ZERO);
        let hi = cells.iter().copied().reduce(Vec2::max).unwrap_or_default().ceil().min(Vec2::new(t.columns as f32, t.rows as f32));
        let which = layer.map_or(0..t.layers.len(), |l| l..l + 1);
        p.size = Some(t.tile * scale);
        for l in which {
            for r in lo.y as i64..hi.y as i64 {
                for c in lo.x as i64..hi.x as i64 {
                    let Some(i) = t.get(l, c, r).checked_sub(1) else { continue };
                    let i = i as usize;
                    p.region = Some([(i % set_columns) as f32 * t.tile.x, (i / set_columns) as f32 * t.tile.y, t.tile.x, t.tile.y]);
                    let pos = Vec2::new(x + c as f32 * t.tile.x * scale, y + r as f32 * t.tile.y * scale);
                    w.canvas.sprite(map.texture, size, pos, &p);
                }
            }
        }
        Ok(())
    })
}

pub(crate) fn install(lua: &Lua, g: &Table) -> LuaResult<()> {
    let t = lua.create_table()?;
    t.set("new", lua.create_function(new)?)?;
    t.set("load", lua.create_function(load)?)?;
    g.set("Tilemap", t)?;
    let d: Table = g.get("draw")?;
    d.set("tilemap", lua.create_function(draw)?)?;
    d.set(
        "camera",
        lua.create_function(|lua, (Num(x), Num(y), ONum(zoom), ONum(rotation)): (Num, Num, ONum, ONum)| {
            let zoom = positive(zoom.unwrap_or(1.0), "draw.camera: zoom")?;
            with(lua, |w| {
                let center = w.canvas.size() * 0.5;
                w.canvas.translate(center);
                w.canvas.rotate(-rotation.unwrap_or(0.0));
                w.canvas.scale_by(Vec2::splat(zoom));
                w.canvas.translate(Vec2::new(-x, -y));
                Ok(())
            })
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(rows: &[&str]) -> Tiles {
        let data = rows.iter().flat_map(|r| r.chars()).map(|c| u32::from(c == '#')).collect();
        Tiles {
            columns: rows[0].len(),
            rows: rows.len(),
            tile: Vec2::splat(10.0),
            set_columns: 1,
            layers: vec![("main".into(), data)],
            solid: HashSet::from([1]),
        }
    }

    #[test]
    fn boxes_stop_flush_at_tiles_and_slide() {
        let m = map(&["....", "...#", "####"]);
        let size = Vec2::splat(8.0);
        let (p, h) = m.slide(Vec2::new(1.0, 0.0), size, Vec2::new(0.0, 50.0)).unwrap();
        assert_eq!((p, h), (Vec2::new(1.0, 12.0), Hits { down: true, ..Default::default() }));
        // Along the floor against the wall.
        let (p, h) = m.slide(p, size, Vec2::new(100.0, 3.0)).unwrap();
        assert_eq!(p, Vec2::new(22.0, 12.0));
        assert!(h.right && h.down && !h.left && !h.up);
        let (p, h) = m.slide(p, size, Vec2::new(-5.0, -5.0)).unwrap();
        assert_eq!((p, h), (Vec2::new(17.0, 7.0), Hits::default()));
        // Fast: nothing is skipped.
        assert!(m.slide(Vec2::new(1.0, -500.0), size, Vec2::new(0.0, 5000.0)).unwrap().1.down);
        assert_eq!(m.slide(Vec2::new(1.0, 5.0), size, Vec2::ZERO).unwrap(), (Vec2::new(1.0, 5.0), Hits::default()));
        // Thousands of tiles in one call: an error, not a cut-short move that skips walls.
        assert!(m.slide(Vec2::ZERO, size, Vec2::new(1e7, 0.0)).unwrap_err().contains("too much"));
        // Up against a ceiling.
        let m = map(&["####", "...."]);
        assert_eq!(m.slide(Vec2::new(1.0, 11.5), size, Vec2::new(0.0, -5.0)).unwrap().0, Vec2::new(1.0, 10.0));
    }

    #[test]
    fn tiled_files() {
        let json = serde_json::json!({
            "width": 2, "height": 1, "tilewidth": 16, "tileheight": 16,
            "layers": [{ "type": "tilelayer", "name": "ground", "data": [0, 0x8000_0005u32] }, { "type": "objectgroup", "name": "x" }],
            "tilesets": [{ "firstgid": 4, "columns": 8, "image": "../tiles.png",
                "tiles": [{ "id": 1, "properties": [{ "name": "solid", "type": "bool", "value": true }] }] }],
        });
        let (t, image) = Tiles::from_tiled(&json).unwrap();
        assert_eq!((t.layers.as_slice(), image.as_deref()), (&[("ground".to_string(), vec![0, 2])][..], Some("../tiles.png")));
        assert!(t.is_solid(1, 0) && !t.is_solid(0, 0) && !t.is_solid(9, 9));
        let mut bad = json.clone();
        bad["layers"][0]["data"] = serde_json::json!([1]);
        assert!(Tiles::from_tiled(&bad).is_err());
        bad["layers"][0]["data"] = serde_json::json!("base64");
        assert!(Tiles::from_tiled(&bad).unwrap_err().contains("CSV"));
        bad = json;
        bad["tilesets"][0] = serde_json::json!({ "firstgid": 1, "source": "a.tsj" });
        assert!(Tiles::from_tiled(&bad).unwrap_err().contains("Embed"));
        // What is not supported is refused, never drawn wrong.
        let mut two = serde_json::json!({ "width": 1, "height": 1, "tilewidth": 16, "tileheight": 16,
            "layers": [{ "type": "tilelayer", "name": "g", "data": [1] }],
            "tilesets": [{ "firstgid": 1, "columns": 1, "image": "a.png" }, { "firstgid": 2, "columns": 1, "image": "b.png" }] });
        assert!(Tiles::from_tiled(&two).unwrap_err().contains("2 tile sets"));
        two["tilesets"] = serde_json::json!([{ "firstgid": 1, "columns": 1, "image": "a.png", "margin": 2 }]);
        assert!(Tiles::from_tiled(&two).unwrap_err().contains("margin"));
        two["tilesets"] = serde_json::json!([{ "firstgid": 1, "columns": 1, "image": "a.png" }]);
        two["layers"] = serde_json::json!([{ "type": "group", "name": "walls", "layers": [] }]);
        assert!(Tiles::from_tiled(&two).unwrap_err().contains("group"));
        two["layers"] = serde_json::json!([{ "type": "tilelayer", "name": "g", "data": [1] }]);
        two["infinite"] = serde_json::json!(true);
        assert!(Tiles::from_tiled(&two).unwrap_err().contains("infinite"));
    }
}
