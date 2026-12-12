//! Named messages between a host and its clients (ADR 0008), on a swappable transport (ADR 0009).
//!
//! One game hosts ([`Net::host`]), others join ([`Net::join`]). Every message has a name and JSON data and travels on a
//! [`Channel`]. Nothing runs in the background: the game calls [`Net::poll`] once per frame, which reads the network,
//! resends what was lost and returns what happened, so handlers run on the game thread in arrival order.
//!
//! Layers: [`transport`] moves packets ([`udp::Udp`] by default, [`transport::Loopback`] in tests); this module is the
//! session: handshake (game name, protocol, password), player numbers that survive a reconnect, the host's tick clock,
//! limits, and the messages.
#![forbid(unsafe_code)]

mod lab;
pub mod transport;
pub mod udp;

pub use lab::NetLab;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub use transport::{Channel, LinkConditioner, LinkStats, PeerId, Transport, TransportEvent};

/// Version of the session protocol; both sides must have the same.
pub const PROTOCOL: u32 = 5;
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
/// A peer whose link timed out may come back this long with the same number.
pub const RECONNECT: Duration = Duration::from_secs(10);
/// Reliable messages kept for a peer whose link is lost, until it is back (more: it leaves with `"too slow"`).
const MAX_BACKLOG_BYTES: usize = 1 << 20;
/// How often the host tells its clients its tick.
const CLOCK_EVERY: Duration = Duration::from_millis(250);
/// Most players a host accepts.
pub const MAX_PLAYERS: u32 = 64;
/// Player number of the host.
pub const HOST: u32 = 1;

/// First byte of a [`Net::send_raw`] packet (JSON packets start with `{`).
const RAW: u8 = 0xB5;

/// What happened since the last [`Net::poll`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A client joined (host) / the host welcomed this client (client: player [`HOST`]).
    Join(u32),
    /// A player left; the reason is `"closed"` (it closed the game), `"kicked"`, `"flood"`, `"timeout"` (gone longer
    /// than [`RECONNECT`]), `"too slow"`, or why joining failed.
    Leave(u32, String),
    /// Binary data of the engine (replication states), sent with [`Net::send_raw`]; never seen by game handlers.
    Raw {
        from: u32,
        bytes: Vec<u8>,
        channel: Channel,
    },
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

/// A new transport to the host, for a client that reconnects.
pub type Dial = Box<dyn FnMut() -> Result<(Box<dyn Transport>, PeerId), String> + Send>;

/// One player as the host sees it.
struct Player {
    /// The transport connection now; `None` while lost.
    link: Option<PeerId>,
    token: u64,
    lost_since: Option<Instant>,
    /// Reliable messages sent while the link was lost.
    backlog: Vec<Vec<u8>>,
    backlog_bytes: usize,
}

enum Side {
    Host {
        game: String,
        password: Option<String>,
        max_players: u32,
        /// Connections that have not said hello yet.
        pending: BTreeMap<PeerId, Instant>,
        players: BTreeMap<u32, Player>,
        next_player: u32,
        last_clock: Option<Instant>,
    },
    Client {
        server: PeerId,
        hello: Value,
        state: ClientState,
        started: Instant,
        token: Option<u64>,
        dial: Option<Dial>,
        lost_since: Option<Instant>,
        backlog: Vec<Vec<u8>>,
        backlog_bytes: usize,
        /// The host's tick, when it was heard, and its tick rate.
        clock: Option<(f64, Instant, f64)>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ClientState {
    /// Waiting for the transport to connect, then for the welcome.
    Joining {
        said_hello: bool,
    },
    Joined,
    /// The link was lost; waiting for the new one, then for the welcome.
    Resuming {
        said_hello: bool,
    },
}

/// A host or a client. Dropping it closes every connection.
pub struct Net {
    transport: Box<dyn Transport>,
    side: Side,
    id: u32,
    port: u16,
    closed: bool,
    /// Messages and bytes of each connection in the current poll.
    counted: BTreeMap<PeerId, (usize, usize)>,
    /// Players that left by this side's own call (kick), reported by the next poll.
    left: Vec<(u32, String)>,
    /// Connections that were refused: closed a second later, when the refusal had time to arrive.
    refused: Vec<(PeerId, Instant)>,
    /// The host's tick (set by the game every fixed step) and its rate.
    tick: u64,
    tick_rate: f64,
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

/// A token a player shows to come back after a lost link.
fn token() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    h.finish() | 1
}

impl Net {
    /// Starts hosting on UDP. The host is player [`HOST`]; clients get 2, 3, ...
    pub fn host(cfg: HostConfig) -> Result<Self, String> {
        if cfg.max_players == 0 || cfg.max_players > MAX_PLAYERS {
            return Err(format!("max_players must be 1 to {MAX_PLAYERS}, got {}", cfg.max_players));
        }
        let ip = if cfg.public { "0.0.0.0" } else { "127.0.0.1" };
        // The transport accepts more than the game: a full game can still answer "full", and players coming back
        // after a lost link need their slot.
        let udp = udp::Udp::host(&format!("{ip}:{}", cfg.port), cfg.max_players as usize * 2 + 4).map_err(|e| e.to_string())?;
        let port = udp.local_addr().map(|a| a.port()).unwrap_or(cfg.port);
        Self::host_on(Box::new(udp), cfg, port)
    }

    /// Hosting on any transport (tests: a [`transport::Loopback`]).
    pub fn host_on(transport: Box<dyn Transport>, cfg: HostConfig, port: u16) -> Result<Self, String> {
        if cfg.max_players == 0 || cfg.max_players > MAX_PLAYERS {
            return Err(format!("max_players must be 1 to {MAX_PLAYERS}, got {}", cfg.max_players));
        }
        Ok(Self {
            transport,
            side: Side::Host {
                game: cfg.game,
                password: cfg.password,
                max_players: cfg.max_players,
                pending: BTreeMap::new(),
                players: BTreeMap::new(),
                next_player: HOST + 1,
                last_clock: None,
            },
            id: HOST,
            port,
            closed: false,
            counted: BTreeMap::new(),
            left: Vec::new(),
            refused: Vec::new(),
            tick: 0,
            tick_rate: 60.0,
        })
    }

    /// Starts joining the host at `addr` (`"192.168.1.5:7777"`) over UDP. Returns at once; [`Net::poll`] reports
    /// `Join(HOST)` when the host welcomed this client, or `Leave(HOST, reason)` when it refused or did not answer
    /// within 5 s. A link that times out later is dialed again for [`RECONNECT`].
    pub fn join(addr: &str, game: &str, password: Option<&str>) -> Result<Self, String> {
        let udp = udp::Udp::connect(addr).map_err(|e| e.to_string())?;
        let port = addr.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let again = addr.to_string();
        let dial: Dial = Box::new(move || {
            let t: Box<dyn Transport> = Box::new(udp::Udp::connect(&again).map_err(|e| e.to_string())?);
            Ok((t, udp::SERVER))
        });
        Ok(Self::join_on(Box::new(udp), udp::SERVER, game, password, port, Some(dial)))
    }

    /// Joining over any transport; `server` is the host's id on that transport, `dial` makes a new link after a loss
    /// (`None`: a lost link ends the session).
    pub fn join_on(
        transport: Box<dyn Transport>,
        server: PeerId,
        game: &str,
        password: Option<&str>,
        port: u16,
        dial: Option<Dial>,
    ) -> Self {
        let hello = json!({ "t": "hello", "magic": MAGIC, "v": PROTOCOL, "game": game, "pw": password });
        Self {
            transport,
            side: Side::Client {
                server,
                hello,
                state: ClientState::Joining { said_hello: false },
                started: Instant::now(),
                token: None,
                dial,
                lost_since: None,
                backlog: Vec::new(),
                backlog_bytes: 0,
                clock: None,
            },
            id: 0,
            port,
            closed: false,
            counted: BTreeMap::new(),
            left: Vec::new(),
            refused: Vec::new(),
            tick: 0,
            tick_rate: 60.0,
        }
    }

    /// This side's player number ([`HOST`] for the host, 0 for a client not welcomed yet).
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn is_host(&self) -> bool {
        matches!(self.side, Side::Host { .. })
    }

    /// A client that is still waiting for the host's first answer.
    pub fn is_joining(&self) -> bool {
        !self.closed && matches!(self.side, Side::Client { state: ClientState::Joining { .. }, .. })
    }

    /// A client whose link was lost and that is dialing the host again (messages wait meanwhile).
    pub fn is_reconnecting(&self) -> bool {
        !self.closed && matches!(self.side, Side::Client { state: ClientState::Resuming { .. }, .. })
    }

    /// Port the host listens on (a client: the port of the host).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Players connected now (the host: its clients, also those coming back from a lost link; a client: `[HOST]`).
    pub fn peers(&self) -> Vec<u32> {
        match &self.side {
            Side::Host { players, .. } => players.keys().copied().collect(),
            Side::Client { state, .. } if !self.closed && !matches!(state, ClientState::Joining { .. }) => vec![HOST],
            Side::Client { .. } => Vec::new(),
        }
    }

    /// Quality of the link to a player.
    pub fn stats(&self, player: u32) -> Option<LinkStats> {
        let link = match &self.side {
            Side::Host { players, .. } => players.get(&player)?.link?,
            Side::Client { server, .. } if player == HOST => *server,
            Side::Client { .. } => return None,
        };
        self.transport.stats(link)
    }

    /// The host: its tick, set by the game every fixed step ([`Net::set_tick`]). A client: the host's tick now,
    /// estimated from the last clock message and half the round trip.
    pub fn tick(&self) -> f64 {
        match &self.side {
            Side::Host { .. } => self.tick as f64,
            Side::Client { clock: Some((tick, at, rate)), .. } => tick + at.elapsed().as_secs_f64() * rate,
            Side::Client { .. } => 0.0,
        }
    }

    /// Ticks per second of the host (a client: as the host said; 60 until it did).
    pub fn tick_rate(&self) -> f64 {
        match &self.side {
            Side::Host { .. } => self.tick_rate,
            Side::Client { clock: Some((_, _, rate)), .. } => *rate,
            Side::Client { .. } => 60.0,
        }
    }

    /// The host's tick and how many ticks a second it runs (the game's fixed step).
    pub fn set_tick(&mut self, tick: u64, rate: f64) {
        self.tick = tick;
        self.tick_rate = rate;
    }

    /// Sends a message. Errors: a bad name, data over [`MAX_MESSAGE`], an unknown player, a client sending to another
    /// client (clients talk to the host only). To a player whose link is lost, reliable messages wait for it.
    pub fn send(&mut self, to: Target, name: &str, data: &Value, channel: Channel) -> Result<(), String> {
        if self.closed {
            return Err("not connected".into());
        }
        check_name(name)?;
        let size = encode(data).len();
        if size > MAX_MESSAGE {
            return Err(format!("message '{name}' is {} KiB; at most {} KiB", size.div_ceil(1024), MAX_MESSAGE / 1024));
        }
        let body = encode(&json!({ "t": "msg", "n": name, "d": data }));
        let peers = self.peers();
        let ids: Vec<u32> = match to {
            Target::All => peers,
            Target::Peer(p) if !self.is_host() && p != HOST => {
                return Err(format!("a client sends to the host only (player {HOST}), not to player {p}; the host can pass it on"));
            }
            Target::Peer(p) if peers.contains(&p) => vec![p],
            Target::Peer(p) => return Err(format!("no player {p} (players: {peers:?})")),
        };
        if self.is_joining() {
            return Err("not connected yet: wait for net.on(\"join\")".into());
        }
        let mut slow = Vec::new();
        for id in ids {
            match &mut self.side {
                Side::Host { players, .. } => {
                    let Some(p) = players.get_mut(&id) else { continue };
                    let sent = match p.link {
                        Some(link) => self.transport.send(link, channel, &body),
                        None => Err(transport::NetError::UnknownPeer(id)),
                    };
                    match sent {
                        Ok(()) => {}
                        // The transport refuses what it will not buffer: this player is not reading. Fatal, because
                        // waiting would only move the unbounded queue one layer up.
                        Err(transport::NetError::TooSlow { .. }) => slow.push(id),
                        // A link that died a moment ago and is not known as lost yet refuses: the message waits too.
                        Err(_) if channel == Channel::Reliable => {
                            p.backlog_bytes += body.len();
                            p.backlog.push(body.clone());
                            if p.backlog_bytes > MAX_BACKLOG_BYTES {
                                slow.push(id);
                            }
                        }
                        Err(_) => {}
                    }
                }
                Side::Client { server, state, backlog, backlog_bytes, .. } => match state {
                    ClientState::Joined => match self.transport.send(*server, channel, &body) {
                        Ok(()) => {}
                        Err(transport::NetError::TooSlow { messages, bytes }) => {
                            return Err(format!(
                                "the link to the host is too slow: {messages} messages ({bytes} bytes) are waiting; send less"
                            ));
                        }
                        Err(_) if channel == Channel::Reliable => {
                            *backlog_bytes += body.len();
                            backlog.push(body.clone());
                            if *backlog_bytes > MAX_BACKLOG_BYTES {
                                return Err("the link to the host is lost and too much is waiting".into());
                            }
                        }
                        Err(_) => {}
                    },
                    _ if channel == Channel::Reliable => {
                        *backlog_bytes += body.len();
                        backlog.push(body.clone());
                        if *backlog_bytes > MAX_BACKLOG_BYTES {
                            return Err("the link to the host is lost and too much is waiting".into());
                        }
                    }
                    _ => {}
                },
            }
        }
        for id in slow {
            self.drop_player(id, "too slow");
        }
        Ok(())
    }

    /// Sends engine binary data (replication states): smaller than JSON. To a player whose link is lost it is dropped
    /// (states are sent again and again).
    pub fn send_raw(&mut self, to: u32, bytes: &[u8], channel: Channel) -> Result<(), String> {
        if self.closed || self.is_joining() {
            return Err("not connected".into());
        }
        if bytes.len() > MAX_MESSAGE {
            return Err(format!("{} bytes of engine data; at most {MAX_MESSAGE}", bytes.len()));
        }
        let link = match &self.side {
            Side::Host { players, .. } => players.get(&to).ok_or_else(|| format!("no player {to}"))?.link,
            Side::Client { server, state: ClientState::Joined, .. } if to == HOST => Some(*server),
            Side::Client { .. } => None,
        };
        let Some(link) = link else { return Ok(()) };
        let mut packet = Vec::with_capacity(bytes.len() + 1);
        packet.push(RAW);
        packet.extend_from_slice(bytes);
        self.transport.send(link, channel, &packet).map_err(|e| e.to_string())
    }

    /// Disconnects one client (host only); it hears `"kicked"`.
    pub fn kick(&mut self, player: u32) -> Result<(), String> {
        if !self.is_host() {
            return Err("only the host can kick".into());
        }
        if !self.peers().contains(&player) {
            return Err(format!("no player {player}"));
        }
        self.drop_player(player, "kicked");
        Ok(())
    }

    /// Host: removes a player, closes its link and reports `Leave` from the next poll.
    fn drop_player(&mut self, player: u32, reason: &str) {
        let Side::Host { players, .. } = &mut self.side else { return };
        if let Some(p) = players.remove(&player) {
            if let Some(link) = p.link {
                self.transport.disconnect(link, reason);
            }
            self.left.push((player, reason.to_string()));
        }
    }

    /// The player of a connection (host).
    fn player_of(&self, link: PeerId) -> Option<u32> {
        match &self.side {
            Side::Host { players, .. } => players.iter().find(|(_, p)| p.link == Some(link)).map(|(id, _)| *id),
            Side::Client { .. } => None,
        }
    }

    /// Everything that happened since the last call, in order.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out: Vec<Event> = self.left.drain(..).map(|(p, r)| Event::Leave(p, r)).collect();
        if self.closed {
            return out;
        }
        let mut events = Vec::new();
        self.transport.poll(&mut events);
        self.counted.clear();
        for e in events {
            if self.is_host() {
                self.host_event(e, &mut out);
            } else {
                self.client_event(e, &mut out);
            }
            if self.closed {
                return out;
            }
        }
        if self.is_host() {
            self.host_timers(&mut out);
        } else {
            self.client_timers(&mut out);
        }
        out
    }

    /// Counts a packet of a connection; true when it went over the flood limit.
    fn flooded(&mut self, link: PeerId, bytes: usize) -> bool {
        let c = self.counted.entry(link).or_default();
        c.0 += 1;
        c.1 += bytes;
        c.0 > MAX_QUEUED || c.1 > MAX_QUEUED_BYTES
    }

    fn host_event(&mut self, e: TransportEvent, out: &mut Vec<Event>) {
        match e {
            TransportEvent::Connected(link) => {
                if let Side::Host { pending, .. } = &mut self.side {
                    pending.insert(link, Instant::now());
                }
            }
            TransportEvent::Disconnected(link, reason) => {
                if let Side::Host { pending, .. } = &mut self.side {
                    pending.remove(&link);
                }
                let Some(player) = self.player_of(link) else { return };
                if reason == "timeout" {
                    // It may come back with its token: keep the number and the reliable messages for a while.
                    if let Side::Host { players, .. } = &mut self.side
                        && let Some(p) = players.get_mut(&player)
                    {
                        p.link = None;
                        p.lost_since = Some(Instant::now());
                    }
                } else {
                    if let Side::Host { players, .. } = &mut self.side {
                        players.remove(&player);
                    }
                    out.push(Event::Leave(player, reason));
                }
            }
            TransportEvent::Packet(link, channel, bytes) => {
                let Some(player) = self.player_of(link) else {
                    self.handshake(link, &bytes, out);
                    return;
                };
                if self.flooded(link, bytes.len()) {
                    self.drop_player(player, "flood");
                    out.extend(self.left.drain(..).map(|(p, r)| Event::Leave(p, r)));
                    return;
                }
                if bytes.first() == Some(&RAW) {
                    out.push(Event::Raw { from: player, bytes: bytes[1..].to_vec(), channel });
                    return;
                }
                match parse_message(&bytes) {
                    Some((name, data)) => out.push(Event::Message { from: player, name, data, channel }),
                    None => {
                        self.drop_player(player, "error: a message that is not one");
                        out.extend(self.left.drain(..).map(|(p, r)| Event::Leave(p, r)));
                    }
                }
            }
        }
    }

    fn host_timers(&mut self, out: &mut Vec<Event>) {
        let now = Instant::now();
        let Side::Host { pending, players, last_clock, .. } = &mut self.side else { return };
        // A connection that never says hello is dropped.
        let late: Vec<PeerId> = pending.iter().filter(|(_, t)| now.duration_since(**t) > HANDSHAKE).map(|(p, _)| *p).collect();
        for p in &late {
            pending.remove(p);
        }
        // A player gone longer than RECONNECT has left.
        let gone: Vec<u32> =
            players.iter().filter(|(_, p)| p.lost_since.is_some_and(|t| now.duration_since(t) > RECONNECT)).map(|(id, _)| *id).collect();
        for id in gone {
            players.remove(&id);
            out.push(Event::Leave(id, "timeout".into()));
        }
        // The clock.
        let clock_due = last_clock.is_none_or(|t| now.duration_since(t) >= CLOCK_EVERY);
        let links: Vec<PeerId> = if clock_due { players.values().filter_map(|p| p.link).collect() } else { Vec::new() };
        if clock_due {
            *last_clock = Some(now);
        }
        for p in late {
            self.transport.disconnect(p, "no hello");
        }
        let clock = encode(&json!({ "t": "clock", "tick": self.tick, "rate": self.tick_rate }));
        for link in links {
            let _ = self.transport.send(link, Channel::Sequenced, &clock);
        }
        let done: Vec<PeerId> =
            self.refused.iter().filter(|(_, t)| now.duration_since(*t) > Duration::from_secs(1)).map(|(p, _)| *p).collect();
        self.refused.retain(|(_, t)| now.duration_since(*t) <= Duration::from_secs(1));
        for p in done {
            self.transport.disconnect(p, "refused");
        }
    }

    /// The host's answer to a `hello` (a new player, or one coming back with its token).
    fn handshake(&mut self, link: PeerId, bytes: &[u8], out: &mut Vec<Event>) {
        let (tick, rate) = (self.tick, self.tick_rate);
        let Side::Host { game, password, max_players, pending, players, next_player, .. } = &mut self.side else { return };
        if pending.remove(&link).is_none() {
            return;
        }
        let hello: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
        let field = |k: &str| hello.get(k).and_then(Value::as_str);
        let resume = hello.get("resume").and_then(Value::as_u64);
        let peer_protocol = hello.get("v").and_then(Value::as_u64);
        let mut reply = json!({ "t": "refuse" });
        let refusal = if hello.get("t").and_then(Value::as_str) != Some("hello") || field("magic") != Some(MAGIC) {
            Some("not a Spark game".to_string())
        } else if peer_protocol != Some(u64::from(PROTOCOL)) {
            reply["diagnostic"] = json!({ "code": "protocol_mismatch", "expected": PROTOCOL, "received": peer_protocol });
            let v = peer_protocol.unwrap_or(0);
            Some(format!("network protocol {v}, the host speaks {PROTOCOL} (use the same Spark version)"))
        } else if field("game") != Some(game.as_str()) {
            Some(format!("this host runs the game '{game}', not '{}'", field("game").unwrap_or("")))
        } else if password.as_deref() != field("pw") {
            Some("wrong password".into())
        } else if let Some(t) = resume {
            (!players.values().any(|p| p.token == t && p.link.is_none())).then(|| "the session expired".to_string())
        } else if players.len() as u32 >= *max_players {
            Some(format!("the game is full ({max_players} players)"))
        } else {
            None
        };
        if let Some(reason) = refusal {
            reply["reason"] = json!(reason);
            let _ = self.transport.send(link, Channel::Reliable, &encode(&reply));
            // The refusal must arrive before the disconnect; the client closes when it reads it.
            self.refused.push((link, Instant::now()));
            return;
        }
        let (id, token, backlog, fresh) = match resume {
            Some(t) => {
                let Some((id, p)) = players.iter_mut().find(|(_, p)| p.token == t) else {
                    return;
                };
                p.link = Some(link);
                p.lost_since = None;
                p.backlog_bytes = 0;
                (*id, t, std::mem::take(&mut p.backlog), false)
            }
            None => {
                let id = *next_player;
                *next_player += 1;
                let t = token();
                players.insert(id, Player { link: Some(link), token: t, lost_since: None, backlog: Vec::new(), backlog_bytes: 0 });
                (id, t, Vec::new(), true)
            }
        };
        let welcome = json!({ "t": "welcome", "id": id, "token": token, "tick": tick, "rate": rate });
        let _ = self.transport.send(link, Channel::Reliable, &encode(&welcome));
        for b in backlog {
            let _ = self.transport.send(link, Channel::Reliable, &b);
        }
        if fresh {
            out.push(Event::Join(id));
        }
    }

    fn client_event(&mut self, e: TransportEvent, out: &mut Vec<Event>) {
        let Side::Client { server, hello, state, token, .. } = &mut self.side else { return };
        match e {
            TransportEvent::Connected(p) if p == *server => {
                if let ClientState::Joining { said_hello } | ClientState::Resuming { said_hello } = state
                    && !*said_hello
                {
                    *said_hello = true;
                    let mut h = hello.clone();
                    if let (ClientState::Resuming { .. }, Some(t)) = (*state, *token) {
                        h["resume"] = json!(t);
                    }
                    let _ = self.transport.send(p, Channel::Reliable, &encode(&h));
                }
            }
            TransportEvent::Disconnected(p, reason) if p == *server => match *state {
                ClientState::Joined if reason == "timeout" => self.lose_link(out),
                ClientState::Resuming { .. } => self.lose_link(out),
                ClientState::Joined => self.end(reason, out),
                ClientState::Joining { .. } => {
                    let reason = reason.strip_prefix("refused: ").map(|r| format!("the host refused: {r}")).unwrap_or(reason);
                    self.end(reason, out);
                }
            },
            TransportEvent::Packet(p, channel, bytes) if p == *server && bytes.first() == Some(&RAW) => {
                if matches!(state, ClientState::Joined) {
                    out.push(Event::Raw { from: HOST, bytes: bytes[1..].to_vec(), channel });
                }
            }
            TransportEvent::Packet(p, channel, bytes) if p == *server => {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                match v.get("t").and_then(Value::as_str) {
                    Some("welcome") => self.welcomed(&v, out),
                    Some("refuse") => {
                        let reason = v.get("reason").and_then(Value::as_str).unwrap_or("no reason");
                        let why =
                            if reason == "the session expired" { "timeout".to_string() } else { format!("the host refused: {reason}") };
                        self.end(why, out);
                    }
                    Some("clock") => {
                        let rtt = self.transport.stats(p).map(|s| s.rtt).unwrap_or_default();
                        if let (Some(tick), Some(rate)) = (v.get("tick").and_then(Value::as_f64), v.get("rate").and_then(Value::as_f64))
                            && let Side::Client { clock, .. } = &mut self.side
                        {
                            *clock = Some((tick + rtt.as_secs_f64() / 2.0 * rate, Instant::now(), rate));
                        }
                    }
                    Some("msg") if matches!(self.side, Side::Client { state: ClientState::Joined, .. }) => {
                        if self.flooded(p, bytes.len()) {
                            self.end("flood".into(), out);
                            return;
                        }
                        if let Some((name, data)) = parse_message(&bytes) {
                            out.push(Event::Message { from: HOST, name, data, channel });
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn welcomed(&mut self, v: &Value, out: &mut Vec<Event>) {
        let id = v.get("id").and_then(Value::as_u64).filter(|i| *i > u64::from(HOST));
        let Some(id) = id else {
            self.end("a welcome without an id".into(), out);
            return;
        };
        let Side::Client { server, state, token, lost_since, backlog, backlog_bytes, clock, .. } = &mut self.side else { return };
        let first = matches!(state, ClientState::Joining { .. });
        *state = ClientState::Joined;
        *token = v.get("token").and_then(Value::as_u64);
        *lost_since = None;
        if let (Some(tick), Some(rate)) = (v.get("tick").and_then(Value::as_f64), v.get("rate").and_then(Value::as_f64)) {
            *clock = Some((tick, Instant::now(), rate));
        }
        self.id = id as u32;
        let server = *server;
        *backlog_bytes = 0;
        for b in std::mem::take(backlog) {
            let _ = self.transport.send(server, Channel::Reliable, &b);
        }
        if first {
            out.push(Event::Join(HOST));
        }
    }

    /// The link to the host timed out: dial again until [`RECONNECT`] is over.
    fn lose_link(&mut self, out: &mut Vec<Event>) {
        let Side::Client { state, lost_since, dial, server, token, .. } = &mut self.side else { return };
        let since = *lost_since.get_or_insert_with(Instant::now);
        if since.elapsed() > RECONNECT || token.is_none() {
            self.end("timeout".into(), out);
            return;
        }
        let Some(dial) = dial else {
            self.end("timeout".into(), out);
            return;
        };
        match dial() {
            Ok((t, s)) => {
                self.transport = t;
                *server = s;
                *state = ClientState::Resuming { said_hello: false };
            }
            Err(_) => *state = ClientState::Resuming { said_hello: true },
        }
    }

    fn client_timers(&mut self, out: &mut Vec<Event>) {
        let Side::Client { state, started, lost_since, .. } = &self.side else { return };
        match state {
            ClientState::Joining { .. } if started.elapsed() > HANDSHAKE => {
                self.end("the host did not answer (is a Spark game hosting there?)".into(), out);
            }
            ClientState::Resuming { .. } if lost_since.is_some_and(|t| t.elapsed() > RECONNECT) => self.end("timeout".into(), out),
            _ => {}
        }
    }

    /// A client's session is over: `Leave(HOST, reason)`, and the connection is closed.
    fn end(&mut self, reason: String, out: &mut Vec<Event>) {
        out.push(Event::Leave(HOST, reason));
        self.close();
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
        if let Side::Host { players, .. } = &mut self.side {
            players.clear();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }
}

/// `(name, data)` of a `msg` packet.
fn parse_message(bytes: &[u8]) -> Option<(String, Value)> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let name = v.get("n")?.as_str().filter(|n| check_name(n).is_ok())?.to_string();
    (v.get("t")?.as_str()? == "msg").then(|| (name, v.get("d").cloned().unwrap_or(Value::Null)))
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
