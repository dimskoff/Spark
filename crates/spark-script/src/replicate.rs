//! Replication of objects (ADR 0009, step G5): the host's objects appear on every client and follow it.
//!
//! ```lua
//! -- host
//! local crate = spawn(Mesh.cube(), "orange", { name = "crate", body = { kind = "dynamic" } })
//! net.replicate(crate, { sync = { "color" } })   -- every client gets it, then its transform and `color`
//! ```
//!
//! - **Spawn:** the object and its children are sent once, reliably, as a scene document (the same format as `.scene`
//!   files, so prefabs, meshes, materials, bodies, scripts and tags all come along), with a short number for the states.
//!   A client that joins later gets every replicated object first. Destroying the object on the host destroys it on
//!   every client.
//! - **State:** `net.send_rate` times a second (20 by default) the host sends independently delivered binary chunks
//!   with changes to position (to 1 mm), rotation, scale and synced fields. Each group tracks freshness separately.
//!   Each client has a byte budget per second (`net.bandwidth`, 64 KiB by default); what does not fit waits for the next
//!   send, oldest first. Once a second a client gets everything again (a key frame), so a lost state never leaves it
//!   wrong for long.
//! - **Interpolation:** a client shows each object `net.interpolation` seconds (0.1 by default) in the past, between the
//!   two states around that time; past the newest state it goes on for one interval, then holds.
//! - **Prediction (the player's own body):** the owner moves its object on the same frame as the input, without waiting
//!   for the host, and sends the move (20 a second) together with its sequence and the pose it predicted. The host
//!   applies a move after the game's `validate(peer, position, rotation)` and tells the owner, once per send, the pose
//!   it has and the newest move it applied ('A', unreliable, one entry per object that client owns). A disagreement
//!   smaller than `net.snap_distance` is not a jump: the client removes it over the next frames at
//!   `net.correction_speed` metres per second (position only; small errors leave the rotation alone). A refused move
//!   (a 'C' correction) or a disagreement bigger than `net.snap_distance` puts the body at the host's pose at once and
//!   clears the unconfirmed moves, so a move the host never accepted is not replayed. `net.prediction(obj)` reports the
//!   newest acknowledged move, how many are unconfirmed and how far the last one disagreed. Cost: an acknowledgement is
//!   31 bytes per owned object, `net.send_rate` times a second (620 B/s per owned object at 20 Hz), outside
//!   `net.bandwidth`.
//! - **Authority:** the host. On clients replicated bodies are kinematic (the host simulates), and what a client
//!   writes to a replicated object's transform is overwritten by the next state - except the object it owns, which it
//!   moves itself. Scripts attached to replicated objects run on every side: check `net.is_host` where only the host
//!   may decide.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::Duration;

use mlua::{AnyUserData, Lua, ObjectLike, Table, Value};
use serde_json::{Value as Json, json};
use spark_core::{NodeId, ObjectId, Quat, Vec3};

use crate::convert::*;
use crate::types::Obj;

/// Engine message names (games cannot send or handle names that start with `spark:`).
pub(crate) const SPAWN: &str = "spark:spawn";
pub(crate) const DESPAWN: &str = "spark:despawn";
pub(crate) const OWNER: &str = "spark:owner";
pub(crate) const RPC: &str = "spark:rpc";
const KEY_FRAME: Duration = Duration::from_secs(1);
/// States kept per object for interpolation.
const HISTORY: usize = 16;
/// Largest binary state message (a send is split into several when it has more).
const STATE_BYTES: usize = 16 * 1024;
const STATE_HEADER_BYTES: usize = 15;
// Header, index/incarnation/mask (7), transform (32), field length (2).
const MAX_FIELD_BYTES: usize = STATE_BYTES - STATE_HEADER_BYTES - 41;
/// Most objects replicated at once (their numbers are 16 bits).
pub(crate) const MAX_REPLICATED: usize = 65_535;
/// Moves the owner keeps to compare against the host (its unconfirmed window).
const WINDOW: usize = 64;
/// Longest frame a correction is smoothed over, seconds (a hitch does not remove a shift in one jump).
const MAX_FRAME_DT: f32 = 0.25;
/// Index/incarnation/mask (7), position (12), rotation (8), the newest applied move (4).
const ACK_ENTRY_BYTES: usize = 31;

const POS: u8 = 1;
const ROT: u8 = 2;
const SCALE: u8 = 4;
const FIELDS: u8 = 8;
const ALL: u8 = POS | ROT | SCALE | FIELDS;
/// Tag of a binary state message.
const STATE_TAG: u8 = b'S';
/// Tag of a host's correction of an owned object (applied at once, by the owner too).
const CORRECTION_TAG: u8 = b'C';
/// Tag of an owner's moves (client to host).
const OWNED_TAG: u8 = b'O';
/// Tag of the host's acknowledgement of an owner's moves (host to the owner only).
const ACK_TAG: u8 = b'A';

/// Transform of an object as it travels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    pos: Vec3,
    rot: Quat,
    scale: Vec3,
}

impl Pose {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self { pos: a.pos.lerp(b.pos, t), rot: a.rot.slerp(b.rot, t), scale: a.scale.lerp(b.scale, t) }
    }
}

/// Position in whole millimetres (what the wire keeps).
fn mm(v: Vec3) -> [i32; 3] {
    let q = |x: f32| (f64::from(x) * 1000.0).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
    [q(v.x), q(v.y), q(v.z)]
}

/// Rotation as four 16-bit numbers, the sign chosen so that `w` is not negative.
fn quat16(q: Quat) -> [i16; 4] {
    let q = if q.w < 0.0 { -q } else { q };
    let c = |x: f32| (x.clamp(-1.0, 1.0) * 32767.0).round() as i16;
    [c(q.x), c(q.y), c(q.z), c(q.w)]
}

/// A replicated object on the host.
struct Sent {
    node: NodeId,
    oid: ObjectId,
    index: u16,
    incarnation: u32,
    last_owned_sequence: Option<u32>,
    sync: Vec<String>,
    /// The player who moves it (`HOST`: the host itself).
    owner: u32,
    /// `validate(peer, position, rotation)` of the host for the owner's moves.
    validate: Option<mlua::RegistryKey>,
    /// Sent to every client whatever the distance.
    always: bool,
    /// What the clients were last told (on the wire's precision).
    pos: [i32; 3],
    rot: [i16; 4],
    scale: Vec3,
    fields: Vec<u8>,
}

/// A replicated object on a client.
struct Received {
    oid: ObjectId,
    incarnation: u32,
    /// (host tick, pose), oldest first.
    history: VecDeque<(f64, Pose)>,
    /// The last full pose (a state may carry only the parts that changed).
    last: Pose,
    freshness: Freshness,
    owner: u32,
    /// This client owns it: it moves it and sends the moves to the host; the host's states do not move it here.
    owned: bool,
    /// Owned: the moves sent and not confirmed by the host yet, `(sequence, the pose predicted when it was sent)`,
    /// oldest first, at most [`WINDOW`] of them.
    pending: VecDeque<(u32, Pose)>,
    /// Owned: the newest move sequence sent (0: none yet).
    sent: u32,
    /// Owned: the last acknowledgement, `(the move it confirmed, the host's pose for it)`.
    last_ack: Option<(u32, Pose)>,
    /// Owned: how far the last acknowledgement disagreed, in metres (for `net.prediction`).
    error: f32,
    /// Owned: the position error still to be removed, a little each frame (`net.correction_speed`).
    shift: Vec3,
}

impl Received {
    fn new(oid: ObjectId, incarnation: u32, last: Pose, owner: u32, owned: bool) -> Self {
        Self {
            oid,
            incarnation,
            history: VecDeque::new(),
            last,
            freshness: Freshness::default(),
            owner,
            owned,
            pending: VecDeque::new(),
            sent: 0,
            last_ack: None,
            error: 0.0,
            shift: Vec3::ZERO,
        }
    }
}

#[derive(Default)]
struct Freshness {
    pos: Option<u32>,
    rot: Option<u32>,
    scale: Option<u32>,
    fields: Option<u32>,
    newest_pose: Option<u32>,
}

fn advance_sequence(previous: &mut Option<u32>, sequence: u32) -> bool {
    if previous.is_none_or(|old| (1..(1 << 31)).contains(&sequence.wrapping_sub(old))) {
        *previous = Some(sequence);
        true
    } else {
        false
    }
}

/// What one client still has to get.
#[derive(Default)]
struct Client {
    /// Parts (POS, ROT, ...) of each object (by number) not sent yet.
    dirty: BTreeMap<u16, u8>,
    last_key: Option<f64>,
    credit: f64,
    cursor: u16,
}

impl Client {
    fn replenish(&mut self, bytes: f64, capacity: f64) -> usize {
        self.credit = (self.credit + bytes).min(capacity);
        self.credit as usize
    }

    fn ordered_dirty(&self) -> impl Iterator<Item = (&u16, &u8)> {
        self.dirty.range(self.cursor..).chain(self.dirty.range(..self.cursor))
    }
}

pub(crate) struct Replication {
    /// Host: in replication order (parents before children).
    sent: Vec<Sent>,
    next_index: u16,
    next_incarnation: u32,
    next_sequence: u32,
    /// Host: players that have every spawn.
    clients: BTreeMap<u32, Client>,
    last_send: Option<f64>,
    /// Client: by the host's number.
    received: HashMap<u16, Received>,
    /// Client: node id -> number (despawns name the node).
    numbers: HashMap<NodeId, u16>,
    pub send_rate: f64,
    pub interpolation: f64,
    /// Bytes per second per client.
    pub bandwidth: f64,
    /// Objects farther than this from a client's first owned object get no states (`None`: all of them do).
    pub relevance: Option<f64>,
    /// Client: metres per second a disagreement with the host is removed (0: all at once).
    pub correction_speed: f64,
    /// Client: a disagreement bigger than this (metres) is a snap, never smoothed.
    pub snap_distance: f64,
    /// Client: when its owned objects were last sent.
    last_own_send: Option<f64>,
}

impl Default for Replication {
    fn default() -> Self {
        Self::new()
    }
}

impl Replication {
    /// How many objects are replicated (host: sent, client: received).
    pub(crate) fn len(&self) -> usize {
        self.sent.len().max(self.received.len())
    }

    /// Remove client-side copies when their session ends. Host objects belong to the game.
    pub(crate) fn clear_received(self, lua: &Lua) -> LuaResult<()> {
        let mut received: Vec<_> = self.received.into_iter().collect();
        received.sort_by_key(|(index, _)| *index);
        for (_, replica) in received {
            if !with(lua, |w| Ok(w.scene.contains(replica.oid)))? {
                continue;
            }
            crate::object_scripts::before_destroy(lua, replica.oid)?;
            with(lua, |w| Ok(w.destroy_object(replica.oid)))?;
        }
        Ok(())
    }

    /// An empty replication with the same settings: what stands in while the real one is out (game code that runs
    /// meanwhile may read or change the settings; [`Replication::take_settings`] brings the changes back).
    pub(crate) fn placeholder(&self) -> Self {
        Self {
            send_rate: self.send_rate,
            interpolation: self.interpolation,
            bandwidth: self.bandwidth,
            relevance: self.relevance,
            correction_speed: self.correction_speed,
            snap_distance: self.snap_distance,
            ..Self::new()
        }
    }

    /// The settings of `other` (a placeholder) into this one.
    pub(crate) fn take_settings(&mut self, other: &Self) {
        self.send_rate = other.send_rate;
        self.interpolation = other.interpolation;
        self.bandwidth = other.bandwidth;
        self.relevance = other.relevance;
        self.correction_speed = other.correction_speed;
        self.snap_distance = other.snap_distance;
    }

    pub(crate) fn new() -> Self {
        Self {
            sent: Vec::new(),
            next_index: 0,
            next_incarnation: 0,
            next_sequence: 0,
            clients: BTreeMap::new(),
            last_send: None,
            received: HashMap::new(),
            numbers: HashMap::new(),
            send_rate: 20.0,
            interpolation: 0.1,
            bandwidth: 64.0 * 1024.0,
            relevance: None,
            correction_speed: 20.0,
            snap_distance: 4.0,
            last_own_send: None,
        }
    }
}

/// `net.replicate(obj, { sync = { ... } })` on the host: sends the object to every client now and keeps it in sync.
/// Options of `net.replicate`.
pub(crate) struct Options {
    pub sync: Vec<String>,
    pub owner: u32,
    pub validate: Option<mlua::Function>,
    pub always: bool,
}

pub(crate) fn replicate(lua: &Lua, rep: &mut Replication, net: &mut spark_net::Net, obj: &Obj, opts: Options) -> LuaResult<()> {
    let Options { sync, owner, validate, always } = opts;
    if owner != spark_net::HOST && !net.peers().contains(&owner) {
        return Err(rt(format!("net.replicate: owner {owner} is not a connected player (players: {:?})", net.peers())));
    }
    let oid = obj.0;
    must_exist(lua, oid)?;
    if rep.sent.iter().any(|s| s.oid == oid) {
        return Err(rt("net.replicate: this object is replicated already"));
    }
    if rep.sent.len() >= MAX_REPLICATED {
        return Err(rt(format!("net.replicate: {MAX_REPLICATED} objects are replicated already (the most there can be)")));
    }
    // A child of a replicated object comes with it.
    let inside = with(lua, |w| {
        let mut p = w.scene.get(oid).and_then(|o| o.parent());
        while let Some(x) = p {
            if rep.sent.iter().any(|s| s.oid == x) {
                return Ok(true);
            }
            p = w.scene.get(x).and_then(|o| o.parent());
        }
        Ok(false)
    })?;
    if inside {
        return Err(rt("net.replicate: a child of a replicated object is replicated with it already"));
    }
    let contains_replicated = with(lua, |w| {
        for sent in &rep.sent {
            let mut parent = w.scene.get(sent.oid).and_then(|object| object.parent());
            while let Some(id) = parent {
                if id == oid {
                    return Ok(true);
                }
                parent = w.scene.get(id).and_then(|object| object.parent());
            }
        }
        Ok(false)
    })?;
    if contains_replicated {
        return Err(rt("net.replicate: a descendant is replicated already; replicate the parent before its children"));
    }
    // Every sync field must be readable now: a typo is an error here, not a silent nothing on the clients.
    let ud = lua.create_userdata(Obj(oid))?;
    let mut initial_fields = serde_json::Map::new();
    for f in &sync {
        if matches!(f.as_str(), "position" | "rotation" | "scale" | "x" | "y" | "z") {
            return Err(rt(format!("net.replicate: \"{f}\" is always synced (the transform); list other fields in sync")));
        }
        let v: Value = ud.get(f.as_str()).map_err(|e| rt(format!("net.replicate: sync field \"{f}\": {e}")))?;
        initial_fields.insert(f.clone(), encode_field(&v, f)?);
    }
    let initial_fields = serialize_fields(initial_fields)?;
    // Free the number of a destroyed object only when no number is left: numbers then stay unique for a long time.
    let index = (0..=u16::MAX)
        .map(|i| rep.next_index.wrapping_add(i))
        .find(|i| !rep.sent.iter().any(|s| s.index == *i))
        .ok_or_else(|| rt("net.replicate: limit of 65535 replicated objects reached"))?;
    rep.next_index = index.wrapping_add(1);
    let incarnation = rep.next_incarnation;
    rep.next_incarnation = incarnation.wrapping_add(1);
    let (node, mut msg) = spawn_message(lua, oid, index, incarnation)?;
    msg["owner"] = json!(owner);
    for peer in rep.clients.keys().copied().collect::<Vec<_>>() {
        net.send(spark_net::Target::Peer(peer), SPAWN, &msg, spark_net::Channel::Reliable)
            .map_err(|e| rt(format!("net.replicate: {e}")))?;
    }
    for c in rep.clients.values_mut() {
        c.dirty.insert(index, ALL);
    }
    let validate = validate.map(|f| lua.create_registry_value(f)).transpose()?;
    rep.sent.push(Sent {
        node,
        oid,
        index,
        incarnation,
        last_owned_sequence: None,
        sync,
        owner,
        validate,
        always,
        pos: [i32::MIN; 3],
        rot: [0; 4],
        scale: Vec3::NAN,
        fields: initial_fields,
    });
    Ok(())
}

/// The spawn message of a subtree: its node id, its parent's node id, its number and the scene document.
fn spawn_message(lua: &Lua, oid: ObjectId, index: u16, incarnation: u32) -> LuaResult<(NodeId, Json)> {
    with(lua, |w| {
        let node = w.node_id(oid).ok_or_else(dead)?;
        let parent = w.scene.get(oid).and_then(|o| o.parent()).and_then(|p| w.node_id(p));
        let mut doc = spark_core::doc::capture_subtrees(w, &[oid]);
        for n in &mut doc.nodes {
            // Expanded: the client builds exactly these objects, with these ids.
            n.member = None;
            n.prefab = None;
        }
        if let Some(root) = doc.nodes.first_mut() {
            root.parent = None;
        }
        let text = spark_scene::to_string(&doc).map_err(|e| {
            rt(format!(
                "net.replicate: the object cannot be sent ({e}); objects made of files, primitives (Mesh.cube, ...) and prefabs can, meshes and textures made by code cannot"
            ))
        })?;
        let msg = json!({ "node": node.as_str(), "index": index, "incarnation": incarnation, "parent": parent.map(|p| p.as_str().to_string()), "scene": text });
        Ok((node, msg))
    })
}

/// The synced fields of an object as JSON bytes (compared to find changes, sent as they are).
fn fields_of(lua: &Lua, s: &Sent) -> LuaResult<Vec<u8>> {
    if s.sync.is_empty() {
        return Ok(Vec::new());
    }
    let ud: AnyUserData = lua.create_userdata(Obj(s.oid))?;
    let mut m = serde_json::Map::new();
    for f in &s.sync {
        let v: Value = ud.get(f.as_str())?;
        m.insert(f.clone(), encode_field(&v, f)?);
    }
    serialize_fields(m)
}

fn serialize_fields(fields: serde_json::Map<String, Json>) -> LuaResult<Vec<u8>> {
    if fields.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = serde_json::to_vec(&Json::Object(fields)).map_err(|e| rt(format!("net sync fields: {e}")))?;
    if bytes.len() > MAX_FIELD_BYTES {
        return Err(rt(format!(
            "net sync fields: {} bytes exceeds the {MAX_FIELD_BYTES}-byte limit; send large data separately",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Host, every frame: new players get every spawn; destroyed objects are despawned; states go out at the send rate.
pub(crate) fn host_frame(lua: &Lua, rep: &mut Replication, net: &mut spark_net::Net) -> LuaResult<()> {
    let peers = net.peers();
    rep.clients.retain(|p, _| peers.contains(p));
    // An owner that left: the host moves its objects from now on.
    for s in &mut rep.sent {
        if s.owner != spark_net::HOST && !peers.contains(&s.owner) {
            net.send(
                spark_net::Target::All,
                OWNER,
                &json!({ "index": s.index, "incarnation": s.incarnation, "owner": spark_net::HOST }),
                spark_net::Channel::Reliable,
            )
            .map_err(|e| rt(format!("net: {e}")))?;
            s.owner = spark_net::HOST;
        }
    }
    // Destroyed on the host: gone everywhere.
    let gone: Vec<(NodeId, u16)> =
        with(lua, |w| Ok(rep.sent.iter().filter(|s| !w.scene.contains(s.oid)).map(|s| (s.node.clone(), s.index)).collect()))?;
    for (node, index) in &gone {
        net.send(spark_net::Target::All, DESPAWN, &json!({ "node": node.as_str() }), spark_net::Channel::Reliable)
            .map_err(|e| rt(format!("net: {e}")))?;
        for c in rep.clients.values_mut() {
            c.dirty.remove(index);
        }
    }
    rep.sent.retain(|s| !gone.iter().any(|(_, i)| *i == s.index));
    // New players: everything that exists, parents first.
    for &p in &peers {
        if rep.clients.contains_key(&p) {
            continue;
        }
        for s in &rep.sent {
            let (_, mut msg) = spawn_message(lua, s.oid, s.index, s.incarnation)?;
            msg["owner"] = json!(s.owner);
            net.send(spark_net::Target::Peer(p), SPAWN, &msg, spark_net::Channel::Reliable).map_err(|e| rt(format!("net: {e}")))?;
        }
        rep.clients.insert(p, Client::default());
    }
    let now = clock(lua)?;
    let interval = 1.0 / rep.send_rate.max(0.5);
    if rep.last_send.is_some_and(|t| now - t < interval) || rep.sent.is_empty() || rep.clients.is_empty() {
        return Ok(());
    }
    let elapsed = rep.last_send.map_or(interval, |t| now - t);
    rep.last_send = Some(now);
    // Read every field before advancing any cached state. A serialization error
    // on one object must not silently consume changes to earlier objects.
    let mut snapshots = Vec::with_capacity(rep.sent.len());
    for s in &rep.sent {
        let fields = fields_of(lua, s)?;
        let transform =
            with(lua, |w| Ok(w.scene.get(s.oid).map(|o| (mm(o.transform.position), quat16(o.transform.rotation), o.transform.scale))))?;
        snapshots.push((transform, fields));
    }
    let mut changes: Vec<(u16, u8)> = Vec::new();
    for (s, (transform, fields)) in rep.sent.iter_mut().zip(snapshots) {
        let Some((pos, rot, scale)) = transform else { continue };
        let mut mask = 0;
        if pos != s.pos {
            mask |= POS;
        }
        if rot != s.rot {
            mask |= ROT;
        }
        // A NaN distance (the first time: nothing sent yet) counts as changed.
        if scale.distance(s.scale).partial_cmp(&1e-4) != Some(std::cmp::Ordering::Less) {
            mask |= SCALE;
        }
        if fields != s.fields {
            mask |= FIELDS;
        }
        (s.pos, s.rot, s.scale, s.fields) = (pos, rot, scale, fields);
        if mask != 0 {
            changes.push((s.index, mask));
        }
    }
    let replenishment = rep.bandwidth * elapsed;
    let capacity = (rep.bandwidth / rep.send_rate.max(0.5)).max(STATE_BYTES as f64);
    let tick = net.tick();
    let by_index: HashMap<u16, usize> = rep.sent.iter().enumerate().map(|(i, s)| (s.index, i)).collect();
    // Where each client is: its first owned object.
    let viewpoints: HashMap<u32, Vec3> = with(lua, |w| {
        let mut v = HashMap::new();
        for s in &rep.sent {
            if s.owner != spark_net::HOST
                && !v.contains_key(&s.owner)
                && let Some(o) = w.scene.get(s.oid)
            {
                v.insert(s.owner, o.transform.position);
            }
        }
        Ok(v)
    })?;
    // Record changes for every client before attempting any sends. A failure for one
    // peer must not make later peers miss updates after the host's cache advances.
    for c in rep.clients.values_mut() {
        for &(index, mask) in &changes {
            *c.dirty.entry(index).or_insert(0) |= mask;
        }
        if c.last_key.is_none_or(|t| now - t >= KEY_FRAME.as_secs_f64()) {
            c.last_key = Some(now);
            for s in &rep.sent {
                c.dirty.insert(s.index, ALL);
            }
        }
    }
    for (&peer, c) in &mut rep.clients {
        let budget = c.replenish(replenishment, capacity);
        // Round-robin order and saved credit ensure even large entries eventually fit.
        let mut message = state_header(STATE_TAG, tick, rep.next_sequence);
        let mut count = 0u16;
        let mut spent = 0usize;
        let mut done = Vec::new();
        let mut cursor = c.cursor;
        for (&index, &mask) in c.ordered_dirty() {
            let Some(&i) = by_index.get(&index) else {
                done.push(index);
                continue;
            };
            let s = &rep.sent[i];
            // The owner moves it itself: it gets no states of it (corrections go apart).
            if s.owner == peer {
                done.push(index);
                continue;
            }
            // Too far from this player: it waits (dirty) until it comes near.
            if let (Some(range), Some(view), false) = (rep.relevance, viewpoints.get(&peer), s.always) {
                let p = Vec3::new(s.pos[0] as f32, s.pos[1] as f32, s.pos[2] as f32) / 1000.0;
                if f64::from(p.distance(*view)) > range {
                    continue;
                }
            }
            let entry = encode_entry(s, mask);
            let split = message.len() + entry.len() > STATE_BYTES;
            let header = if count == 0 || split { STATE_HEADER_BYTES } else { 0 };
            if spent + header + entry.len() > budget {
                cursor = index;
                break;
            }
            if split {
                finish_state(&mut message, count);
                net.send_raw(peer, &message, spark_net::Channel::Unreliable).map_err(|e| rt(format!("net: {e}")))?;
                rep.next_sequence = rep.next_sequence.wrapping_add(1);
                message = state_header(STATE_TAG, tick, rep.next_sequence);
                count = 0;
            }
            spent += header + entry.len();
            cursor = index.wrapping_add(1);
            message.extend_from_slice(&entry);
            count += 1;
            done.push(index);
        }
        if count > 0 {
            finish_state(&mut message, count);
            net.send_raw(peer, &message, spark_net::Channel::Unreliable).map_err(|e| rt(format!("net: {e}")))?;
            rep.next_sequence = rep.next_sequence.wrapping_add(1);
        }
        // What the host applied of this client's moves, for the objects it owns: the client measures its prediction
        // against it. Not charged to the client's credit: it is bookkeeping about moves the client already sent.
        acknowledge_owned(net, &rep.sent, peer, tick, rep.next_sequence)?;
        c.cursor = cursor;
        c.credit -= spent as f64;
        for i in done {
            c.dirty.remove(&i);
        }
    }
    Ok(())
}

/// Tag, tick (f64), sequence (u32), count (u16, filled in by [`finish_state`]).
fn state_header(tag: u8, tick: f64, sequence: u32) -> Vec<u8> {
    let mut m = Vec::with_capacity(1024);
    m.push(tag);
    m.extend_from_slice(&tick.to_le_bytes());
    m.extend_from_slice(&sequence.to_le_bytes());
    m.extend_from_slice(&0u16.to_le_bytes());
    m
}

fn finish_state(m: &mut [u8], count: u16) {
    m[STATE_HEADER_BYTES - 2..STATE_HEADER_BYTES].copy_from_slice(&count.to_le_bytes());
}

/// Index (u16), incarnation (u32), parts (u8), then position 3 x i32 (mm), rotation 4 x i16, scale 3 x f32, fields (u16
/// length + JSON).
fn encode_entry(s: &Sent, mask: u8) -> Vec<u8> {
    let mut e = Vec::with_capacity(32);
    encode_entry_header(&mut e, s.index, s.incarnation, mask);
    encode_transform(&mut e, mask, s.pos, s.rot, s.scale);
    if mask & FIELDS != 0 {
        e.extend_from_slice(&(s.fields.len() as u16).to_le_bytes());
        e.extend_from_slice(&s.fields);
    }
    e
}

fn encode_entry_header(e: &mut Vec<u8>, index: u16, incarnation: u32, mask: u8) {
    e.extend_from_slice(&index.to_le_bytes());
    e.extend_from_slice(&incarnation.to_le_bytes());
    e.push(mask);
}

fn encode_transform(e: &mut Vec<u8>, mask: u8, pos: [i32; 3], rot: [i16; 4], scale: Vec3) {
    if mask & POS != 0 {
        for v in pos {
            e.extend_from_slice(&v.to_le_bytes());
        }
    }
    if mask & ROT != 0 {
        for v in rot {
            e.extend_from_slice(&v.to_le_bytes());
        }
    }
    if mask & SCALE != 0 {
        for v in scale.to_array() {
            e.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// An acknowledgement entry: number, incarnation, parts (always POS | ROT), the host's pose of the object and the
/// newest move of its owner the host applied (0: none yet).
fn encode_ack(e: &mut Vec<u8>, s: &Sent) {
    encode_entry_header(e, s.index, s.incarnation, POS | ROT);
    encode_transform(e, POS | ROT, s.pos, s.rot, Vec3::ONE);
    e.extend_from_slice(&s.last_owned_sequence.unwrap_or(0).to_le_bytes());
}

/// Host: tells `peer` what it applied of that client's moves, for every object the client owns. Unreliable and
/// outside the byte budget: [`ACK_ENTRY_BYTES`] per owned object per send. The chunk's sequence is not used by the
/// client (each entry names its own move).
fn acknowledge_owned(net: &mut spark_net::Net, sent: &[Sent], peer: u32, tick: f64, sequence: u32) -> LuaResult<()> {
    if !sent.iter().any(|s| s.owner == peer) {
        return Ok(());
    }
    let mut message = state_header(ACK_TAG, tick, sequence);
    let mut count = 0u16;
    for s in sent.iter().filter(|s| s.owner == peer) {
        if count > 0 && message.len() + ACK_ENTRY_BYTES > STATE_BYTES {
            finish_state(&mut message, count);
            net.send_raw(peer, &message, spark_net::Channel::Unreliable).map_err(|e| rt(format!("net: {e}")))?;
            message = state_header(ACK_TAG, tick, sequence);
            count = 0;
        }
        encode_ack(&mut message, s);
        count += 1;
    }
    finish_state(&mut message, count);
    net.send_raw(peer, &message, spark_net::Channel::Unreliable).map_err(|e| rt(format!("net: {e}")))
}

/// Client: an engine message from the host (spawn, despawn).
pub(crate) fn client_message(lua: &Lua, rep: &mut Replication, name: &str, data: &Json, my_id: u32) -> LuaResult<()> {
    match name {
        SPAWN => {
            let (Some(node), Some(text), Some(index), Some(incarnation)) = (
                data.get("node").and_then(Json::as_str),
                data.get("scene").and_then(Json::as_str),
                data.get("index").and_then(Json::as_u64),
                data.get("incarnation").and_then(Json::as_u64),
            ) else {
                return Ok(());
            };
            let (Ok(node), Ok(index), Ok(incarnation)) = (NodeId::new(node), u16::try_from(index), u32::try_from(incarnation)) else {
                return Ok(());
            };
            rep.numbers.retain(|old_node, old_index| *old_index != index || *old_node == node);
            for old in
                [rep.received.remove(&index).map(|r| r.oid), rep.numbers.remove(&node).and_then(|i| rep.received.remove(&i)).map(|r| r.oid)]
                    .into_iter()
                    .flatten()
            {
                // Sent again (after a reconnect): the old copy goes.
                crate::object_scripts::before_destroy(lua, old)?;
                with(lua, |w| Ok(w.destroy_object(old)))?;
            }
            let parent = data.get("parent").and_then(Json::as_str).and_then(|p| NodeId::new(p).ok());
            let (oid, pose) = with(lua, |w| {
                let file = spark_scene::parse(text).map_err(|e| rt(format!("net: a replicated object from the host: {e}")))?;
                spark_core::doc::instantiate(&file.file, w).map_err(|e| rt(format!("net: a replicated object from the host: {e}")))?;
                let oid = w.find_node(&node).ok_or_else(|| rt("net: a replicated object without its root"))?;
                if let Some(p) = parent.as_ref().and_then(|p| w.find_node(p)) {
                    let _ = w.scene.set_parent(oid, Some(p));
                }
                // The host simulates: here the bodies only follow.
                let mut stack = vec![oid];
                while let Some(o) = stack.pop() {
                    if let Some(obj) = w.scene.get_mut(o) {
                        if let Some(b) = obj.body.as_mut() {
                            b.kind = spark_core::physics::BodyKind::Kinematic;
                        }
                        stack.extend(obj.child_ids().iter().copied());
                    }
                }
                let t = &w.scene[oid].transform;
                Ok((oid, Pose { pos: t.position, rot: t.rotation, scale: t.scale }))
            })?;
            rep.numbers.insert(node, index);
            let owner = data.get("owner").and_then(Json::as_u64).and_then(|o| u32::try_from(o).ok()).unwrap_or(spark_net::HOST);
            let owned = owner == my_id;
            rep.received.insert(index, Received::new(oid, incarnation, pose, owner, owned));
        }
        OWNER => {
            let index = data.get("index").and_then(Json::as_u64).and_then(|v| u16::try_from(v).ok());
            let incarnation = data.get("incarnation").and_then(Json::as_u64).and_then(|v| u32::try_from(v).ok());
            let owner = data.get("owner").and_then(Json::as_u64).and_then(|v| u32::try_from(v).ok());
            if let (Some(index), Some(incarnation), Some(owner)) = (index, incarnation, owner)
                && let Some(obj) = rep.received.get_mut(&index)
                && obj.incarnation == incarnation
            {
                obj.owner = owner;
                obj.owned = owner == my_id;
            }
        }
        DESPAWN => {
            if let Some(node) = data.get("node").and_then(Json::as_str)
                && let Ok(node) = NodeId::new(node)
                && let Some(index) = rep.numbers.remove(&node)
                && let Some(r) = rep.received.remove(&index)
            {
                crate::object_scripts::before_destroy(lua, r.oid)?;
                with(lua, |w| Ok(w.destroy_object(r.oid)))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// A little reader of the binary state.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*a)
    }

    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(a)
    }
}

struct StateEntry {
    index: u16,
    incarnation: u32,
    pos: Option<Vec3>,
    rot: Option<Quat>,
    scale: Option<Vec3>,
    fields: Option<serde_json::Map<String, Json>>,
    /// Acknowledgements only: the newest move of the owner the host applied (0: none yet).
    ack: Option<u32>,
}

struct StateChunk {
    tag: u8,
    tick: f64,
    sequence: u32,
    entries: Vec<StateEntry>,
}

fn read_state(bytes: &[u8]) -> Option<StateChunk> {
    let mut r = Reader(bytes);
    let [tag] = r.take()?;
    let (limit, required_mask) = match tag {
        STATE_TAG => (STATE_BYTES, None),
        CORRECTION_TAG => (STATE_BYTES, Some(POS | ROT | SCALE)),
        OWNED_TAG => (spark_net::MAX_MESSAGE, Some(POS | ROT)),
        ACK_TAG => (STATE_BYTES, Some(POS | ROT)),
        _ => return None,
    };
    if bytes.len() > limit {
        return None;
    }
    let tick = f64::from_le_bytes(r.take()?);
    let sequence = u32::from_le_bytes(r.take()?);
    let count = u16::from_le_bytes(r.take()?);
    if !tick.is_finite() || tick < 0.0 || count == 0 || (tag == CORRECTION_TAG && count != 1) {
        return None;
    }
    let mut entries = Vec::new();
    for _ in 0..count {
        let index = u16::from_le_bytes(r.take()?);
        let incarnation = u32::from_le_bytes(r.take()?);
        let [mask] = r.take()?;
        if mask == 0 || mask & !ALL != 0 || required_mask.is_some_and(|required| mask != required) {
            return None;
        }
        let mut pos = None;
        let mut rot = None;
        let mut scale = None;
        let mut fields = None;
        if mask & POS != 0 {
            let f = |b: [u8; 4]| i32::from_le_bytes(b) as f32 / 1000.0;
            pos = Some(Vec3::new(f(r.take()?), f(r.take()?), f(r.take()?)));
        }
        if mask & ROT != 0 {
            let mut q = [0f32; 4];
            for v in &mut q {
                *v = f32::from(i16::from_le_bytes(r.take()?)) / 32767.0;
            }
            let q = Quat::from_array(q).normalize();
            if !q.is_finite() {
                return None;
            }
            rot = Some(q);
        }
        if mask & SCALE != 0 {
            let s = Vec3::new(f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?));
            if !s.is_finite() {
                return None;
            }
            scale = Some(s);
        }
        if mask & FIELDS != 0 {
            let len = usize::from(u16::from_le_bytes(r.take()?));
            if len > MAX_FIELD_BYTES {
                return None;
            }
            fields = Some(if len == 0 { serde_json::Map::new() } else { serde_json::from_slice(r.bytes(len)?).ok()? });
        }
        let ack = if tag == ACK_TAG { Some(u32::from_le_bytes(r.take()?)) } else { None };
        entries.push(StateEntry { index, incarnation, pos, rot, scale, fields, ack });
    }
    r.0.is_empty().then_some(StateChunk { tag, tick, sequence, entries })
}

/// Client: validate the whole chunk before changing any replica.
pub(crate) fn client_states(lua: &Lua, rep: &mut Replication, bytes: &[u8]) -> LuaResult<()> {
    let Some(StateChunk { tag, tick, sequence, entries }) = read_state(bytes) else { return Ok(()) };
    if tag == OWNED_TAG {
        return Ok(());
    }
    let correction = tag == CORRECTION_TAG;
    let acknowledgement = tag == ACK_TAG;
    let snap = rep.snap_distance as f32;
    for StateEntry { index, incarnation, pos, rot, scale, fields, ack } in entries {
        let Some(obj) = rep.received.get_mut(&index) else { continue };
        if obj.incarnation != incarnation {
            continue;
        }
        if acknowledgement {
            // Only the body this client owns; an acknowledgement of anything else is not ours.
            if !obj.owned {
                continue;
            }
            let (Some(pos), Some(rot), Some(acked)) = (pos, rot, ack) else { continue };
            // An acknowledgement names a move this client sent; anything newer is not ours (a garbled chunk, or one
            // from a session that ended).
            if obj.sent.wrapping_sub(acked) >= 1 << 31 {
                continue;
            }
            // An unreliable acknowledgement may arrive out of order: never go back to an older one (that would
            // move `net.prediction(obj).sequence` backwards and re-apply a correction already under way).
            if obj.last_ack.is_some_and(|(previous, _)| acked.wrapping_sub(previous) >= 1 << 31) {
                continue;
            }
            // The host's pose now, measured against what this client predicted for the newest move it applied.
            let host = Pose { pos, rot, scale: obj.last.scale };
            let oid = obj.oid;
            let current = with(lua, |w| {
                Ok(w.scene.get(oid).map(|o| Pose { pos: o.transform.position, rot: o.transform.rotation, scale: o.transform.scale }))
            })?;
            let measured = acknowledge(&mut obj.pending, acked, host, current, snap);
            obj.last_ack = Some((acked, host));
            if let Some(error) = measured.error {
                obj.error = error;
            }
            if measured.snapped {
                // A disagreement this big is a teleport: the body goes there now (smoothing it would fly through
                // walls), and the moves still unconfirmed are dropped by `acknowledge`.
                obj.shift = Vec3::ZERO;
                with(lua, |w| {
                    if let Some(o) = w.scene.get_mut(oid) {
                        o.transform.position = host.pos;
                        o.transform.rotation = host.rot;
                    }
                    Ok(())
                })?;
            } else {
                // Smaller: position only, removed a little each frame (`net.correction_speed`). A small error does
                // not turn the body: the rotation of a moved object belongs to the game. The measurement is taken
                // against the confirmed move, so it is the whole error outstanding at that point: it replaces the
                // remainder instead of adding to it (adding would count the part already removed again).
                obj.shift = measured.shift;
            }
            continue;
        }
        if obj.owned != correction {
            continue;
        }
        if correction {
            // The host overrides the owner: it jumps there, and the moves it did not apply are forgotten (a refused
            // move must never be replayed).
            obj.pending.clear();
            obj.shift = Vec3::ZERO;
            let oid = obj.oid;
            with(lua, |w| {
                if let Some(o) = w.scene.get_mut(oid) {
                    o.transform.position = pos.unwrap_or(o.transform.position);
                    o.transform.rotation = rot.unwrap_or(o.transform.rotation);
                    o.transform.scale = scale.unwrap_or(o.transform.scale);
                }
                Ok(())
            })?;
            continue;
        }
        let pos = pos.filter(|_| advance_sequence(&mut obj.freshness.pos, sequence));
        let rot = rot.filter(|_| advance_sequence(&mut obj.freshness.rot, sequence));
        let scale = scale.filter(|_| advance_sequence(&mut obj.freshness.scale, sequence));
        if pos.is_some() || rot.is_some() || scale.is_some() {
            obj.last = Pose { pos: pos.unwrap_or(obj.last.pos), rot: rot.unwrap_or(obj.last.rot), scale: scale.unwrap_or(obj.last.scale) };
            if advance_sequence(&mut obj.freshness.newest_pose, sequence) {
                if obj.history.back().is_some_and(|(t, _)| tick < *t) {
                    // A newer transmission moved the simulation clock backwards.
                    obj.history.clear();
                }
                if obj.history.back().is_some_and(|(t, _)| *t == tick) {
                    obj.history.pop_back();
                }
                obj.history.push_back((tick, obj.last));
                if obj.history.len() > HISTORY {
                    obj.history.pop_front();
                }
            } else if let Some((_, pose)) = obj.history.back_mut() {
                // Merge a late group's values into the newest pose without rewinding the interpolation clock.
                *pose = obj.last;
            }
        }
        if let Some(m) = fields
            && advance_sequence(&mut obj.freshness.fields, sequence)
        {
            let ud = lua.create_userdata(Obj(obj.oid))?;
            for (k, v) in m {
                let v = decode_field(lua, &v)?;
                if let Err(e) = ud.set(k.as_str(), v) {
                    log::warn!("net: sync field \"{k}\" of a replicated object: {e}");
                }
            }
        }
    }
    Ok(())
}

/// What an acknowledgement says about the client's prediction.
struct Correction {
    /// Metres of disagreement (the host's pose against the predicted one); `None` when the confirmed move is no
    /// longer in the window, so there is nothing to compare against.
    error: Option<f32>,
    /// The disagreement is too big to smooth: the body goes to the host's pose at once.
    snapped: bool,
    /// The position error this acknowledgement adds, to remove over the next frames (zero when it snapped).
    shift: Vec3,
}

/// Measures an acknowledgement against the prediction and drops every move the host has applied (the confirmed one
/// and the older ones), so none of them is replayed. `current` is where the body is now, used as the prediction when the
/// client has no unconfirmed move at all (then it must be where the host has it). `snap` is `net.snap_distance` in metres.
fn acknowledge(pending: &mut VecDeque<(u32, Pose)>, acked: u32, host: Pose, current: Option<Pose>, snap: f32) -> Correction {
    let predicted = pending.iter().find(|entry| entry.0 == acked).map(|(_, pose)| *pose);
    // A sequence that came before `acked` (in the wrapping order) is confirmed too.
    pending.retain(|(sequence, _)| acked.wrapping_sub(*sequence) >= 1 << 31);
    // Nothing unconfirmed: the body is not waiting for the host to catch up with anything, so its own pose is the
    // prediction that the host's pose has to match (the host moved it, or the client has not sent a move yet).
    let predicted = if let Some(predicted) = predicted {
        Some(predicted)
    } else if pending.is_empty() {
        current
    } else {
        None
    };
    let Some(predicted) = predicted else {
        return Correction { error: None, snapped: false, shift: Vec3::ZERO };
    };
    let delta = host.pos - predicted.pos;
    let error = delta.length();
    if !error.is_finite() {
        // Nothing measurable to smooth: put the body where the host has it rather than spread a NaN through it.
        pending.clear();
        return Correction { error: None, snapped: true, shift: Vec3::ZERO };
    }
    if error > snap.max(0.0) {
        pending.clear();
        return Correction { error: Some(error), snapped: true, shift: Vec3::ZERO };
    }
    Correction { error: Some(error), snapped: false, shift: delta }
}

/// Records a move the client sent: its sequence and the pose the client predicted for it, at most [`WINDOW`] moves.
fn predict(pending: &mut VecDeque<(u32, Pose)>, sequence: u32, pose: Pose) {
    pending.push_back((sequence, pose));
    while pending.len() > WINDOW {
        pending.pop_front();
    }
}

/// How much of `shift` to remove this frame and what is left: at most `speed` metres per second, all of it at once
/// when the speed is 0.
fn smooth(shift: Vec3, speed: f32, dt: f32) -> (Vec3, Vec3) {
    let length = shift.length();
    if !length.is_finite() || length <= 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    if speed <= 0.0 {
        return (shift, Vec3::ZERO);
    }
    let dt = if dt.is_finite() { dt.clamp(0.0, MAX_FRAME_DT) } else { 0.0 };
    let step = (speed * dt).min(length);
    let step = shift / length * step;
    (step, shift - step)
}

/// What `net.prediction(obj)` reports.
pub(crate) struct Prediction {
    /// The last move the host applied.
    pub sequence: u32,
    /// Moves sent and not confirmed yet.
    pub pending: usize,
    /// Metres of the last measured disagreement.
    pub error: f32,
    /// The host's position at that acknowledgement.
    pub position: Vec3,
}

/// The prediction state of an object this client owns (`None`: not replicated here, not ours, or no ack yet).
pub(crate) fn prediction(rep: &Replication, oid: ObjectId) -> Option<Prediction> {
    let replica = rep.received.values().find(|r| r.oid == oid && r.owned)?;
    let (sequence, host) = replica.last_ack?;
    Some(Prediction { sequence, pending: replica.pending.len(), error: replica.error, position: host.pos })
}

/// The clock replication paces itself by: game time that does not depend on how fast frames run (a scenario test steps frames faster than real time).
fn clock(lua: &Lua) -> LuaResult<f64> {
    with(lua, |w| Ok(w.time.unscaled_elapsed))
}

/// Client: sends the moves of the objects it owns to the host, at the send rate.
pub(crate) fn client_send_owned(lua: &Lua, rep: &mut Replication, net: &mut spark_net::Net) -> LuaResult<()> {
    let now = clock(lua)?;
    if rep.last_own_send.is_some_and(|t| now - t < 1.0 / rep.send_rate.max(0.5)) {
        return Ok(());
    }
    let owned: Vec<(u16, ObjectId, u32)> =
        rep.received.iter().filter(|(_, r)| r.owned).map(|(&index, r)| (index, r.oid, r.incarnation)).collect();
    if owned.is_empty() {
        return Ok(());
    }
    rep.last_own_send = Some(now);
    let tick = net.tick();
    // Move numbers start at 1: the host's acknowledgement uses 0 for "no move applied yet".
    rep.next_sequence = rep.next_sequence.wrapping_add(1);
    let sequence = rep.next_sequence;
    let mut m = state_header(OWNED_TAG, tick, sequence);
    let mut messages = Vec::new();
    let mut count = 0u16;
    let mut predicted: Vec<(u16, Pose)> = Vec::new();
    with(lua, |w| {
        for &(index, oid, incarnation) in &owned {
            let Some(o) = w.scene.get(oid) else { continue };
            if m.len() + 27 > STATE_BYTES {
                finish_state(&mut m, count);
                messages.push(std::mem::replace(&mut m, state_header(OWNED_TAG, tick, sequence)));
                count = 0;
            }
            encode_entry_header(&mut m, index, incarnation, POS | ROT);
            encode_transform(&mut m, POS | ROT, mm(o.transform.position), quat16(o.transform.rotation), Vec3::ONE);
            predicted.push((index, Pose { pos: o.transform.position, rot: o.transform.rotation, scale: o.transform.scale }));
            count += 1;
        }
        Ok(())
    })?;
    // Remember what this move predicted, for the host's acknowledgement to be measured against.
    for (index, pose) in predicted {
        if let Some(replica) = rep.received.get_mut(&index) {
            predict(&mut replica.pending, sequence, pose);
            replica.sent = sequence;
        }
    }
    if count > 0 {
        finish_state(&mut m, count);
        messages.push(m);
    }
    for message in messages {
        net.send_raw(spark_net::HOST, &message, spark_net::Channel::Unreliable).map_err(|e| rt(format!("net: {e}")))?;
    }
    Ok(())
}

/// Host: the moves of an owner. Objects it does not own are ignored; `validate` may refuse a move, and the owner then
/// gets a correction (the host's pose).
pub(crate) fn host_owned(lua: &Lua, rep: &mut Replication, net: &mut spark_net::Net, from: u32, bytes: &[u8]) -> LuaResult<()> {
    let Some(StateChunk { tag: OWNED_TAG, sequence, entries, .. }) = read_state(bytes) else { return Ok(()) };
    let epoch = crate::net::session_epoch(lua)?;
    for StateEntry { index, incarnation, pos, rot, .. } in entries {
        let (Some(pos), Some(rot)) = (pos, rot) else { continue };
        let Some(s) = rep.sent.iter_mut().find(|s| s.index == index && s.incarnation == incarnation && s.owner == from) else { continue };
        if !advance_sequence(&mut s.last_owned_sequence, sequence) {
            continue;
        }
        let ok = match &s.validate {
            Some(key) => {
                let f: mlua::Function = lua.registry_value(key)?;
                // A broken validate refuses (and is reported), it never lets a move through.
                // Like obj.rotation: Euler angles in radians.
                match f.call::<Value>((from, vv(pos), vv(euler(rot)))) {
                    Ok(v) => !matches!(v, Value::Boolean(false) | Value::Nil),
                    Err(e) => {
                        log::error!("net.replicate validate: {e}");
                        false
                    }
                }
            }
            None => true,
        };
        if crate::net::session_epoch(lua)? != epoch {
            return Ok(());
        }
        let oid = s.oid;
        if ok {
            with(lua, |w| {
                if let Some(o) = w.scene.get_mut(oid) {
                    o.transform.position = pos;
                    o.transform.rotation = rot;
                }
                Ok(())
            })?;
        } else {
            correct(lua, rep, net, oid)?;
        }
    }
    Ok(())
}

/// Host: tells the owner of `oid` where the host has it (the owner jumps there). Also `net.correct(obj)`.
pub(crate) fn correct(lua: &Lua, rep: &mut Replication, net: &mut spark_net::Net, oid: ObjectId) -> LuaResult<()> {
    let Some(i) = rep.sent.iter().position(|s| s.oid == oid) else {
        return Err(rt("net.correct: the object is not replicated"));
    };
    let owner = rep.sent[i].owner;
    if owner == spark_net::HOST {
        return Ok(());
    }
    let Some((pos, rot, scale)) =
        with(lua, |w| Ok(w.scene.get(oid).map(|o| (mm(o.transform.position), quat16(o.transform.rotation), o.transform.scale))))?
    else {
        return Ok(());
    };
    let s = &rep.sent[i];
    let mut m = state_header(CORRECTION_TAG, net.tick(), 0);
    encode_entry_header(&mut m, s.index, s.incarnation, POS | ROT | SCALE);
    encode_transform(&mut m, POS | ROT | SCALE, pos, rot, scale);
    finish_state(&mut m, 1);
    net.send_raw(owner, &m, spark_net::Channel::Reliable).map_err(|e| rt(format!("net: {e}")))
}

/// The owner of a replicated object (`None`: not replicated). On a client: the host's word at spawn.
pub(crate) fn owner(rep: &Replication, oid: ObjectId) -> Option<u32> {
    if let Some(s) = rep.sent.iter().find(|s| s.oid == oid) {
        return Some(s.owner);
    }
    rep.received.values().find(|r| r.oid == oid).map(|r| r.owner)
}

/// The node id of a replicated object, for an RPC.
pub(crate) fn node_of(lua: &Lua, rep: &Replication, oid: ObjectId) -> LuaResult<Option<NodeId>> {
    if !is_replicated(rep, oid) {
        return Ok(None);
    }
    with(lua, |w| Ok(w.node_id(oid)))
}

/// Runs an RPC that arrived: `self:<method>(peer, args...)` of the object's script. Anything wrong (no such object, a
/// method that is not an `rpc_` one, a failing method) is reported, never fatal for the receiver.
pub(crate) fn run_rpc(lua: &Lua, rep: &Replication, from: u32, data: &Json) -> LuaResult<()> {
    let (Some(node), Some(method)) = (data.get("node").and_then(Json::as_str), data.get("m").and_then(Json::as_str)) else { return Ok(()) };
    if !method.starts_with("rpc_") {
        log::warn!("net: player {from} called \"{method}\", which is not an rpc_ method; ignored");
        return Ok(());
    }
    let Ok(node) = NodeId::new(node) else { return Ok(()) };
    let Some(oid) = with(lua, |w| Ok(w.find_node(&node)))? else { return Ok(()) };
    if !is_replicated(rep, oid) {
        return Ok(());
    }
    let Some((this, f)) = crate::object_scripts::method(lua, oid, method)? else {
        log::warn!("net: rpc \"{method}\" from player {from}: the object's script has no such method");
        return Ok(());
    };
    let mut args = vec![Value::Table(this), Value::Integer(from as mlua::Integer)];
    for a in data.get("a").and_then(Json::as_array).map(Vec::as_slice).unwrap_or_default() {
        args.push(decode_field(lua, a)?);
    }
    if let Err(e) = f.call::<()>(mlua::MultiValue::from_vec(args)) {
        log::error!("net: rpc \"{method}\" from player {from}: {e}");
    }
    Ok(())
}

/// The arguments of an RPC as JSON.
pub(crate) fn rpc_args(args: &[Value]) -> LuaResult<Json> {
    Ok(Json::Array(args.iter().map(|a| encode_field(a, "rpc argument")).collect::<LuaResult<Vec<_>>>()?))
}
/// Client, every frame: each replicated object is put where the host had it `interpolation` seconds ago; the body this
/// client owns has the disagreement of its last acknowledgement removed a little each frame.
pub(crate) fn client_frame(lua: &Lua, rep: &mut Replication, host_tick: f64, rate: f64) -> LuaResult<()> {
    let at = host_tick - rep.interpolation * rate;
    let speed = rep.correction_speed as f32;
    with(lua, |w| {
        rep.received.retain(|_, r| w.scene.contains(r.oid));
        // The real frame delta, not the fixed step and not the simulation delta: removing the disagreement is
        // presentation (the body is drawn moving), so it keeps going at the same speed while the game is paused
        // (`time.scale = 0` freezes `time.dt`) and is clamped to a sane range against a hitch.
        let dt = if w.time.unscaled_dt.is_finite() { w.time.unscaled_dt.clamp(0.0, MAX_FRAME_DT) } else { 0.0 };
        for r in rep.received.values_mut().filter(|r| r.owned) {
            if r.shift == Vec3::ZERO {
                continue;
            }
            let (step, left) = smooth(r.shift, speed, dt);
            r.shift = left;
            if step != Vec3::ZERO
                && let Some(o) = w.scene.get_mut(r.oid)
            {
                o.transform.position += step;
            }
        }
        for r in rep.received.values().filter(|r| !r.owned) {
            let Some(pose) = sample(&r.history, at) else { continue };
            if let Some(o) = w.scene.get_mut(r.oid) {
                o.transform.position = pose.pos;
                o.transform.rotation = pose.rot;
                o.transform.scale = pose.scale;
            }
        }
        Ok(())
    })
}

/// The pose at host tick `at`: between the two states around it, extrapolated for at most one send interval past the
/// newest, the oldest before the first.
fn sample(h: &VecDeque<(f64, Pose)>, at: f64) -> Option<Pose> {
    let (first, last) = (h.front()?, h.back()?);
    if at <= first.0 {
        return Some(first.1);
    }
    for i in 1..h.len() {
        let ((t0, a), (t1, b)) = (h[i - 1], h[i]);
        if at <= t1 {
            let t = ((at - t0) / (t1 - t0).max(1e-9)) as f32;
            return Some(Pose::lerp(a, b, t.clamp(0.0, 1.0)));
        }
    }
    // Past the newest state: go on as the last two went, for as long as the gap between them.
    if h.len() >= 2 {
        let (t0, a) = h[h.len() - 2];
        let gap = last.0 - t0;
        if gap > 0.0 && at - last.0 <= gap {
            let t = ((at - t0) / gap) as f32;
            return Some(Pose { pos: a.pos.lerp(last.1.pos, t), rot: last.1.rot, scale: last.1.scale });
        }
    }
    Some(last.1)
}

/// A synced field as JSON: what `save` stores, plus colors (`{ "$color": [r, g, b, a] }`).
fn encode_field(v: &Value, name: &str) -> LuaResult<Json> {
    if let Value::UserData(ud) = v
        && let Ok(c) = ud.borrow::<crate::types::LuaColor>()
    {
        let c = c.0;
        return Ok(json!({ "$color": [c.r, c.g, c.b, c.a] }));
    }
    crate::save::to_json_for(v, &format!("net sync field \"{name}\""), "send")
}

fn decode_field(lua: &Lua, j: &Json) -> LuaResult<Value> {
    if let Some(c) = j.get("$color").and_then(Json::as_array)
        && j.as_object().is_some_and(|o| o.len() == 1)
    {
        let f = |i: usize| c.get(i).and_then(Json::as_f64).unwrap_or(1.0) as f32;
        let color = spark_core::Color { r: f(0), g: f(1), b: f(2), a: f(3) };
        return Ok(Value::UserData(lua.create_userdata(crate::types::LuaColor(color))?));
    }
    crate::save::json_to_lua(lua, j)
}

/// Whether `obj` is replicated (host: sent; client: received).
pub(crate) fn is_replicated(rep: &Replication, oid: ObjectId) -> bool {
    rep.sent.iter().any(|s| s.oid == oid) || rep.received.values().any(|r| r.oid == oid)
}

/// The `{ sync = {...} }` option.
pub(crate) fn sync_option(opts: Option<&Table>) -> LuaResult<Vec<String>> {
    let Some(t) = opts else { return Ok(Vec::new()) };
    for pair in t.clone().pairs::<Value, Value>() {
        let (k, _) = pair?;
        let k = k.to_string()?;
        if !matches!(k.as_str(), "sync" | "owner" | "validate" | "always") {
            return Err(rt(format!("net.replicate: unknown option '{k}' (allowed: sync, owner, validate, always)")));
        }
    }
    let Some(list) = t.get::<Option<Table>>("sync")? else { return Ok(Vec::new()) };
    list.sequence_values::<String>()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| rt("net.replicate: sync is a list of field names, e.g. { \"color\", \"hp\" }"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f32) -> Pose {
        Pose { pos: Vec3::new(x, 0.0, 0.0), rot: Quat::IDENTITY, scale: Vec3::ONE }
    }

    #[test]
    fn clients_accumulate_credit_and_rotate_dirty_order() {
        let mut c = Client::default();
        c.dirty.extend([(1, ALL), (2, ALL), (3, ALL)]);
        assert_eq!(c.replenish(100.0, 1000.0), 100);
        assert_eq!(c.replenish(100.0, 1000.0), 200);
        assert_eq!(c.replenish(1000.0, 1000.0), 1000);
        c.cursor = 3;
        assert_eq!(c.ordered_dirty().map(|(&i, _)| i).collect::<Vec<_>>(), [3, 1, 2]);
    }

    #[test]
    fn oversized_sync_fields_are_rejected_instead_of_truncated() {
        let mut fields = serde_json::Map::new();
        fields.insert("payload".into(), json!("x".repeat(MAX_FIELD_BYTES)));
        assert!(serialize_fields(fields).unwrap_err().to_string().contains("send large data separately"));
        let bytes = serialize_fields(serde_json::Map::from_iter([("hp".into(), json!(3))])).unwrap();
        assert_eq!(serde_json::from_slice::<Json>(&bytes).unwrap(), json!({"hp": 3}));
    }

    #[test]
    fn sampling_interpolates_extrapolates_and_clamps() {
        let h: VecDeque<(f64, Pose)> = [(0.0, pose(0.0)), (3.0, pose(3.0)), (6.0, pose(6.0))].into_iter().collect();
        assert_eq!(sample(&h, -5.0).unwrap().pos.x, 0.0);
        assert!((sample(&h, 1.5).unwrap().pos.x - 1.5).abs() < 1e-5);
        assert!((sample(&h, 4.5).unwrap().pos.x - 4.5).abs() < 1e-5);
        // One interval past the newest: extrapolated; further: held.
        assert!((sample(&h, 8.0).unwrap().pos.x - 8.0).abs() < 1e-4);
        assert_eq!(sample(&h, 20.0).unwrap().pos.x, 6.0);
        assert!(sample(&VecDeque::new(), 1.0).is_none());
    }

    /// 10 % of the states lost: the shown position still moves smoothly (no step bigger than a frame's worth of motion
    /// with some slack), because the samples in between are interpolated across the gap.
    #[test]
    fn lost_states_do_not_make_jumps() {
        let mut h = VecDeque::new();
        let mut seed = 12345u64;
        for k in 0..200 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if seed.is_multiple_of(10) {
                continue; // lost
            }
            let tick = f64::from(k * 3);
            h.push_back((tick, pose(tick as f32 * 0.1)));
            while h.len() > HISTORY {
                h.pop_front();
            }
            // Show 6 ticks behind the newest state, one tick per frame.
            if k > 5 {
                let at = tick - 6.0;
                let a = sample(&h, at - 1.0).unwrap().pos.x;
                let b = sample(&h, at).unwrap().pos.x;
                assert!((b - a - 0.1).abs() < 0.05, "tick {at}: {a} -> {b}");
            }
        }
    }

    /// The wire keeps positions to a millimetre and rotations to about 1/30000; an entry of a moving object without
    /// fields is 19 bytes.
    #[test]
    fn entries_are_small_and_precise() {
        let s = Sent {
            node: NodeId::new("a").unwrap(),
            oid: ObjectId::from_bits(0),
            index: 7,
            incarnation: 2,
            last_owned_sequence: None,
            sync: Vec::new(),
            owner: spark_net::HOST,
            validate: None,
            always: false,
            pos: mm(Vec3::new(1.23456, -7.0, 0.0004)),
            rot: quat16(Quat::from_rotation_y(-2.5)),
            scale: Vec3::splat(2.0),
            fields: br#"{"hp":3}"#.to_vec(),
        };
        assert_eq!(encode_entry(&s, POS).len(), 19);
        let mut m = state_header(STATE_TAG, 42.0, 0);
        m.extend(encode_entry(&s, ALL));
        finish_state(&mut m, 1);
        let mut rep = Replication::new();
        rep.received.insert(7, Received::new(ObjectId::from_bits(0), 2, pose(0.0), spark_net::HOST, false));
        let lua = Lua::new();
        // Fields need a world; check the transform part only.
        let mut no_fields = state_header(STATE_TAG, 42.0, 0);
        no_fields.extend(encode_entry(&s, POS | ROT | SCALE));
        finish_state(&mut no_fields, 1);
        client_states(&lua, &mut rep, &no_fields).unwrap();
        let (t, p) = rep.received[&7].history[0];
        assert_eq!(t, 42.0);
        assert!(p.pos.distance(Vec3::new(1.235, -7.0, 0.0)) < 1e-4, "{}", p.pos);
        assert!(p.rot.dot(Quat::from_rotation_y(-2.5)).abs() > 0.99999);
        assert_eq!(p.scale, Vec3::splat(2.0));
        // Truncated and foreign messages are ignored.
        client_states(&lua, &mut rep, &m[..m.len() - 3]).unwrap();
        client_states(&lua, &mut rep, b"xyz").unwrap();
        client_states(&lua, &mut rep, &[]).unwrap();

        // A valid first entry in a truncated chunk must not touch the object.
        let mut partial = state_header(STATE_TAG, 43.0, 1);
        partial.extend(encode_entry(&s, POS));
        finish_state(&mut partial, 2);
        client_states(&lua, &mut rep, &partial).unwrap();
        assert_eq!(rep.received[&7].history.len(), 1);
    }

    #[test]
    fn invalid_state_entries_are_rejected() {
        let chunk = |mask, data: &[u8]| {
            let mut chunk = state_header(STATE_TAG, 42.0, 0);
            chunk.extend([7, 0, 2, 0, 0, 0, mask]);
            chunk.extend(data);
            finish_state(&mut chunk, 1);
            chunk
        };
        assert!(read_state(&chunk(0, &[])).is_none());
        assert!(read_state(&chunk(ALL + 1, &[])).is_none());
        assert!(read_state(&chunk(POS, &[0; 13])).is_none());
        assert!(read_state(&chunk(ROT, &[0; 8])).is_none());
        assert!(read_state(&chunk(SCALE, &f32::INFINITY.to_le_bytes().repeat(3))).is_none());
        assert!(read_state(&chunk(FIELDS, b"\x01\x00{")).is_none());
        assert!(read_state(&chunk(FIELDS, b"\x02\x00[]")).is_none());
        assert!(read_state(&chunk(FIELDS, b"\x00\x00")).is_some());

        let mut bad_tick = chunk(POS, &[0; 12]);
        bad_tick[1..9].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(read_state(&bad_tick).is_none());

        // An acknowledgement carries both parts and the newest applied move, exactly and nothing else.
        let ack = |mask: u8, data: &[u8]| {
            let mut chunk = state_header(ACK_TAG, 42.0, 0);
            chunk.extend([7, 0, 2, 0, 0, 0, mask]);
            chunk.extend(data);
            finish_state(&mut chunk, 1);
            chunk
        };
        // A valid one: position, rotation and the move number (an all-zero rotation is not one, hence the bytes).
        let mut good = [0u8; 24];
        good[12..20].copy_from_slice(&quat16(Quat::IDENTITY).map(i16::to_le_bytes).concat());
        assert!(read_state(&ack(POS | ROT, &good[..20])).is_none(), "the move number is missing");
        assert!(read_state(&ack(POS | ROT, &good[..23])).is_none(), "half a move number");
        assert!(read_state(&ack(POS | ROT, &[good.as_slice(), &[0; 4]].concat())).is_none(), "trailing bytes");
        assert!(read_state(&ack(POS | ROT, &good)).is_some());
        assert!(read_state(&ack(POS, &good[..16])).is_none(), "an acknowledgement has position and rotation");
        assert!(read_state(&ack(POS | ROT | SCALE, &good)).is_none(), "and nothing else");
        let mut no_entries = ack(POS | ROT, &good);
        no_entries[13..15].copy_from_slice(&0u16.to_le_bytes());
        assert!(read_state(&no_entries).is_none(), "no entries");
        let mut bad_ack_tick = ack(POS | ROT, &good);
        bad_ack_tick[1..9].copy_from_slice(&f64::INFINITY.to_le_bytes());
        assert!(read_state(&bad_ack_tick).is_none());

        // A correction is exactly one entry (an acknowledgement, unlike it, covers every owned object).
        let mut two = state_header(CORRECTION_TAG, 42.0, 0);
        for _ in 0..2 {
            encode_entry_header(&mut two, 7, 2, POS | ROT | SCALE);
            encode_transform(&mut two, POS | ROT | SCALE, [0; 3], quat16(Quat::IDENTITY), Vec3::ONE);
        }
        finish_state(&mut two, 2);
        assert!(read_state(&two).is_none());
    }

    /// An acknowledgement chunk as the host builds it: the pose it has and the newest move it applied.
    fn ack_chunk(tick: f64, entries: &[(u16, u32, [i32; 3], Quat, u32)]) -> Vec<u8> {
        let mut m = state_header(ACK_TAG, tick, 0);
        for &(index, incarnation, pos, rot, sequence) in entries {
            encode_entry_header(&mut m, index, incarnation, POS | ROT);
            encode_transform(&mut m, POS | ROT, pos, quat16(rot), Vec3::ONE);
            m.extend_from_slice(&sequence.to_le_bytes());
        }
        finish_state(&mut m, entries.len() as u16);
        m
    }

    /// The new tag on the wire, and the old ones unchanged around it.
    #[test]
    fn acknowledgements_round_trip_and_leave_the_old_tags_alone() {
        let rot = Quat::from_rotation_y(0.5);
        let chunk = ack_chunk(42.0, &[(7, 2, [1234, -2000, 0], rot, 19), (9, 3, mm(Vec3::new(1.0, 2.0, 3.0)), Quat::IDENTITY, 0)]);
        let parsed = read_state(&chunk).unwrap();
        assert_eq!((parsed.tag, parsed.entries.len()), (ACK_TAG, 2));
        let first = &parsed.entries[0];
        assert_eq!((first.index, first.incarnation, first.ack), (7, 2, Some(19)));
        assert!(first.pos.unwrap().distance(Vec3::new(1.234, -2.0, 0.0)) < 1e-4);
        assert!(first.rot.unwrap().dot(rot).abs() > 0.99999);
        assert!(first.scale.is_none() && first.fields.is_none());
        assert_eq!(parsed.entries[1].ack, Some(0), "0: no move applied yet");

        let s = Sent {
            node: NodeId::new("a").unwrap(),
            oid: ObjectId::from_bits(0),
            index: 7,
            incarnation: 2,
            last_owned_sequence: None,
            sync: Vec::new(),
            owner: 2,
            validate: None,
            always: false,
            pos: mm(Vec3::new(1.0, 2.0, 3.0)),
            rot: quat16(rot),
            scale: Vec3::ONE,
            fields: Vec::new(),
        };
        // 7 header, 12 position, 8 rotation, 4 sequence: what the doc says it costs.
        let mut entry = Vec::new();
        encode_ack(&mut entry, &s);
        assert_eq!(entry.len(), ACK_ENTRY_BYTES);
        assert_eq!(ACK_ENTRY_BYTES, 31);

        // The older tags parse exactly as before, with no acknowledgement in their entries.
        let mut states = state_header(STATE_TAG, 42.0, 0);
        states.extend(encode_entry(&s, POS));
        finish_state(&mut states, 1);
        let states = read_state(&states).unwrap();
        assert_eq!((states.tag, states.entries[0].ack), (STATE_TAG, None));
        assert_eq!(states.entries[0].pos, Some(Vec3::new(1.0, 2.0, 3.0)));
        let mut moves = state_header(OWNED_TAG, 42.0, 0);
        encode_entry_header(&mut moves, 7, 2, POS | ROT);
        encode_transform(&mut moves, POS | ROT, [0; 3], quat16(Quat::IDENTITY), Vec3::ONE);
        finish_state(&mut moves, 1);
        let moves = read_state(&moves).unwrap();
        assert_eq!((moves.tag, moves.entries[0].ack), (OWNED_TAG, None));
        let mut correction = state_header(CORRECTION_TAG, 42.0, 0);
        encode_entry_header(&mut correction, 7, 2, POS | ROT | SCALE);
        encode_transform(&mut correction, POS | ROT | SCALE, [0; 3], quat16(Quat::IDENTITY), Vec3::ONE);
        finish_state(&mut correction, 1);
        assert_eq!(read_state(&correction).unwrap().tag, CORRECTION_TAG);
    }

    /// A disagreement under the snap distance is removed at `net.correction_speed`, and no frame removes more than
    /// speed * dt: 0.6 m at 20 m/s and 1/60 s is gone in at most three frames (the acceptance bound).
    #[test]
    fn a_small_disagreement_is_removed_at_the_correction_speed() {
        let mut pending = VecDeque::new();
        for sequence in 1..=5 {
            predict(&mut pending, sequence, pose(0.0));
        }
        let measured = acknowledge(&mut pending, 2, Pose { pos: Vec3::new(0.6, 0.0, 0.0), ..pose(0.0) }, None, 4.0);
        assert!(!measured.snapped);
        assert!((measured.error.unwrap() - 0.6).abs() < 1e-5);
        assert_eq!(
            pending.iter().map(|(sequence, _)| *sequence).collect::<Vec<_>>(),
            [3, 4, 5],
            "the confirmed move and the older ones are gone"
        );
        assert!((measured.shift - Vec3::new(0.6, 0.0, 0.0)).length() < 1e-5);

        let mut shift = measured.shift;
        let mut frames = 0;
        while shift.length() > 1e-6 {
            frames += 1;
            assert!(frames <= 10, "the disagreement never went away");
            let (step, left) = smooth(shift, 20.0, 1.0 / 60.0);
            assert!(step.length() <= 20.0 / 60.0 + 1e-6, "a frame removed {} m", step.length());
            shift = left;
        }
        assert!(frames <= 3, "took {frames} frames");

        // 0 m/s removes all of it at once; a frame of no length removes nothing.
        let (step, left) = smooth(Vec3::new(0.6, 0.0, 0.0), 0.0, 1.0 / 60.0);
        assert_eq!(left, Vec3::ZERO);
        assert!((step.length() - 0.6).abs() < 1e-6);
        let (step, left) = smooth(Vec3::new(0.6, 0.0, 0.0), 20.0, 0.0);
        assert_eq!((step, left), (Vec3::ZERO, Vec3::new(0.6, 0.0, 0.0)));
    }

    /// The host moved a body it granted to a client that has nothing unconfirmed: its own pose is the prediction, so the
    /// gap is measured against it. And an acknowledgement measured against the confirmed move replaces the outstanding
    /// shift instead of adding to it, so a correction converges exactly once and never overshoots.
    #[test]
    fn an_acknowledgement_measures_against_the_confirmed_move_or_the_own_pose() {
        // Nothing unconfirmed (the move numbers of a client that just joined are still 0): the own pose is the reference.
        let mut pending = VecDeque::new();
        let mut current = pose(0.0);
        let host = Pose { pos: Vec3::new(0.6, 0.0, 0.0), ..pose(0.0) };
        let measured = acknowledge(&mut pending, 0, host, Some(current), 4.0);
        assert!(!measured.snapped);
        assert!((measured.error.unwrap() - 0.6).abs() < 1e-5);
        assert!((measured.shift - Vec3::new(0.6, 0.0, 0.0)).length() < 1e-5);
        // Unconfirmed moves of the same client: the reference is the move the host confirmed, never the own pose.
        let mut pending = VecDeque::new();
        predict(&mut pending, 1, pose(0.0));
        predict(&mut pending, 2, pose(0.0));
        let measured = acknowledge(&mut pending, 1, host, Some(pose(0.0)), 4.0);
        assert!((measured.shift - Vec3::new(0.6, 0.0, 0.0)).length() < 1e-5);
        assert_eq!(pending.iter().map(|(sequence, _)| *sequence).collect::<Vec<_>>(), [2]);

        // Two acknowledgements, three frames apart, at 20 m/s and 1/60 s: the second one names the remaining error
        // (the client sent its new pose), so the shifts add up to exactly the 0.6 m and the body never passes it.
        let (speed, dt) = (20.0f32, 1.0 / 60.0);
        let mut shift = Vec3::ZERO;
        let mut applied = 0.0f32;
        for _ in 0..2 {
            for _ in 0..3 {
                let (step, left) = smooth(shift, speed, dt);
                applied += step.x;
                shift = left;
            }
            current = Pose { pos: Vec3::new(applied, 0.0, 0.0), ..pose(0.0) };
            let mut pending = VecDeque::new();
            predict(&mut pending, 7, current);
            let measured = acknowledge(&mut pending, 7, host, Some(current), 4.0);
            assert!(!measured.snapped, "0.6 m is under the snap distance");
            assert!((measured.shift.x - (0.6 - applied)).abs() < 1e-4, "the remaining error, not the whole one again");
            shift = measured.shift;
        }
        assert!(applied <= 0.6 + 1e-4, "the correction overshot: {applied} m");
        // Two acknowledgements later the body is at the host's pose and nothing is left over: no accumulation, no overshoot.
        for _ in 0..10 {
            let (step, left) = smooth(shift, speed, dt);
            applied += step.x;
            shift = left;
        }
        assert!(shift.length() < 1e-4, "the correction never finished: {} m left", shift.length());
        assert!((applied - 0.6).abs() < 1e-3, "the correction applied {applied} m for a 0.6 m gap");
        // With nothing unconfirmed and no current pose given, nothing can be measured: the ack is ignored.
        let mut pending = VecDeque::new();
        assert!(acknowledge(&mut pending, 0, host, None, 4.0).error.is_none());
    }

    /// A disagreement over the snap distance is never smoothed; the window keeps the newest 64 moves.
    #[test]
    fn a_big_disagreement_snaps_and_the_window_keeps_64_moves() {
        let mut pending = VecDeque::new();
        for sequence in 1..=6 {
            predict(&mut pending, sequence, pose(0.0));
        }
        let measured = acknowledge(&mut pending, 3, Pose { pos: Vec3::new(5.0, 0.0, 0.0), ..pose(0.0) }, None, 4.0);
        assert!(measured.snapped);
        assert_eq!(measured.shift, Vec3::ZERO, "a teleport is not smoothed");
        assert!((measured.error.unwrap() - 5.0).abs() < 1e-5);
        assert!(pending.is_empty(), "a teleport replays nothing");

        let mut window = VecDeque::new();
        for sequence in 1..=WINDOW as u32 + 10 {
            predict(&mut window, sequence, pose(sequence as f32));
        }
        assert_eq!(window.len(), WINDOW);
        assert_eq!(window.front().map(|(sequence, _)| *sequence), Some(11));
        assert_eq!(window.back().map(|(sequence, _)| *sequence), Some(WINDOW as u32 + 10));
    }

    /// The client side of the acknowledgement: the disagreement is measured against the prediction, an older one that
    /// arrives late changes nothing, another object's is not ours, and a big one snaps at once.
    #[test]
    fn acknowledgements_measure_and_move_the_owned_body() {
        let lua = Lua::new();
        lua.set_app_data(Shared(Default::default()));
        let oid = with(&lua, |w| Ok(w.spawn_empty())).unwrap();
        let mut rep = Replication::new();
        let mut body = Received::new(oid, 2, pose(0.0), 1, true);
        predict(&mut body.pending, 5, pose(0.0));
        body.sent = 5;
        rep.received.insert(7, body);
        let other = with(&lua, |w| Ok(w.spawn_empty())).unwrap();
        rep.received.insert(8, Received::new(other, 2, pose(0.0), spark_net::HOST, false));
        assert!(prediction(&rep, oid).is_none(), "no acknowledgement yet");

        // The host applied move 5 and has the body 1 m further: a metre to remove, not a snap.
        client_states(&lua, &mut rep, &ack_chunk(42.0, &[(7, 2, mm(Vec3::new(1.0, 0.0, 0.0)), Quat::IDENTITY, 5)])).unwrap();
        let info = prediction(&rep, oid).unwrap();
        assert_eq!((info.sequence, info.pending), (5, 0));
        assert!((info.error - 1.0).abs() < 1e-5);
        assert_eq!(info.position, Vec3::new(1.0, 0.0, 0.0));
        let body = &rep.received[&7];
        assert!((body.shift - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5);

        // A late acknowledgement of an older move is ignored: the report never goes backwards.
        client_states(&lua, &mut rep, &ack_chunk(41.0, &[(7, 2, mm(Vec3::new(0.5, 0.0, 0.0)), Quat::IDENTITY, 4)])).unwrap();
        let late = prediction(&rep, oid).unwrap();
        assert_eq!(late.sequence, 5, "the older move is not reported");
        assert!((late.error - 1.0).abs() < 1e-5, "and measures nothing again");
        assert!((rep.received[&7].shift - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5, "and adds no second correction");

        // An acknowledgement of an object this client does not own is not ours, and neither is one of a move it never
        // sent (a garbled chunk, or one from a session that ended).
        client_states(&lua, &mut rep, &ack_chunk(42.0, &[(8, 2, mm(Vec3::new(9.0, 0.0, 0.0)), Quat::IDENTITY, 5)])).unwrap();
        assert!(rep.received[&8].last_ack.is_none());
        client_states(&lua, &mut rep, &ack_chunk(44.0, &[(7, 2, mm(Vec3::new(2.0, 0.0, 0.0)), Quat::IDENTITY, 99)])).unwrap();
        assert_eq!(prediction(&rep, oid).unwrap().sequence, 5, "a move that was never sent is not acknowledged");

        // Ten metres are a teleport: the body goes there now and the window is emptied.
        let mut far = VecDeque::new();
        predict(&mut far, 7, pose(1.0));
        rep.received.get_mut(&7).unwrap().pending = far;
        rep.received.get_mut(&7).unwrap().sent = 7;
        client_states(&lua, &mut rep, &ack_chunk(43.0, &[(7, 2, mm(Vec3::new(11.0, 0.0, 0.0)), Quat::IDENTITY, 7)])).unwrap();
        let body = &rep.received[&7];
        assert_eq!(body.shift, Vec3::ZERO, "a teleport is not smoothed");
        assert!(body.pending.is_empty());
        let position = with(&lua, |w| Ok(w.scene[oid].transform.position)).unwrap();
        assert_eq!(position, Vec3::new(11.0, 0.0, 0.0));
    }

    /// A refused move (a correction from the host) snaps the owner there at once and forgets the moves the host did not
    /// apply, so a refused move is never replayed.
    #[test]
    fn a_refused_move_snaps_and_forgets_the_moves_the_host_did_not_apply() {
        let lua = Lua::new();
        lua.set_app_data(Shared(Default::default()));
        let oid = with(&lua, |w| Ok(w.spawn_empty())).unwrap();
        let mut rep = Replication::new();
        let mut body = Received::new(oid, 2, pose(0.0), 1, true);
        for sequence in 1..=4 {
            predict(&mut body.pending, sequence, pose(0.0));
        }
        body.shift = Vec3::new(0.2, 0.0, 0.0);
        rep.received.insert(7, body);

        let mut chunk = state_header(CORRECTION_TAG, 42.0, 0);
        encode_entry_header(&mut chunk, 7, 2, POS | ROT | SCALE);
        encode_transform(&mut chunk, POS | ROT | SCALE, mm(Vec3::new(1.0, 2.0, 3.0)), quat16(Quat::IDENTITY), Vec3::ONE);
        finish_state(&mut chunk, 1);
        client_states(&lua, &mut rep, &chunk).unwrap();

        let body = &rep.received[&7];
        assert!(body.pending.is_empty(), "a refused move is not replayed");
        assert_eq!(body.shift, Vec3::ZERO);
        let position = with(&lua, |w| Ok(w.scene[oid].transform.position)).unwrap();
        assert_eq!(position, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn reordered_chunks_merge_by_replica_and_field_across_wrap() {
        let lua = Lua::new();
        let mut rep = Replication::new();
        let deliver = |rep: &mut Replication, index: u16, incarnation: u32, sequence, tick, mask, data: &[u8]| {
            let mut chunk = state_header(STATE_TAG, tick, sequence);
            chunk.extend(index.to_le_bytes());
            chunk.extend(incarnation.to_le_bytes());
            chunk.push(mask);
            chunk.extend(data);
            finish_state(&mut chunk, 1);
            client_states(&lua, rep, &chunk).unwrap();
        };
        let position = |x: i32| [x, 0, 0].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>();
        let replica = |incarnation| Received::new(ObjectId::from_bits(0), incarnation, pose(0.0), spark_net::HOST, false);
        deliver(&mut rep, 7, 2, 0, 42.0, POS, &position(1000));
        rep.received.insert(7, replica(2));
        rep.received.insert(8, replica(3));
        assert!(rep.received[&7].history.is_empty());

        deliver(&mut rep, 7, 2, 0, 42.0, POS, &position(2000));
        deliver(&mut rep, 8, 3, u32::MAX, 42.0, POS, &position(1000));
        deliver(&mut rep, 7, 2, u32::MAX, 42.0, POS, &position(1000));
        let scale = 2.0_f32.to_le_bytes().repeat(3);
        deliver(&mut rep, 7, 2, u32::MAX, 41.0, SCALE, &scale);
        assert_eq!(rep.received[&8].last.pos.x, 1.0);
        assert_eq!(rep.received[&7].history[0].0, 42.0);
        assert_eq!(rep.received[&7].history[0].1.pos.x, 2.0);
        assert_eq!(rep.received[&7].history[0].1.scale, Vec3::splat(2.0));

        // Same simulation tick after a pause, then a tick reset.
        deliver(&mut rep, 7, 2, 1, 42.0, POS, &position(3000));
        assert_eq!(rep.received[&7].history.len(), 1);
        assert_eq!(rep.received[&7].history[0].1.pos.x, 3.0);
        deliver(&mut rep, 7, 2, 2, 0.0, POS, &position(4000));
        assert_eq!(rep.received[&7].history[0].0, 0.0);
        assert_eq!(rep.received[&7].history[0].1.pos.x, 4.0);

        rep.received.insert(7, replica(4));
        deliver(&mut rep, 7, 2, 2, 42.0, POS, &position(4000));
        assert!(rep.received[&7].history.is_empty());
        deliver(&mut rep, 7, 4, 3, 0.0, POS, &position(5000));
        assert_eq!(rep.received[&7].last.pos.x, 5.0);
        assert!(!advance_sequence(&mut Some(0), 1 << 31));
    }

    /// ADR 0010 acceptance 3 and 5.
    #[test]
    fn a_lost_position_packet_converges_on_the_next_full_refresh() {
        let lua = Lua::new();
        let mut rep = Replication::new();
        rep.received.insert(7, Received::new(ObjectId::from_bits(0), 2, pose(0.0), spark_net::HOST, false));
        let deliver = |rep: &mut Replication, sequence, tick, mask, data: &[u8]| {
            let mut chunk = state_header(STATE_TAG, tick, sequence);
            chunk.extend(7u16.to_le_bytes());
            chunk.extend(2u32.to_le_bytes());
            chunk.push(mask);
            chunk.extend(data);
            finish_state(&mut chunk, 1);
            client_states(&lua, rep, &chunk).unwrap();
        };
        let position = |x: i32| [x, 0, 0].into_iter().flat_map(i32::to_le_bytes).collect::<Vec<_>>();
        let rotation = |q: Quat| q.to_array().into_iter().flat_map(|v| ((v * 32767.0).round() as i16).to_le_bytes()).collect::<Vec<_>>();
        let turned = Quat::from_rotation_y(1.0);

        deliver(&mut rep, 1, 10.0, POS, &position(1000));
        // Sequence 2 (position only) is lost; the rotation-only delta of sequence 3 still applies on its own.
        deliver(&mut rep, 3, 12.0, ROT, &rotation(turned));
        assert_eq!(rep.received[&7].last.pos.x, 1.0, "the lost position is not invented");
        assert!(rep.received[&7].last.rot.dot(turned).abs() > 0.999);
        // The periodic full refresh supplies everything again.
        let mut full = position(3000);
        full.extend(rotation(turned));
        full.extend(1.0_f32.to_le_bytes().repeat(3));
        deliver(&mut rep, 4, 13.0, POS | ROT | SCALE, &full);
        let r = &rep.received[&7];
        assert_eq!(r.last.pos.x, 3.0);
        assert_eq!(r.history.back().unwrap().1.pos.x, 3.0);

        // A chunk whose second entry is malformed changes nothing, even though the first one is valid.
        let before = (r.last.pos, r.history.len(), r.freshness.pos);
        let mut chunk = state_header(STATE_TAG, 14.0, 5);
        chunk.extend(7u16.to_le_bytes());
        chunk.extend(2u32.to_le_bytes());
        chunk.push(POS);
        chunk.extend(position(9000));
        chunk.extend(7u16.to_le_bytes());
        chunk.extend(2u32.to_le_bytes());
        chunk.push(ALL + 1);
        finish_state(&mut chunk, 2);
        client_states(&lua, &mut rep, &chunk).unwrap();
        let r = &rep.received[&7];
        assert_eq!((r.last.pos, r.history.len(), r.freshness.pos), before);
    }

    #[test]
    fn fragmented_states_converge_over_conditioned_udp() {
        use spark_net::udp::{SERVER, Udp};

        let link = spark_net::LinkConditioner {
            latency: Duration::from_millis(20),
            jitter: Duration::from_millis(20),
            loss: 0.06,
            duplicate: 0.1,
            seed: 351,
        };
        let socket = Udp::host("127.0.0.1:0", 2).unwrap().with_conditioner(link);
        let addr = socket.local_addr().unwrap();
        let cfg = spark_net::HostConfig { port: 0, max_players: 2, public: false, game: "replication".into(), password: None };
        let mut host = spark_net::Net::host_on(Box::new(socket), cfg, addr.port()).unwrap();
        let socket = Udp::connect(&addr.to_string()).unwrap().with_conditioner(spark_net::LinkConditioner { seed: 352, ..link });
        let mut client = spark_net::Net::join_on(Box::new(socket), SERVER, "replication", None, addr.port(), None);
        let lua_with_world = || {
            let lua = Lua::new();
            lua.set_app_data(Shared(Default::default()));
            lua
        };
        let (host_lua, client_lua) = (lua_with_world(), lua_with_world());
        let (mut sent, mut received) = (Replication::new(), Replication::new());
        sent.bandwidth = 64.0 * 1024.0;
        let ids = (0..100).map(|_| with(&host_lua, |w| Ok(w.spawn_empty())).unwrap()).collect::<Vec<_>>();
        for (index, &id) in ids.iter().enumerate() {
            let sync = if index < 2 { vec!["name".into()] } else { Vec::new() };
            let opts = Options { sync, owner: spark_net::HOST, validate: None, always: false };
            replicate(&host_lua, &mut sent, &mut host, &Obj(id), opts).unwrap();
        }
        let start = std::time::Instant::now();
        let wanted = ["a".repeat(8500), "b".repeat(8500)];
        let mut moving_since = None;
        loop {
            with(&host_lua, |w| {
                w.time.unscaled_elapsed = start.elapsed().as_secs_f64();
                Ok(())
            })
            .unwrap();
            host.set_tick((start.elapsed().as_secs_f64() * 60.0) as u64, 60.0);
            host.poll();
            host_frame(&host_lua, &mut sent, &mut host).unwrap();
            for event in client.poll() {
                match event {
                    spark_net::Event::Message { name, data, .. } => {
                        client_message(&client_lua, &mut received, &name, &data, client.id()).unwrap();
                    }
                    spark_net::Event::Raw { bytes, channel, .. } => {
                        assert_eq!(channel, spark_net::Channel::Unreliable);
                        client_states(&client_lua, &mut received, &bytes).unwrap();
                    }
                    _ => {}
                }
            }
            if received.len() == 100 {
                let elapsed = moving_since.get_or_insert_with(std::time::Instant::now).elapsed();
                let moving = elapsed < Duration::from_secs(1);
                let offset = if moving { elapsed.as_secs_f32() } else { 1.0 };
                with(&host_lua, |w| {
                    for (index, &id) in ids.iter().enumerate() {
                        w.scene[id].transform.position.x = index as f32 + offset;
                        if index < wanted.len() {
                            w.scene[id].name.clone_from(&wanted[index]);
                        }
                    }
                    Ok(())
                })
                .unwrap();
                let names_arrived = with(&client_lua, |w| Ok(wanted.iter().all(|name| w.scene.find(name).is_some()))).unwrap();
                let all_arrived = (0..100).all(|index| {
                    received.received.get(&(index as u16)).is_some_and(|object| (object.last.pos.x - (index as f32 + 1.0)).abs() < 0.01)
                });
                if !moving && names_arrived && all_arrived {
                    break;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(12), "replicas did not converge");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
