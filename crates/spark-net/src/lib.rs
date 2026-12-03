//! Named messages between a host and its clients (ADR 0008), on a swappable transport (ADR 0009).
//!
//! One game hosts ([`Net::host`]), others join ([`Net::join`]). Every message has a name and JSON data and travels on a
//! [`Channel`]. Nothing runs in the background: the game calls [`Net::poll`] once per frame, which reads the network,
//! resends what was lost and returns what happened, so handlers run on the game thread in arrival order.
//!
//! Layers: [`transport`] moves packets ([`udp::Udp`] by default, [`transport::Loopback`] in tests); this module is the
//! session (handshake with game name, protocol and password; peer ids; limits) and the messages.
#![forbid(unsafe_code)]

pub mod transport;
pub mod udp;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub use transport::{Channel, LinkConditioner, LinkStats, PeerId, Transport, TransportEvent};

/// Version of the session protocol; both sides must have the same.
pub const PROTOCOL: u32 = 2;
const MAGIC: &str = "SPKNET";
/// Largest data of one message, in bytes of its JSON.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Longest message name.
pub const MAX_NAME: usize = 64;
/// A peer that sends more messages than this between two polls is disconnected (`"flood"`).
pub const MAX_QUEUED: usize = 2048;
/// ... or more bytes than this.
pub const MAX_QUEUED_BYTES: usize = 1 << 20;
/// Time a new connection has for its `hello`, and a join for the answer.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// Most players a host accepts.
pub const MAX_PLAYERS: u32 = 64;
/// Peer id of the host.
pub const HOST: u32 = udp::SERVER;

/// What happened since the last [`Net::poll`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A client joined (host) / the connection to the host is ready (client: peer [`HOST`]).
    Join(u32),
    /// A peer left; the reason is `"closed"` (it closed the game), `"kicked"`, `"flood"`, `"timeout"` or the error.
    Leave(u32, String),
    Message {
        from: u32,
        name: String,
        data: Value,
        channel: Channel,
    },
}

/// Settings of [`Net::host`].
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// 0 = any free port (see [`Net::port`]).
    pub port: u16,
    pub max_players: u32,
    /// Listen on every address (other machines can join); otherwise 127.0.0.1 only.
    pub public: bool,
    /// Name of the game: a client of another game is refused.
    pub game: String,
    pub password: Option<String>,
}

/// To whom [`Net::send`] sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Host: every client. Client: the host.
    All,
    Peer(u32),
}

enum Side {
    Host { game: String, password: Option<String>, max_players: u32, pending: BTreeMap<PeerId, Instant> },
    Client { server: PeerId, hello: Option<Vec<u8>>, joined: bool, started: Instant },
}

/// A host or a client. Dropping it closes every connection.
pub struct Net {
    transport: Box<dyn Transport>,
    side: Side,
    id: u32,
    port: u16,
    /// Peers that finished the handshake.
    peers: Vec<PeerId>,
    closed: bool,
    /// Messages and bytes of each peer in the current poll.
    counted: BTreeMap<PeerId, (usize, usize)>,
    /// Peers kicked since the last poll (their `Leave` comes from the next one).
    kicked: Vec<PeerId>,
    /// Connections that were refused: closed a second later, when the refusal had time to arrive.
    refused: Vec<(PeerId, Instant)>,
}

/// Validates a message name: 1 to 64 characters, letters, digits, `_`, `-`, `.`, `:`.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok =
        !name.is_empty() && name.len() <= MAX_NAME && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    if ok { Ok(()) } else { Err(format!("message name '{name}': 1 to {MAX_NAME} letters, digits, '_', '-', '.' or ':'")) }
}

fn encode(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_default()
}

impl Net {
    /// Starts hosting on UDP. The host is peer [`HOST`]; clients get 2, 3, ...
    pub fn host(cfg: HostConfig) -> Result<Self, String> {
        if cfg.max_players == 0 || cfg.max_players > MAX_PLAYERS {
            return Err(format!("max_players must be 1 to {MAX_PLAYERS}, got {}", cfg.max_players));
        }
        let ip = if cfg.public { "0.0.0.0" } else { "127.0.0.1" };
        // The transport accepts a few more than the game so a full game can still answer "full".
        let udp = udp::Udp::host(&format!("{ip}:{}", cfg.port), cfg.max_players as usize + 4).map_err(|e| e.to_string())?;
        let port = udp.local_addr().map(|a| a.port()).unwrap_or(cfg.port);
        Ok(Self::host_on(Box::new(udp), cfg, port))
    }

    /// Hosting on any transport (tests: a [`transport::Loopback`]).
    pub fn host_on(transport: Box<dyn Transport>, cfg: HostConfig, port: u16) -> Self {
        Self {
            transport,
            side: Side::Host { game: cfg.game, password: cfg.password, max_players: cfg.max_players, pending: BTreeMap::new() },
            id: HOST,
            port,
            peers: Vec::new(),
            closed: false,
            counted: BTreeMap::new(),
            kicked: Vec::new(),
            refused: Vec::new(),
        }
    }

    /// Starts joining the host at `addr` (`"192.168.1.5:7777"`) over UDP. Returns at once; [`Net::poll`] reports
    /// `Join(HOST)` when the host welcomed this client, or `Leave(HOST, reason)` when it refused or did not answer
    /// within 5 s.
    pub fn join(addr: &str, game: &str, password: Option<&str>) -> Result<Self, String> {
        let udp = udp::Udp::connect(addr).map_err(|e| e.to_string())?;
        let port = addr.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Ok(Self::join_on(Box::new(udp), HOST, game, password, port))
    }

    /// Joining over any transport; `server` is the host's id on that transport.
    pub fn join_on(transport: Box<dyn Transport>, server: PeerId, game: &str, password: Option<&str>, port: u16) -> Self {
        let hello = json!({ "t": "hello", "magic": MAGIC, "v": PROTOCOL, "game": game, "pw": password });
        Self {
            transport,
            side: Side::Client { server, hello: Some(encode(&hello)), joined: false, started: Instant::now() },
            id: 0,
            port,
            peers: Vec::new(),
            closed: false,
            counted: BTreeMap::new(),
            kicked: Vec::new(),
            refused: Vec::new(),
        }
    }

    /// A client that is still waiting for the host's answer.
    pub fn is_joining(&self) -> bool {
        matches!(self.side, Side::Client { joined: false, .. }) && !self.closed
    }

    /// The client side of the handshake. True when the packet was part of it.
    fn client_handshake(&mut self, e: &TransportEvent, out: &mut Vec<Event>) -> bool {
        let Side::Client { server, hello, joined, .. } = &mut self.side else { return false };
        if *joined {
            return false;
        }
        let server = *server;
        match e {
            TransportEvent::Connected(p) if *p == server => {
                if let Some(h) = hello.take() {
                    let _ = self.transport.send(server, Channel::Reliable, &h);
                }
                true
            }
            TransportEvent::Disconnected(p, reason) if *p == server => {
                let reason = reason.strip_prefix("refused: ").map(|r| format!("the host refused: {r}")).unwrap_or(reason.clone());
                self.fail(reason, out);
                true
            }
            TransportEvent::Packet(p, Channel::Reliable, bytes) if *p == server => {
                let answer: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
                match answer.get("t").and_then(Value::as_str) {
                    Some("welcome") => match answer.get("id").and_then(Value::as_u64).filter(|i| *i > u64::from(HOST)) {
                        Some(id) => {
                            self.id = id as u32;
                            *joined = true;
                            self.peers = vec![server];
                            out.push(Event::Join(server));
                        }
                        None => self.fail("a welcome without an id".into(), out),
                    },
                    Some("refuse") => {
                        let reason = answer.get("reason").and_then(Value::as_str).unwrap_or("no reason");
                        self.fail(format!("the host refused: {reason}"), out);
                    }
                    _ => self.fail("did not answer like a Spark host".into(), out),
                }
                true
            }
            _ => false,
        }
    }

    /// Joining failed: `Leave(HOST, reason)`, and the connection is closed.
    fn fail(&mut self, reason: String, out: &mut Vec<Event>) {
        out.push(Event::Leave(HOST, reason));
        self.close();
    }
    /// This side's peer id ([`HOST`] for the host).
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn is_host(&self) -> bool {
        matches!(self.side, Side::Host { .. })
    }

    /// Port the host listens on (a client: the port of the host).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Connected peers (the host: its clients; a client: `[HOST]` while connected).
    pub fn peers(&self) -> Vec<u32> {
        self.peers.clone()
    }

    /// Quality of the link to a peer.
    pub fn stats(&self, peer: u32) -> Option<LinkStats> {
        self.transport.stats(peer)
    }

    /// Sends a message. Errors: a bad name, data over [`MAX_MESSAGE`], an unknown peer, a client sending to another
    /// client (clients talk to the host only).
    pub fn send(&mut self, to: Target, name: &str, data: &Value, channel: Channel) -> Result<(), String> {
        if self.closed {
            return Err("not connected".into());
        }
        check_name(name)?;
        let size = encode(data).len();
        if size > MAX_MESSAGE {
            return Err(format!("message '{name}' is {} KiB; at most {} KiB", size.div_ceil(1024), MAX_MESSAGE / 1024));
        }
        let ids: Vec<u32> = match to {
            Target::All => self.peers.clone(),
            Target::Peer(p) if !self.is_host() && p != HOST => {
                return Err(format!("a client sends to the host only (peer {HOST}), not to peer {p}; the host can pass it on"));
            }
            Target::Peer(p) if self.peers.contains(&p) => vec![p],
            Target::Peer(p) => return Err(format!("no peer {p} (peers: {:?})", self.peers)),
        };
        let body = encode(&json!({ "t": "msg", "n": name, "d": data }));
        for id in ids {
            self.transport.send(id, channel, &body).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Disconnects one client (host only); it hears `"kicked"`.
    pub fn kick(&mut self, peer: u32) -> Result<(), String> {
        if !self.is_host() {
            return Err("only the host can kick".into());
        }
        if !self.peers.contains(&peer) {
            return Err(format!("no peer {peer}"));
        }
        self.transport.disconnect(peer, "kicked");
        self.peers.retain(|p| *p != peer);
        self.kicked.push(peer);
        Ok(())
    }

    /// Everything that happened since the last call, in order.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out: Vec<Event> = self.kicked.drain(..).map(|p| Event::Leave(p, "kicked".into())).collect();
        if self.closed {
            return out;
        }
        let mut events = Vec::new();
        self.transport.poll(&mut events);
        self.counted.clear();
        for e in events {
            if self.client_handshake(&e, &mut out) {
                continue;
            }
            match e {
                TransportEvent::Connected(p) => {
                    if let Side::Host { pending, .. } = &mut self.side {
                        pending.insert(p, Instant::now());
                    }
                }
                TransportEvent::Disconnected(p, reason) => {
                    if let Side::Host { pending, .. } = &mut self.side {
                        pending.remove(&p);
                    }
                    if self.peers.contains(&p) {
                        self.peers.retain(|q| *q != p);
                        out.push(Event::Leave(p, reason));
                    }
                }
                TransportEvent::Packet(p, channel, bytes) => {
                    if self.is_host() && !self.peers.contains(&p) {
                        self.handshake(p, &bytes, &mut out);
                        continue;
                    }
                    if !self.peers.contains(&p) {
                        continue;
                    }
                    let c = self.counted.entry(p).or_default();
                    c.0 += 1;
                    c.1 += bytes.len();
                    if c.0 > MAX_QUEUED || c.1 > MAX_QUEUED_BYTES {
                        self.cut(p, "flood", &mut out);
                        continue;
                    }
                    let msg: Option<(String, Value)> = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| {
                        let name = v.get("n")?.as_str().filter(|n| check_name(n).is_ok())?.to_string();
                        (v.get("t")?.as_str()? == "msg").then(|| (name, v.get("d").cloned().unwrap_or(Value::Null)))
                    });
                    match msg {
                        Some((name, data)) => out.push(Event::Message { from: p, name, data, channel }),
                        None => self.cut(p, "error: a message that is not one", &mut out),
                    }
                }
            }
        }
        // A connection that never says hello is dropped.
        if let Side::Client { joined: false, started, .. } = &self.side
            && started.elapsed() > HANDSHAKE
            && !self.closed
        {
            self.fail("the host did not answer (is a Spark game hosting there?)".into(), &mut out);
            return out;
        }
        let late: Vec<PeerId> = match &mut self.side {
            Side::Host { pending, .. } => {
                let l: Vec<PeerId> = pending.iter().filter(|(_, t)| t.elapsed() > HANDSHAKE).map(|(p, _)| *p).collect();
                for p in &l {
                    pending.remove(p);
                }
                l
            }
            Side::Client { .. } => Vec::new(),
        };
        for p in late {
            self.transport.disconnect(p, "no hello");
        }
        let now = Instant::now();
        let done: Vec<PeerId> =
            self.refused.iter().filter(|(_, t)| now.duration_since(*t) > Duration::from_secs(1)).map(|(p, _)| *p).collect();
        self.refused.retain(|(_, t)| now.duration_since(*t) <= Duration::from_secs(1));
        for p in done {
            self.transport.disconnect(p, "refused");
        }
        out
    }

    fn cut(&mut self, peer: PeerId, reason: &str, out: &mut Vec<Event>) {
        self.transport.disconnect(peer, reason);
        if self.peers.contains(&peer) {
            self.peers.retain(|p| *p != peer);
            out.push(Event::Leave(peer, reason.to_string()));
        }
    }

    /// The host's answer to a `hello`.
    fn handshake(&mut self, peer: PeerId, bytes: &[u8], out: &mut Vec<Event>) {
        let Side::Host { game, password, max_players, pending } = &mut self.side else { return };
        if pending.remove(&peer).is_none() {
            return;
        }
        let hello: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
        let field = |k: &str| hello.get(k).and_then(Value::as_str);
        let refusal = if hello.get("t").and_then(Value::as_str) != Some("hello") || field("magic") != Some(MAGIC) {
            Some("not a Spark game".to_string())
        } else if hello.get("v").and_then(Value::as_u64) != Some(u64::from(PROTOCOL)) {
            let v = hello.get("v").and_then(Value::as_u64).unwrap_or(0);
            Some(format!("network protocol {v}, the host speaks {PROTOCOL} (use the same Spark version)"))
        } else if field("game") != Some(game.as_str()) {
            Some(format!("this host runs the game '{game}', not '{}'", field("game").unwrap_or("")))
        } else if password.as_deref() != field("pw") {
            Some("wrong password".into())
        } else if self.peers.len() as u32 >= *max_players {
            Some(format!("the game is full ({max_players} players)"))
        } else {
            None
        };
        match refusal {
            Some(reason) => {
                let _ = self.transport.send(peer, Channel::Reliable, &encode(&json!({ "t": "refuse", "reason": reason })));
                // The refusal must arrive before the disconnect: the transport keeps sending what is queued, and
                // the client closes when it reads the refusal. A client that never reads it times out.
                self.refused.push((peer, Instant::now()));
            }
            None => {
                let _ = self.transport.send(peer, Channel::Reliable, &encode(&json!({ "t": "welcome", "id": peer })));
                self.peers.push(peer);
                out.push(Event::Join(peer));
            }
        }
    }

    /// Closes every connection (also done on drop). Peers see `Leave(.., "closed")`.
    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        for p in self.transport.peers() {
            self.transport.disconnect(p, "closed");
        }
        self.peers.clear();
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

impl std::fmt::Debug for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Net").field("id", &self.id).field("is_host", &self.is_host()).field("port", &self.port).finish()
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
