//! The JSON form of a [`Command`] (ADR 0005, devtools protocol 4).
//!
//! ```json
//! {"op":"set","node":"a1f3c09e","path":"body.mass","value":80.0}
//! {"op":"spawn","node":{"name":"Crate","components":{"transform":{"position":[0,1,0]}}},"parent":null,"index":null}
//! {"op":"batch","commands":[{"op":"delete","node":"a1f3c09e"},{"op":"reparent","node":"b2","parent":"c3"}]}
//! ```
//!
//! `{"op":"set","node":"@environment","path":"sun.intensity","value":2.0}` edits the scene environment (`sun`,
//! `ambient`, `background`, `fog`, `sky`); `@environment` is accepted by `set` only.
//!
//! `op` is one of `spawn`, `delete`, `set`, `reparent`, `add_component`, `remove_component`, `batch`, `restore`.
//!
//! Property values are [`spark_reflect::Value`]s in a natural JSON form ([`value_to_json`] / [`value_from_json`]):
//!
//! | JSON | Value |
//! |---|---|
//! | `true` | `Bool` |
//! | `5` (no fraction) | `Int` (for integer fields) |
//! | `5.0`, `0.25` | `Float` (for float fields: write the `.0`) |
//! | `"text"` | `Str` (also a unit enum variant) |
//! | `[x, y]`, `[x, y, z]`, `[x, y, z, w]` of numbers | `Vec2`, `Vec3`, `Vec4` (a color is a `Vec4`) |
//! | arrays in a reflected list of floats (including 2-4 elements), or any other array | `List` |
//! | `{"$variant":"cylinder","radius":0.5}` | `Enum` |
//! | `{"$color":[r,g,b,a]}`, `{"$node":"id"}`, `{"$asset":"path"}` | `Color`, `NodeRef`, `Asset` |
//! | `{"variant":"box","size":[1,1]}` from `docs/api.json` | `Enum` only for a reflected enum field; otherwise `Map` |
//! | other objects | `Map` |
//! | `null` | `None` |
//!
//! `Restore` carries exact in-process state (a quaternion bit for bit, texture and mesh handles) and has no JSON form:
//! the game keeps those commands and hands out `{"op":"restore","token":N}` instead. [`command_from_json`] asks a
//! resolver for the stored command, so a token is accepted anywhere a command is, also inside a `batch`.

use serde_json::{Map, Number, Value as Json};
use spark_core::doc::strip_transient;
use spark_core::{Command, MeshDoc, MeshSource, MeshState, NodeDoc, NodeId, Object, SceneDoc, registry::registry};
use spark_reflect::{FieldType, ReflectEnum, Value};

/// Why a JSON command could not be read (or written).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonError {
    /// Stable code: `bad_command`, `invalid_node_id`, `unknown_token`, `not_representable`.
    pub code: &'static str,
    pub message: String,
    /// Where in the command the problem is, e.g. `commands[1].node`.
    pub path: Option<String>,
}

impl JsonError {
    fn new(code: &'static str, path: &str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), path: (!path.is_empty()).then(|| path.to_string()) }
    }
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.path {
            Some(p) => write!(f, "{p}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for JsonError {}

type Res<T> = Result<T, JsonError>;

// ---------------------------------------------------------------------------------------------------------
// Values

fn f32_json(x: f32) -> Json {
    // The shortest text that reads back as the same f32 (0.1 stays 0.1 and not 0.10000000149011612).
    x.to_string().parse::<f64>().ok().and_then(Number::from_f64).map_or(Json::Null, Json::Number)
}

fn array(a: &[f32]) -> Json {
    Json::Array(a.iter().copied().map(f32_json).collect())
}

/// The JSON form of a value (see the module docs).
pub fn value_to_json(v: &Value) -> Json {
    match v {
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::Number((*i).into()),
        Value::Float(f) => Number::from_f64(*f).map_or(Json::Null, Json::Number),
        Value::Str(s) => Json::String(s.clone()),
        Value::Vec2(a) => array(a),
        Value::Vec3(a) => array(a),
        Value::Vec4(a) => array(a),
        Value::Color(a) => tagged("$color", array(a)),
        Value::Enum { variant, fields } => {
            let mut m = Map::new();
            m.insert("$variant".into(), Json::String(variant.clone()));
            for (k, f) in fields {
                m.insert(k.clone(), value_to_json(f));
            }
            Json::Object(m)
        }
        Value::List(l) => Json::Array(l.iter().map(value_to_json).collect()),
        Value::Map(pairs) => Json::Object(pairs.iter().map(|(k, v)| (k.clone(), value_to_json(v))).collect()),
        Value::NodeRef(s) => tagged("$node", Json::String(s.clone())),
        Value::Asset(s) => tagged("$asset", Json::String(s.clone())),
        Value::None => Json::Null,
    }
}

fn tagged(key: &str, v: Json) -> Json {
    let mut m = Map::new();
    m.insert(key.into(), v);
    Json::Object(m)
}

/// Reads the JSON form of a value. Never fails on shape (anything is some value); the registry validates types.
pub fn value_from_json(j: &Json) -> Res<Value> {
    value_at(j, "value")
}

fn floats<const N: usize>(a: &[Json]) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for (o, j) in out.iter_mut().zip(a) {
        *o = j.as_f64()? as f32;
    }
    Some(out)
}

fn value_at(j: &Json, at: &str) -> Res<Value> {
    typed_value_at(j, at, None)
}

fn unwrapped(mut ty: FieldType) -> FieldType {
    while let FieldType::Option(inner) = ty {
        ty = *inner;
    }
    ty
}

fn member_type(ty: FieldType, name: &str) -> Option<FieldType> {
    let FieldType::Struct(info) = unwrapped(ty) else { return None };
    info().field(name).map(|field| field.ty)
}

fn property_type(path: &str) -> Option<FieldType> {
    let mut parts = path.split('.');
    let component = registry().component(parts.next()?)?;
    parts.try_fold(FieldType::Struct(component.type_info), member_type)
}

// Use the declared field type only to disambiguate short numeric lists and API enum defaults.
// Free-form script values keep vector inference and ordinary map keys. The registry validates the result.
fn typed_value_at(j: &Json, at: &str, ty: Option<FieldType>) -> Res<Value> {
    Ok(match j {
        Json::Null => Value::None,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Json::String(s) => Value::Str(s.clone()),
        Json::Array(a) => {
            let item = match ty.map(unwrapped) {
                Some(FieldType::List(inner)) => Some(*inner),
                _ => None,
            };
            let vector = !matches!(item, Some(FieldType::Float)) && a.iter().all(Json::is_number);
            match (vector, a.len()) {
                (true, 2) => Value::Vec2(floats(a).expect("numbers")),
                (true, 3) => Value::Vec3(floats(a).expect("numbers")),
                (true, 4) => Value::Vec4(floats(a).expect("numbers")),
                _ => Value::List(a.iter().enumerate().map(|(i, x)| typed_value_at(x, &format!("{at}[{i}]"), item)).collect::<Res<_>>()?),
            }
        }
        Json::Object(m) => {
            // The devtools wire tag always wins. The API's plain "variant" key is not reserved in user maps.
            let tag =
                if !m.contains_key("$variant") && matches!(ty.map(unwrapped), Some(FieldType::Enum(_))) { "variant" } else { "$variant" };
            if let Some(Json::String(variant)) = m.get(tag) {
                let fields = m
                    .iter()
                    .filter(|(k, _)| *k != tag)
                    .map(|(k, v)| Ok((k.clone(), value_at(v, &format!("{at}.{k}"))?)))
                    .collect::<Res<_>>()?;
                return Ok(Value::Enum { variant: variant.clone(), fields });
            }
            if m.len() == 1 {
                let (k, v) = m.iter().next().expect("one entry");
                match (k.as_str(), v) {
                    ("$color", Json::Array(a)) => {
                        let c = floats::<4>(a).filter(|_| a.len() == 4);
                        return c.map(Value::Color).ok_or_else(|| JsonError::new("bad_command", at, "`$color` is [r, g, b, a]"));
                    }
                    ("$node", Json::String(s)) => return Ok(Value::NodeRef(s.clone())),
                    ("$asset", Json::String(s)) => return Ok(Value::Asset(s.clone())),
                    _ => {}
                }
            }
            Value::Map(
                m.iter()
                    .map(|(k, v)| {
                        let field = ty.and_then(|t| member_type(t, k));
                        Ok((k.clone(), typed_value_at(v, &format!("{at}.{k}"), field)?))
                    })
                    .collect::<Res<_>>()?,
            )
        }
    })
}

// ---------------------------------------------------------------------------------------------------------
// Nodes

/// A node (and its children) as JSON: `{"id","name","visible","components":{...},"lod":[...],"children":[...]}`.
fn node_to_json(n: &NodeDoc) -> Json {
    let mut o = Object::empty();
    o.transform = n.transform;
    o.material = n.material;
    o.body = n.body.clone();
    o.body2d = n.body2d.clone();
    o.vehicle = n.vehicle.clone();
    o.cloth = n.cloth.clone();
    o.light = n.light;
    o.emitter = n.emitter;
    o.trail = n.trail;
    o.spline = n.spline.clone();
    o.animator = n.animator.clone();
    o.decal = n.decal.clone();
    o.reflection_probe = n.reflection_probe;
    o.camera_rig = n.camera_rig;
    o.destructible = n.destructible.clone();
    o.terrain_spec = n.terrain_spec.clone();
    o.nav_agent = n.nav_agent.clone();
    o.nav_obstacle = n.nav_obstacle.clone();
    let mut comps = Map::new();
    if let Some(c) = &n.camera {
        comps.insert("camera".into(), value_to_json(&spark_reflect::Reflect::to_value(c)));
    }
    if let Some(s) = &n.script {
        comps.insert("script".into(), value_to_json(&s.to_value()));
    }
    for c in registry().components {
        if c.name != "mesh"
            && let Some(v) = (c.get)(&o)
        {
            // Local texture handles cannot be reconstructed on another host. Use a project path with
            // `set particles.texture` or `set trail.texture` after spawning.
            let v = if matches!(c.name, "particles" | "trail") { strip_transient(c.info(), v, false) } else { v };
            comps.insert(c.name.to_string(), value_to_json(&v));
        }
    }
    if !n.tags.is_empty() {
        comps.insert("tags".into(), Json::Array(n.tags.iter().cloned().map(Json::String).collect()));
    }
    let mut m = Map::new();
    if let Some(id) = &n.id {
        m.insert("id".into(), Json::String(id.to_string()));
    }
    m.insert("name".into(), Json::String(n.name.clone()));
    m.insert("visible".into(), Json::Bool(n.visible));
    if let Some(ms) = &n.mesh {
        comps.insert("mesh".into(), value_to_json(&ms.mesh.source.to_value()));
        if !ms.lod.is_empty() {
            let lod = ms.lod.iter().map(|(d, m)| {
                let mut e = Map::new();
                e.insert("distance".into(), f32_json(*d));
                e.insert("mesh".into(), value_to_json(&m.source.to_value()));
                Json::Object(e)
            });
            m.insert("lod".into(), Json::Array(lod.collect()));
        }
    }
    m.insert("components".into(), Json::Object(comps));
    if !n.children.is_empty() {
        m.insert("children".into(), Json::Array(n.children.iter().map(node_to_json).collect()));
    }
    Json::Object(m)
}

fn reflect_err(at: &str, e: spark_reflect::ReflectError) -> JsonError {
    JsonError::new("bad_command", at, e.to_string())
}

fn mesh_doc(j: &Json, at: &str) -> Res<MeshDoc> {
    let v = file_form_mesh(value_at(j, at)?);
    MeshSource::from_value(&v).map(MeshDoc::from_source).map_err(|e| reflect_err(at, e))
}

/// A mesh written the way a `.scene` file writes it, `{"primitive": "box", "size": [1, 1, 1]}`, as the enum the registry
/// reads (`{"$variant": "box", "size": ...}`). Agents copy what `scene_read` and the files show, so both forms work. An
/// `asset` mesh keeps its own `primitive` field (the part of a model), so only the built-in shapes are rewritten.
fn file_form_mesh(v: Value) -> Value {
    let Value::Map(pairs) = &v else { return v };
    let Some(Value::Str(variant)) = pairs.iter().find(|(k, _)| k == "primitive").map(|(_, v)| v) else { return v };
    if variant == "asset" || pairs.iter().any(|(k, _)| k == "path") {
        return v;
    }
    let fields = pairs.iter().filter(|(k, _)| k != "primitive").cloned().collect();
    Value::Enum { variant: variant.clone(), fields }
}

fn opt_array_field<'a>(m: &'a Map<String, Json>, key: &str, at: &str) -> Res<Option<&'a [Json]>> {
    match m.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Array(items)) => Ok(Some(items)),
        Some(_) => Err(JsonError::new("bad_command", &join(at, key), "expected an array or null")),
    }
}

fn node_from_json(j: &Json, at: &str) -> Res<NodeDoc> {
    let Json::Object(m) = j else { return Err(JsonError::new("bad_command", at, "a node is an object")) };
    for k in m.keys() {
        if !["id", "name", "visible", "components", "lod", "children"].contains(&k.as_str()) {
            return Err(JsonError::new(
                "bad_command",
                &format!("{at}.{k}"),
                "unknown node field (id, name, visible, components, lod, children)",
            ));
        }
    }
    let mut n = NodeDoc::default();
    if let Some(id) = m.get("id").filter(|v| !v.is_null()) {
        n.id = Some(node_id(id, &format!("{at}.id"))?);
    }
    if let Some(name) = m.get("name") {
        n.name = name.as_str().ok_or_else(|| JsonError::new("bad_command", &format!("{at}.name"), "expected a string"))?.to_string();
    }
    if let Some(v) = m.get("visible") {
        n.visible = v.as_bool().ok_or_else(|| JsonError::new("bad_command", &format!("{at}.visible"), "expected true or false"))?;
    }
    let mut o = Object::empty();
    let mut mesh = None;
    if let Some(Json::Object(comps)) = m.get("components") {
        let reg = registry();
        for (name, cj) in comps {
            let cat = format!("{at}.components.{name}");
            if name == "tags" {
                // Not a registry component, but addressed like one (path `tags`): a list of strings.
                let v = value_at(cj, &cat)?;
                registry().set_prop(&mut o, "tags", v).map_err(|e| reflect_err(&cat, e))?;
                continue;
            }
            let Some(info) = reg.component(name) else {
                let hint = spark_reflect::did_you_mean(name, reg.components.iter().map(|c| c.name));
                let hint = if hint.is_empty() { String::new() } else { format!(" (did you mean {}?)", hint.join(", ")) };
                return Err(JsonError::new("bad_command", &cat, format!("unknown component '{name}'{hint}")));
            };
            if name == "mesh" {
                mesh = Some(mesh_doc(cj, &cat)?);
                continue;
            }
            let v = typed_value_at(cj, &cat, Some(FieldType::Struct(info.type_info)))?;
            let res = if info.required { (info.set)(&mut o, "", v) } else { (info.add)(&mut o, Some(&v)) };
            res.map_err(|e| reflect_err(&cat, e))?;
        }
    } else if m.get("components").is_some_and(|c| !c.is_null()) {
        return Err(JsonError::new("bad_command", &format!("{at}.components"), "expected an object"));
    }
    n.camera = o.camera().copied();
    n.script = o.script().cloned();
    n.tags = o.tags().to_vec();
    n.animator = o.animator;
    n.transform = o.transform;
    n.material = o.material;
    n.body = o.body;
    n.body2d = o.body2d;
    n.vehicle = o.vehicle;
    n.cloth = o.cloth;
    n.light = o.light;
    n.emitter = o.emitter;
    n.trail = o.trail;
    n.spline = o.spline;
    n.decal = o.decal;
    n.reflection_probe = o.reflection_probe;
    n.camera_rig = o.camera_rig;
    n.destructible = o.destructible;
    n.terrain_spec = o.terrain_spec;
    n.nav_agent = o.nav_agent;
    n.nav_obstacle = o.nav_obstacle;
    let levels = opt_array_field(m, "lod", at)?;
    if levels.is_some() && mesh.is_none() {
        return Err(JsonError::new("bad_command", &join(at, "lod"), "lod requires a base mesh in components.mesh"));
    }
    if let Some(mesh) = mesh {
        let mut lod = Vec::new();
        if let Some(levels) = levels {
            for (i, l) in levels.iter().enumerate() {
                let lat = format!("{at}.lod[{i}]");
                let d = l
                    .get("distance")
                    .and_then(Json::as_f64)
                    .filter(|d| (0.0..=f64::from(f32::MAX)).contains(d))
                    .ok_or_else(|| JsonError::new("bad_command", &join(&lat, "distance"), "expected a non-negative finite f32"))?;
                let src = l.get("mesh").ok_or_else(|| JsonError::new("bad_command", &lat, "missing `mesh`"))?;
                lod.push((d as f32, mesh_doc(src, &format!("{lat}.mesh"))?));
            }
        }
        n.mesh = Some(MeshState { mesh, lod });
    }
    if let Some(kids) = opt_array_field(m, "children", at)? {
        for (i, k) in kids.iter().enumerate() {
            n.children.push(node_from_json(k, &format!("{at}.children[{i}]"))?);
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------------------------------------
// Commands

fn opt_id(id: &Option<NodeId>) -> Json {
    id.as_ref().map_or(Json::Null, |i| Json::String(i.to_string()))
}

fn opt_index(i: &Option<usize>) -> Json {
    i.map_or(Json::Null, |i| Json::Number(i.into()))
}

/// The JSON form of a command. `Restore` has none (the game hands out a token instead): `not_representable`.
pub fn command_to_json(cmd: &Command) -> Res<Json> {
    let mut m = Map::new();
    let mut put = |k: &str, v: Json| {
        m.insert(k.to_string(), v);
    };
    match cmd {
        Command::Spawn { subtree, parent, index } => {
            put("op", "spawn".into());
            put("node", node_to_json(&subtree.root));
            put("parent", opt_id(parent));
            put("index", opt_index(index));
        }
        Command::Delete { node } => {
            put("op", "delete".into());
            put("node", node.to_string().into());
        }
        Command::SetProperty { node, path, value } => {
            put("op", "set".into());
            put("node", node.to_string().into());
            put("path", path.clone().into());
            put("value", value_to_json(value));
        }
        Command::Reparent { node, parent, index } => {
            put("op", "reparent".into());
            put("node", node.to_string().into());
            put("parent", opt_id(parent));
            put("index", opt_index(index));
        }
        Command::AddComponent { node, component, value } => {
            put("op", "add_component".into());
            put("node", node.to_string().into());
            put("component", component.clone().into());
            put("value", value.as_ref().map_or(Json::Null, value_to_json));
        }
        Command::RemoveComponent { node, component } => {
            put("op", "remove_component".into());
            put("node", node.to_string().into());
            put("component", component.clone().into());
        }
        Command::Restore { .. } => {
            return Err(JsonError::new("not_representable", "", "a restore command holds exact in-process state and has no JSON form"));
        }
        Command::Batch(cmds) => {
            put("op", "batch".into());
            put("commands", Json::Array(cmds.iter().map(command_to_json).collect::<Res<_>>()?));
        }
    }
    Ok(Json::Object(m))
}

fn node_id(j: &Json, at: &str) -> Res<NodeId> {
    let s = j.as_str().ok_or_else(|| JsonError::new("invalid_node_id", at, "a node id is a string"))?;
    NodeId::new(s).map_err(|e| JsonError::new("invalid_node_id", at, e.to_string()))
}

/// A node address: a node id or the reserved `@environment`.
fn node_addr(j: &Json, at: &str) -> Res<NodeId> {
    let s = j.as_str().ok_or_else(|| JsonError::new("invalid_node_id", at, "a node id is a string"))?;
    NodeId::address(s).map_err(|e| JsonError::new("invalid_node_id", at, e.to_string()))
}

fn field<'a>(m: &'a Map<String, Json>, k: &str, at: &str) -> Res<&'a Json> {
    m.get(k).ok_or_else(|| JsonError::new("bad_command", at, format!("missing `{k}`")))
}

fn string(m: &Map<String, Json>, k: &str, at: &str) -> Res<String> {
    let kat = join(at, k);
    field(m, k, at)?.as_str().map(str::to_string).ok_or_else(|| JsonError::new("bad_command", &kat, "expected a string"))
}

fn join(at: &str, k: &str) -> String {
    if at.is_empty() { k.to_string() } else { format!("{at}.{k}") }
}

fn node_field(m: &Map<String, Json>, k: &str, at: &str) -> Res<NodeId> {
    node_addr(field(m, k, at)?, &join(at, k))
}

fn opt_node_field(m: &Map<String, Json>, k: &str, at: &str) -> Res<Option<NodeId>> {
    match m.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(j) => node_addr(j, &join(at, k)).map(Some),
    }
}

fn opt_index_field(m: &Map<String, Json>, k: &str, at: &str) -> Res<Option<usize>> {
    match m.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(j) => j
            .as_u64()
            .map(|i| Some(i as usize))
            .ok_or_else(|| JsonError::new("bad_command", &join(at, k), "expected a non-negative integer")),
    }
}

/// Reads a command. `resolve` maps a `restore` token to the command the game stored for it.
pub fn command_from_json(j: &Json, resolve: &dyn Fn(u64) -> Option<Command>) -> Res<Command> {
    command_at(j, "", resolve)
}

fn command_at(j: &Json, at: &str, resolve: &dyn Fn(u64) -> Option<Command>) -> Res<Command> {
    let Json::Object(m) = j else { return Err(JsonError::new("bad_command", at, "a command is an object with an `op`")) };
    let op = string(m, "op", at)?;
    Ok(match op.as_str() {
        "spawn" => Command::Spawn {
            subtree: SceneDoc::new(node_from_json(field(m, "node", at)?, &join(at, "node"))?),
            parent: opt_node_field(m, "parent", at)?,
            index: opt_index_field(m, "index", at)?,
        },
        "delete" => Command::Delete { node: node_field(m, "node", at)? },
        "set" => {
            let node = node_field(m, "node", at)?;
            let path = string(m, "path", at)?;
            let value = typed_value_at(field(m, "value", at)?, &join(at, "value"), property_type(&path))?;
            Command::SetProperty { node, path, value }
        }
        "reparent" => Command::Reparent {
            node: node_field(m, "node", at)?,
            parent: opt_node_field(m, "parent", at)?,
            index: opt_index_field(m, "index", at)?,
        },
        "add_component" => {
            let node = node_field(m, "node", at)?;
            let component = string(m, "component", at)?;
            let value = match m.get("value") {
                None | Some(Json::Null) => None,
                Some(v) => Some(typed_value_at(v, &join(at, "value"), property_type(&component))?),
            };
            Command::AddComponent { node, component, value }
        }
        "remove_component" => Command::RemoveComponent { node: node_field(m, "node", at)?, component: string(m, "component", at)? },
        "batch" => {
            let Json::Array(list) = field(m, "commands", at)? else {
                return Err(JsonError::new("bad_command", &join(at, "commands"), "expected an array of commands"));
            };
            let mut out = Vec::with_capacity(list.len());
            for (i, c) in list.iter().enumerate() {
                out.push(command_at(c, &format!("{}[{i}]", join(at, "commands")), resolve)?);
            }
            Command::Batch(out)
        }
        "restore" => {
            let token = field(m, "token", at)?
                .as_u64()
                .ok_or_else(|| JsonError::new("bad_command", &join(at, "token"), "expected a non-negative integer"))?;
            resolve(token).ok_or_else(|| {
                JsonError::new("unknown_token", &join(at, "token"), format!("restore token {token} is unknown or expired"))
            })?
        }
        other => {
            let ops = ["spawn", "delete", "set", "reparent", "add_component", "remove_component", "batch", "restore"];
            let hint = spark_reflect::did_you_mean(other, ops);
            let hint =
                if hint.is_empty() { format!(" (one of {})", ops.join(", ")) } else { format!(" (did you mean {}?)", hint.join(", ")) };
            return Err(JsonError::new("bad_command", &join(at, "op"), format!("unknown op '{other}'{hint}")));
        }
    })
}

/// Whether the exact form of the command matters for undo: it contains a `Restore` or a `Spawn` (the inverse of a
/// `Delete` carries the captured subtree with texture and mesh handles). The game keeps such inverses and hands out a
/// token instead of their JSON.
pub fn needs_token(cmd: &Command) -> bool {
    match cmd {
        Command::Restore { .. } | Command::Spawn { .. } => true,
        Command::Batch(v) => v.iter().any(needs_token),
        _ => false,
    }
}

/// The command with whole numbers in values turned into floats (`Some` only if something changed). JSON has one
/// number type, so `"value": 5` reads as an integer; a float field rejects that, and this lets the game retry.
pub fn widen_ints(cmd: &Command) -> Option<Command> {
    fn widen(v: &Value) -> Option<Value> {
        match v {
            Value::Int(i) => Some(Value::Float(*i as f64)),
            Value::List(l) => {
                let new: Vec<Option<Value>> = l.iter().map(widen).collect();
                new.iter()
                    .any(Option::is_some)
                    .then(|| Value::List(l.iter().zip(new).map(|(o, n)| n.unwrap_or_else(|| o.clone())).collect()))
            }
            Value::Map(p) => {
                let new: Vec<Option<Value>> = p.iter().map(|(_, v)| widen(v)).collect();
                new.iter()
                    .any(Option::is_some)
                    .then(|| Value::Map(p.iter().zip(new).map(|((k, o), n)| (k.clone(), n.unwrap_or_else(|| o.clone()))).collect()))
            }
            _ => None,
        }
    }
    match cmd {
        Command::SetProperty { node, path, value } => {
            widen(value).map(|value| Command::SetProperty { node: node.clone(), path: path.clone(), value })
        }
        Command::AddComponent { node, component, value: Some(v) } => {
            widen(v).map(|v| Command::AddComponent { node: node.clone(), component: component.clone(), value: Some(v) })
        }
        Command::Batch(v) => {
            let new: Vec<Option<Command>> = v.iter().map(widen_ints).collect();
            new.iter()
                .any(Option::is_some)
                .then(|| Command::Batch(v.iter().zip(new).map(|(o, n)| n.unwrap_or_else(|| o.clone())).collect()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spark_core::{Body, ComponentState, Light, Transform, glam::Vec3};

    fn nid(s: &str) -> NodeId {
        NodeId::new(s).unwrap()
    }

    fn none(_: u64) -> Option<Command> {
        None
    }

    fn round_trip(c: &Command) -> Command {
        let j = command_to_json(c).unwrap();
        // through text, like on the wire
        let j: Json = serde_json::from_str(&serde_json::to_string(&j).unwrap()).unwrap();
        command_from_json(&j, &none).unwrap()
    }

    #[test]
    fn every_command_with_a_json_form_round_trips() {
        let mut crate_node = NodeDoc::named("Crate");
        crate_node.id = Some(nid("crate1"));
        crate_node.transform = Transform { position: Vec3::new(1.0, 0.1, -3.5), ..Transform::IDENTITY };
        crate_node.body = Some(Body::default());
        crate_node.light = Some(Light::default());
        crate_node.emitter = Some(spark_core::particles::ParticleSpec::default());
        crate_node.camera = Some(Default::default());
        crate_node.tags = vec!["enemy".into(), "boss".into()];
        crate_node.mesh = Some(MeshState { mesh: MeshDoc::from_source(MeshSource::Cube { size: 2.0 }), lod: Vec::new() });
        let mut child = NodeDoc::named("Child");
        child.visible = false;
        crate_node.children.push(child);
        let cmds = [
            Command::Spawn { subtree: SceneDoc::new(crate_node), parent: Some(nid("root")), index: Some(2) },
            Command::Spawn { subtree: SceneDoc::new(NodeDoc::named("x")), parent: None, index: None },
            Command::Delete { node: nid("a1") },
            Command::SetProperty { node: nid("a1"), path: "body.mass".into(), value: Value::Float(80.0) },
            Command::SetProperty { node: nid("a1"), path: "transform.position".into(), value: Value::Vec3([1.0, 2.0, 0.1]) },
            Command::SetProperty { node: nid("a1"), path: "name".into(), value: Value::Str("hi".into()) },
            Command::SetProperty { node: nid("a1"), path: "material.shader".into(), value: Value::None },
            Command::Reparent { node: nid("a1"), parent: Some(nid("b2")), index: Some(0) },
            Command::Reparent { node: nid("a1"), parent: None, index: None },
            Command::AddComponent { node: nid("a1"), component: "body".into(), value: None },
            Command::AddComponent {
                node: nid("a1"),
                component: "mesh".into(),
                value: Some(Value::Enum { variant: "cylinder".into(), fields: vec![("radius".into(), Value::Float(0.5))] }),
            },
            Command::SetProperty { node: nid("a1"), path: "camera.fov".into(), value: Value::Float(75.0) },
            Command::SetProperty {
                node: nid("a1"),
                path: "tags".into(),
                value: Value::List(vec![Value::Str("a".into()), Value::Str("b".into())]),
            },
            Command::AddComponent { node: nid("a1"), component: "camera".into(), value: None },
            Command::AddComponent {
                node: nid("a1"),
                component: "script".into(),
                value: Some(Value::Map(vec![
                    ("path".into(), Value::Str("src/door.luau".into())),
                    ("props".into(), Value::Map(vec![("speed".into(), Value::Int(2))])),
                ])),
            },
            Command::SetProperty { node: nid("a1"), path: "script.props.speed".into(), value: Value::Int(5) },
            Command::SetProperty { node: nid("a1"), path: "particles.rate".into(), value: Value::Float(12.5) },
            Command::SetProperty { node: nid("a1"), path: "particles.seed".into(), value: Value::Int(9) },
            Command::SetProperty {
                node: nid("a1"),
                path: "particles.grid".into(),
                value: Value::Map(vec![("columns".into(), Value::Int(2)), ("rows".into(), Value::Int(4))]),
            },
            Command::SetProperty {
                node: nid("a1"),
                path: "particles.color".into(),
                // A JSON object is sorted by key, so the map comes back in that order.
                value: Value::Map(vec![
                    ("end".into(), Value::Color([1.0, 0.5, 0.0, 0.0])),
                    ("start".into(), Value::Color([1.0, 0.5, 0.0, 1.0])),
                ]),
            },
            Command::AddComponent { node: nid("a1"), component: "particles".into(), value: None },
            Command::RemoveComponent { node: nid("a1"), component: "script".into() },
            Command::RemoveComponent { node: nid("a1"), component: "light".into() },
            Command::RemoveComponent { node: nid("a1"), component: "particles".into() },
            Command::Batch(vec![
                Command::Delete { node: nid("a1") },
                Command::Batch(vec![Command::SetProperty { node: nid("b"), path: "visible".into(), value: Value::Bool(false) }]),
            ]),
        ];
        for c in &cmds {
            assert_eq!(&round_trip(c), c, "{c:?}");
        }
    }

    #[test]
    fn restore_has_no_json_form_but_a_token_resolves_anywhere() {
        let restore = Command::Restore { node: nid("a1"), state: ComponentState::Transform(Transform::IDENTITY) };
        assert_eq!(command_to_json(&restore).unwrap_err().code, "not_representable");
        assert_eq!(command_to_json(&Command::Batch(vec![restore.clone()])).unwrap_err().code, "not_representable");
        assert!(needs_token(&Command::Batch(vec![restore.clone()])));
        assert!(!needs_token(&Command::Delete { node: nid("a1") }));
        let stored = restore.clone();
        let j: Json = serde_json::from_str(r#"{"op":"batch","commands":[{"op":"restore","token":7}]}"#).unwrap();
        let c = command_from_json(&j, &|t| (t == 7).then(|| stored.clone())).unwrap();
        assert_eq!(c, Command::Batch(vec![restore]));
        let err = command_from_json(&j, &none).unwrap_err();
        assert_eq!((err.code, err.path.as_deref()), ("unknown_token", Some("commands[0].token")));
    }

    #[test]
    fn values_round_trip() {
        let vals = [
            Value::Bool(true),
            Value::Int(-4),
            Value::Float(0.25),
            Value::Str("a".into()),
            Value::Vec2([1.0, 2.5]),
            Value::Vec3([0.1, 0.2, 0.3]),
            Value::Vec4([0.0, 1.0, 2.0, 3.0]),
            Value::Color([1.0, 0.5, 0.25, 1.0]),
            Value::Enum { variant: "sphere".into(), fields: vec![("radius".into(), Value::Float(1.5))] },
            Value::unit("dynamic"),
            Value::List(vec![Value::Str("a".into()), Value::Int(1)]),
            Value::Map(vec![("a".into(), Value::Int(1)), ("b".into(), Value::None)]),
            Value::NodeRef("n1".into()),
            Value::Asset("a/b.png".into()),
            Value::None,
        ];
        for v in vals {
            let j = value_to_json(&v);
            let back = value_from_json(&j).unwrap();
            // maps are sorted by key in JSON; these are already sorted
            assert_eq!(back, v, "{j}");
        }
    }

    /// An agent in the editor copied what `scene_read` and the `.scene` files show: a mesh table with `primitive`, a hex
    /// colour string. Both used to fail ("expected enum, got map", "expected color, got string") and took it 7-9 tries.
    #[test]
    fn the_scene_file_forms_of_a_mesh_and_a_colour_are_accepted() {
        let cmd = |s: &str| command_from_json(&serde_json::from_str(s).unwrap(), &none).unwrap();
        let bad = |s: &str| command_from_json(&serde_json::from_str(s).unwrap(), &none).unwrap_err().to_string();
        let spawn = cmd(
            r##"{"op":"spawn","node":{"id":"c1","name":"Red","components":{"transform":{"position":[0,1,0]},"mesh":{"primitive":"box","size":[1,2,1]},"material":{"color":"#ff0000"}}}}"##,
        );
        let mut w = spark_core::World::new();
        w.apply(&spawn).expect("the file forms apply");
        let id = w.scene.find("Red").expect("spawned");
        let o = &w.scene[id];
        assert_eq!(o.material.color, spark_core::Color::rgb(1.0, 0.0, 0.0));
        assert!(o.mesh.is_some());
        // The one-key form of an enum works too, and a wrong shape lists the variants.
        cmd(r#"{"op":"spawn","node":{"id":"c2","components":{"mesh":{"cube":{"size":2.0}}}}}"#);
        let e = bad(r#"{"op":"spawn","node":{"components":{"mesh":[1,2]}}}"#);
        assert!(e.contains("cube") && e.contains("box") && e.contains("sphere"), "{e}");
        // The spawn example in the `scene_apply` tool description (crates/spark-cli/src/mcp_scene.rs) is what agents
        // copy: it must apply as written.
        let example = cmd(
            r##"{"op":"spawn","node":{"id":"crate1","name":"Crate","components":{"transform":{"position":[0,1,0]},"mesh":{"primitive":"box","size":[1,1,1]},"material":{"color":"#d8a45a"},"body":{"kind":"dynamic"}}},"parent":null}"##,
        );
        w.apply(&example).expect("the documented example applies");
        w.apply(&cmd(r#"{"op":"set","node":"crate1","path":"transform.position","value":[0,2,0]}"#)).expect("and the set example");
    }

    #[test]
    fn mistakes_name_the_place() {
        let bad = |s: &str| command_from_json(&serde_json::from_str(s).unwrap(), &none).unwrap_err();
        let e = bad(r#"{"op":"sett","node":"a","path":"x","value":1}"#);
        assert!(e.message.contains("did you mean set"), "{e}");
        let e = bad(r#"{"op":"batch","commands":[{"op":"delete","node":"UPPER"}]}"#);
        assert_eq!((e.code, e.path.as_deref()), ("invalid_node_id", Some("commands[0].node")));
        let e = bad(r#"{"op":"set","node":"a","path":"x"}"#);
        assert_eq!(e.path, None);
        assert!(e.message.contains("missing `value`"));
        let e = bad(r#"{"op":"spawn","node":{"components":{"bodyy":{}}}}"#);
        assert!(e.message.contains("did you mean body"), "{e}");
    }

    #[test]
    fn spawn_keeps_authored_components_on_children_across_the_wire() {
        let request = serde_json::json!({
            "op": "spawn", "node": {"name": "Room", "children": [{
                "name": "Anchor", "components": {
                    "vehicle": {"engine_force": 3350.0, "wheels": [{"position": [1.25, 0, 0], "steer": true}]},
                    "cloth": {"columns": 4, "rows": 3, "pins": [{"col": 2, "row": 1}]},
                    "trail": {"width": 0.375, "length_seconds": 1.75},
                    "spline": {"kind": "bezier", "points": [[0, 0, 0], [1, 2, 3], [4, 2, 0]]},
                    "decal": {"texture": "marks/line.png"},
                    "reflection_probe": {"resolution": 256, "update": "Always"},
                    "camera_rig": {"distance": 9.5},
                    "destructible": {"pieces": 18},
                    "terrain": {"width": 128.0},
                    "nav_agent": {"speed": 6.25},
                    "nav_obstacle": {"carve": false}
                }
            }]}
        });
        let spawn = command_from_json(&request, &none).unwrap();
        let received = round_trip(&spawn);
        assert_eq!(received, spawn);
        let mut world = spark_core::World::new();
        world.apply(&received).unwrap();
        let anchor = &world.scene[world.scene.find("Anchor").unwrap()];
        let vehicle = anchor.vehicle.as_ref().unwrap();
        assert_eq!(vehicle.tuning.engine_force, 3350.0);
        assert!(vehicle.wheels[0].steer);
        assert_eq!(vehicle.wheels[0].position, Vec3::new(1.25, 0.0, 0.0));
        let cloth = anchor.cloth.as_ref().unwrap();
        assert_eq!((cloth.columns, cloth.rows), (4, 3));
        assert!(cloth.is_pinned(2, 1));
        let trail = anchor.trail.unwrap();
        assert_eq!((trail.width, trail.length_seconds), (0.375, 1.75));
        let spline = anchor.spline.as_ref().unwrap();
        assert_eq!(spline.kind.name(), "bezier");
        assert_eq!(spline.points[1], Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(anchor.decal.as_ref().unwrap().texture, "marks/line.png");
        let probe = anchor.reflection_probe.unwrap();
        assert_eq!((probe.resolution, probe.update.as_str()), (256, "always"));
        assert_eq!(anchor.camera_rig.unwrap().distance, 9.5);
        assert_eq!(anchor.destructible.as_ref().unwrap().pieces, 18);
        assert_eq!(anchor.terrain_spec.as_ref().unwrap().width, 128.0);
        assert_eq!(anchor.nav_agent.as_ref().unwrap().speed, 6.25);
        assert!(!anchor.nav_obstacle.as_ref().unwrap().carve);
    }

    #[test]
    fn api_shape_defaults_apply_as_enums_without_reserving_variant_in_maps() {
        use serde_json::json;
        use spark_core::Shape2d;
        let api: Json = serde_json::from_str(include_str!("../../../docs/api.json")).unwrap();
        let body = api["components"]["components"].as_array().unwrap().iter().find(|c| c["name"] == "body2d").unwrap();
        let shape = body["fields"].as_array().unwrap().iter().find(|f| f["name"] == "shape").unwrap();
        let default = &shape["default"];
        assert_eq!(default["variant"], "box");
        let user = json!({"variant":"box","label":"custom"});
        assert_eq!(value_to_json(&value_from_json(&user).unwrap()), user);
        assert!(matches!(typed_value_at(&user, "value", property_type("body2d")).unwrap(), Value::Map(_)));

        let parse = |j| command_from_json(&j, &none).unwrap();
        let spawn = parse(json!({"op":"spawn","node":{"id":"hero","name":"Hero","components":{
            "body2d":{"shape":{"variant":"circle","radius":2.5}}
        }}}));
        let mut world = spark_core::World::new();
        world.apply(&round_trip(&spawn)).unwrap();
        let id = world.scene.find("Hero").unwrap();
        assert_eq!(world.scene[id].body2d.as_ref().unwrap().shape, Shape2d::Circle { radius: 2.5 });

        let set = parse(json!({"op":"set","node":"hero","path":"body2d.shape","value":default}));
        let wire = command_to_json(&set).unwrap();
        assert_eq!(wire["value"]["$variant"], "box");
        assert!(wire["value"].get("variant").is_none());
        world.apply(&round_trip(&set)).unwrap();
        assert_eq!(world.scene[id].body2d.as_ref().unwrap().shape, Shape2d::default());
    }

    #[test]
    fn short_gear_lists_survive_spawn_set_undo_and_add_without_retyping_vectors() {
        use serde_json::json;
        let wire = |request: Json| round_trip(&command_from_json(&request, &none).unwrap());
        let spawn = wire(json!({"op":"spawn", "node":{"id":"car", "name":"Car", "components":{
            "transform":{"position":[3,2,1]},
            "vehicle":{"drivetrain":{"gears":[3.8,2.4,1.7,1.3]}}
        }}}));
        let mut world = spark_core::World::new();
        world.apply(&spawn).unwrap();
        let id = world.scene.find("Car").unwrap();
        let gears = |w: &spark_core::World| w.scene[id].vehicle.as_ref().unwrap().drivetrain.as_ref().unwrap().gears.clone();
        assert_eq!(gears(&world), [3.8, 2.4, 1.7, 1.3]);
        assert_eq!(world.scene[id].transform.position, Vec3::new(3.0, 2.0, 1.0));
        assert_eq!(value_from_json(&json!([3, 2, 1])).unwrap(), Value::Vec3([3.0, 2.0, 1.0]));

        let set = wire(json!({"op":"set", "node":"car", "path":"vehicle.drivetrain.gears", "value":[3,2,1]}));
        let undo = world.apply(&set).unwrap().inverse;
        assert_eq!(gears(&world), [3.0, 2.0, 1.0]);
        let restored = round_trip(&undo);
        assert!(matches!(&restored, Command::SetProperty { value: Value::List(items), .. } if items.len() == 4));
        world.apply(&restored).unwrap();
        assert_eq!(gears(&world), [3.8, 2.4, 1.7, 1.3]);

        let add = wire(json!({"op":"add_component", "node":"car", "component":"vehicle", "value":{"drivetrain":{"gears":[2.5,1.4]}}}));
        world.apply(&add).unwrap();
        assert_eq!(gears(&world), [2.5, 1.4]);
    }

    #[test]
    fn spawn_omits_local_trail_handles_but_keeps_the_ribbon() {
        let mut node = NodeDoc::named("Ribbon");
        node.trail = Some(spark_core::trail::TrailSpec { width: 0.625, texture: Some(spark_core::TextureId(7)), ..Default::default() });
        let cmd = Command::Spawn { subtree: SceneDoc::new(node), parent: None, index: None };
        let json = command_to_json(&cmd).unwrap();
        assert!(json.pointer("/node/components/trail/texture").is_none());
        let Command::Spawn { subtree, .. } = round_trip(&cmd) else { panic!() };
        let trail = subtree.root.trail.unwrap();
        assert_eq!(trail.width, 0.625);
        assert_eq!(trail.texture, None);
    }

    #[test]
    fn spawn_rejects_malformed_subtrees_instead_of_silently_truncating_them() {
        use serde_json::json;
        let mesh = json!({"primitive":"cube", "size":1.0});
        let level = json!({"distance": 8, "mesh": mesh});
        for (node, path) in [
            (json!({"children": {}}), "node.children"),
            (json!({"children":[{"name":"ok"}, {"children":false}]}), "node.children[1].children"),
            (json!({"components":{"mesh":mesh}, "lod": level}), "node.lod"),
            (json!({"lod":[]}), "node.lod"),
            (json!({"children":[{"lod":[level]}]}), "node.children[0].lod"),
            (json!({"components":{"mesh":mesh}, "lod":[{"distance":1e80, "mesh":mesh}]}), "node.lod[0].distance"),
        ] {
            let err = command_from_json(&json!({"op":"spawn", "node":node}), &none).unwrap_err();
            assert_eq!(err.code, "bad_command", "{err}");
            assert_eq!(err.path.as_deref(), Some(path), "{err}");
        }
        let nulls = json!({"op":"spawn", "node":{"children":null, "lod":null, "components":null}, "parent":null, "index":null});
        assert_eq!(command_from_json(&nulls, &none).unwrap(), command_from_json(&json!({"op":"spawn", "node":{}}), &none).unwrap());
        let valid = json!({"op":"spawn", "node":{"components":{"mesh":mesh}, "lod":[level], "children":[]}});
        let cmd = command_from_json(&valid, &none).unwrap();
        let Command::Spawn { subtree, .. } = round_trip(&cmd) else { panic!() };
        assert_eq!(subtree.root.mesh.unwrap().lod[0].0, 8.0);
    }

    #[test]
    fn spawn_with_camera_and_tags_and_set_them_on_a_world() {
        let cmd = |s: &str| command_from_json(&serde_json::from_str(s).unwrap(), &none).unwrap();
        let spawn = cmd(r#"{"op":"spawn","node":{"id":"cam1","name":"Cam","components":{"camera":{"fov":50.0},"tags":["main","cam"]}}}"#);
        let Command::Spawn { subtree, .. } = &spawn else { panic!() };
        assert_eq!(subtree.root.camera.as_ref().map(|c| c.fov), Some(50.0));
        assert_eq!(subtree.root.tags, ["main", "cam"]);
        let mut w = spark_core::World::new();
        w.apply(&spawn).unwrap();
        w.apply(&cmd(r#"{"op":"set","node":"cam1","path":"camera.fov","value":70.0}"#)).unwrap();
        w.apply(&cmd(r#"{"op":"set","node":"cam1","path":"tags","value":["x"]}"#)).unwrap();
        let id = w.scene.find("Cam").unwrap();
        assert_eq!(w.scene[id].camera().map(|c| c.fov), Some(70.0));
        assert_eq!(w.scene[id].tags(), ["x"]);
        let bad = command_from_json(&serde_json::from_str(r#"{"op":"spawn","node":{"components":{"tags":[""]}}}"#).unwrap(), &none);
        assert!(bad.is_err());
        // A script in a spawned node, then a command on its props.
        let with_script =
            cmd(r#"{"op":"spawn","node":{"id":"s1","name":"S","components":{"script":{"path":"src/s.luau","props":{"speed":2}}}}}"#);
        assert_eq!(&round_trip(&with_script), &with_script);
        w.apply(&with_script).unwrap();
        w.apply(&cmd(r#"{"op":"set","node":"s1","path":"script.props.speed","value":9}"#)).unwrap();
        let s = w.scene.find("S").unwrap();
        assert_eq!(w.scene[s].script().unwrap().props, vec![("speed".to_string(), Value::Int(9))]);
    }

    #[test]
    fn an_emitter_component_round_trips_between_the_editor_and_the_game() {
        use spark_core::particles::ParticleSpec;
        let json = |s: &str| serde_json::from_str(s).unwrap();
        let cmd = |s: &str| command_from_json(&json(s), &none).unwrap();
        let spec = ParticleSpec { rate: 30.0, life: [0.5, 1.5], seed: 9, max: 500, ..ParticleSpec::default() };

        // A captured subtree (the inverse of a delete) or a spawn keeps its emitter on the wire: the components of a
        // node carry it like body / light do.
        let mut node = NodeDoc::named("Fire");
        node.id = Some(nid("fire1"));
        node.emitter = Some(spec);
        let spawn = Command::Spawn { subtree: SceneDoc::new(node), parent: None, index: None };
        assert_eq!(round_trip(&spawn), spawn);
        let j = command_to_json(&spawn).unwrap();
        assert_eq!(j.pointer("/node/components/particles/rate"), Some(&serde_json::json!(30.0)), "{j}");
        let mut w = spark_core::World::new();
        w.apply(&spawn).unwrap();
        let id = w.scene.find("Fire").unwrap();
        assert_eq!(w.scene[id].emitter, Some(spec));

        // The texture is a runtime handle: it has no JSON form (a value cannot make one), so it is left out and the
        // node still spawns; the editor sets a texture by project path with `set particles.texture`.
        let mut smoke = NodeDoc::named("Smoke");
        smoke.id = Some(nid("smoke1"));
        smoke.emitter = Some(ParticleSpec { texture: Some(spark_core::TextureId(3)), ..ParticleSpec::default() });
        let with_texture = Command::Spawn { subtree: SceneDoc::new(smoke), parent: None, index: None };
        let j = command_to_json(&with_texture).unwrap();
        assert!(j.pointer("/node/components/particles/texture").is_none(), "{j}");
        w.apply(&command_from_json(&json(&serde_json::to_string(&j).unwrap()), &none).unwrap()).unwrap();

        // The property commands of the emitter: a number, and the two fields the registry reflects as structs
        // (`grid = { columns, rows }`, `color = { start, end }`).
        let set = cmd(r#"{"op":"set","node":"fire1","path":"particles.rate","value":3.0}"#);
        assert_eq!(round_trip(&set), set);
        w.apply(&set).unwrap();
        assert_eq!(w.scene[id].emitter.map(|s| s.rate), Some(3.0));
        let grid = cmd(r#"{"op":"set","node":"fire1","path":"particles.grid","value":{"columns":2,"rows":4}}"#);
        assert_eq!(round_trip(&grid), grid);
        w.apply(&grid).unwrap();
        assert_eq!(w.scene[id].emitter.map(|s| s.grid), Some([2, 4]));
        let fade = cmd(
            r#"{"op":"set","node":"fire1","path":"particles.color","value":{"start":{"$color":[1.0,0.5,0.0,1.0]},"end":{"$color":[1.0,0.5,0.0,0.0]}}}"#,
        );
        assert_eq!(round_trip(&fade), fade);
        w.apply(&fade).unwrap();
        assert_eq!(w.scene[id].emitter.map(|s| s.color[0]), Some(spark_core::Color::rgba(1.0, 0.5, 0.0, 1.0)));
        let shape = cmd(r#"{"op":"set","node":"fire1","path":"particles.shape","value":{"$variant":"sphere","radius":0.5}}"#);
        assert_eq!(round_trip(&shape), shape);
        w.apply(&shape).unwrap();

        // add / remove: the inverse of an add is a remove, and the inverse of a remove carries the exact emitter,
        // which has no JSON form: the game keeps it and hands out a token that is read anywhere a command is.
        w.apply(&cmd(r#"{"op":"spawn","node":{"id":"box","name":"Box"}}"#)).unwrap();
        let box_id = w.scene.find("Box").unwrap();
        let add = cmd(
            r#"{"op":"add_component","node":"box","component":"particles","value":{"rate":12.0,"grid":{"columns":2,"rows":2},"seed":4}}"#,
        );
        assert_eq!(round_trip(&add), add);
        let applied = w.apply(&add).unwrap();
        assert_eq!(w.scene[box_id].emitter.map(|s| (s.rate, s.grid, s.seed)), Some((12.0, [2, 2], 4)));
        assert_eq!(applied.inverse, Command::RemoveComponent { node: nid("box"), component: "particles".into() });
        assert_eq!(round_trip(&applied.inverse), applied.inverse);
        let applied = w.apply(&applied.inverse).unwrap();
        assert_eq!(w.scene[box_id].emitter, None);
        assert!(needs_token(&applied.inverse), "a removed emitter comes back whole");
        let Command::Restore { state, .. } = &applied.inverse else { panic!("the inverse of a remove is a restore") };
        assert!(matches!(state, ComponentState::Particles(Some(s)) if s.rate == 12.0 && s.grid == [2, 2]));
        assert_eq!(command_to_json(&applied.inverse).unwrap_err().code, "not_representable");
        let stored = applied.inverse.clone();
        let token: Json = json(r#"{"op":"restore","token":3}"#);
        assert_eq!(command_from_json(&token, &|t| (t == 3).then(|| stored.clone())).unwrap(), stored);
    }

    #[test]
    fn an_animator_component_round_trips_between_the_editor_and_the_game() {
        use spark_core::anim_graph::{AnimMachine, MachineState, MachineTransition};
        let json = |s: &str| serde_json::from_str(s).unwrap();
        let cmd = |s: &str| command_from_json(&json(s), &none).unwrap();
        let machine = AnimMachine {
            initial: "idle".into(),
            states: vec![
                MachineState { name: "idle".into(), clip: Some("idle".into()), ..MachineState::default() },
                MachineState { name: "run".into(), clip: Some("run".into()), speed: 1.5, ..MachineState::default() },
            ],
            transitions: vec![MachineTransition {
                from: Some("idle".into()),
                to: "run".into(),
                when: vec!["speed > 0.1".into()],
                after: Some(0.2),
                fade: 0.15,
            }],
            triggers: vec!["jump".into()],
            events: Vec::new(),
        };
        // A spawn from the editor carries the machine in its components map, and it reaches the object.
        let mut node = NodeDoc::named("Walker");
        node.id = Some(nid("walker1"));
        node.animator = Some(machine.clone());
        let spawn = Command::Spawn { subtree: SceneDoc::new(node), parent: None, index: None };
        assert_eq!(round_trip(&spawn), spawn);
        let j = command_to_json(&spawn).unwrap();
        assert_eq!(j.pointer("/node/components/animator/initial"), Some(&serde_json::json!("idle")), "{j}");
        assert_eq!(j.pointer("/node/components/animator/states/1/speed"), Some(&serde_json::json!(1.5)), "{j}");
        let mut w = spark_core::World::new();
        w.apply(&spawn).unwrap();
        let id = w.scene.find("Walker").unwrap();
        assert_eq!(w.scene[id].animator, Some(machine));

        // The field writes of the editor: a string, and a list of transitions as JSON objects.
        let set = cmd(r#"{"op":"set","node":"walker1","path":"animator.initial","value":"run"}"#);
        assert_eq!(round_trip(&set), set);
        w.apply(&set).unwrap();
        assert_eq!(w.scene[id].animator.as_ref().map(|m| m.initial.as_str()), Some("run"));
        let transitions = cmd(
            r#"{"op":"set","node":"walker1","path":"animator.transitions","value":[{"from":"run","to":"idle","when":["!moving"],"after":0.5,"fade":0.3}]}"#,
        );
        assert_eq!(round_trip(&transitions), transitions);
        let applied = w.apply(&transitions).unwrap();
        assert_eq!(w.scene[id].animator.as_ref().map(|m| m.transitions[0].fade), Some(0.3));
        // The undo of a transition edit is the previous list, exactly (the value it had).
        let Command::SetProperty { path, .. } = &applied.inverse else { panic!("{:?}", applied.inverse) };
        assert_eq!(path, "animator.transitions");
        w.apply(&applied.inverse).unwrap();
        assert_eq!(w.scene[id].animator.as_ref().map(|m| m.transitions[0].fade), Some(0.15));

        // add / remove: the inverse of a remove carries the exact machine, which the game keeps and hands out as a
        // token (an exact Restore has no JSON form).
        w.apply(&cmd(r#"{"op":"spawn","node":{"id":"box2","name":"Box2"}}"#)).unwrap();
        let add = cmd(
            r#"{"op":"add_component","node":"box2","component":"animator","value":{"initial":"idle","states":[{"name":"idle","clip":"idle"}]}}"#,
        );
        assert_eq!(round_trip(&add), add);
        w.apply(&add).unwrap();
        let box_id = w.scene.find("Box2").unwrap();
        assert_eq!(w.scene[box_id].animator.as_ref().map(|m| m.states.len()), Some(1));
        let applied = w.apply(&cmd(r#"{"op":"remove_component","node":"box2","component":"animator"}"#)).unwrap();
        assert_eq!(w.scene[box_id].animator, None);
        assert!(needs_token(&applied.inverse), "a removed machine comes back whole");
        let Command::Restore { state, .. } = &applied.inverse else { panic!("the inverse of a remove is a restore") };
        assert!(matches!(state, ComponentState::Animator(Some(m)) if m.initial == "idle" && m.states.len() == 1));
        assert_eq!(command_to_json(&applied.inverse).unwrap_err().code, "not_representable");
        // A machine its rules reject is refused where it comes in, like a bad body: the command reads, the world
        // refuses it and nothing changes.
        let bad = command_from_json(
            &json(r#"{"op":"add_component","node":"box2","component":"animator","value":{"initial":"idle","states":[],"transitions":[{"from":null,"to":"idle","when":["on"]}]}}"#),
            &none,
        )
        .expect("the command reads; the rules of the machine are checked when it is applied");
        assert!(w.apply(&bad).is_err(), "a transition into a state the machine does not have is refused");
        assert_eq!(w.scene[box_id].animator, None);
    }

    #[test]
    fn environment_address_round_trips_and_is_not_a_spawn_id() {
        let set = Command::SetProperty { node: NodeId::environment(), path: "sun.intensity".into(), value: Value::Float(2.0) };
        assert_eq!(round_trip(&set), set);
        let del = Command::Delete { node: NodeId::environment() };
        assert_eq!(round_trip(&del), del);
        let e = command_from_json(&serde_json::from_str(r#"{"op":"spawn","node":{"id":"@environment"}}"#).unwrap(), &none).unwrap_err();
        assert_eq!(e.code, "invalid_node_id");
        let e = command_from_json(&serde_json::from_str(r#"{"op":"delete","node":"@other"}"#).unwrap(), &none).unwrap_err();
        assert_eq!(e.code, "invalid_node_id");
        let mut w = spark_core::World::new();
        let j = r#"{"op":"set","node":"@environment","path":"sun.intensity","value":2.5}"#;
        w.apply(&command_from_json(&serde_json::from_str(j).unwrap(), &none).unwrap()).unwrap();
        assert_eq!(w.scene.sun.intensity, 2.5);
    }

    #[test]
    fn whole_numbers_can_be_widened() {
        let set = Command::SetProperty { node: nid("a"), path: "body.mass".into(), value: Value::Int(5) };
        let w = widen_ints(&set).unwrap();
        assert_eq!(w, Command::SetProperty { node: nid("a"), path: "body.mass".into(), value: Value::Float(5.0) });
        assert!(widen_ints(&w).is_none());
    }
}
