//! Named messages between a host and its clients (ADR 0008).
//!
//! One game hosts ([`Net::host`]), others join ([`Net::join`]). Every message has a name and JSON data. Network threads
//! only read and write sockets; the game takes what arrived with [`Net::poll`] once per frame, so its handlers run on
//! the game thread, in arrival order.
//!
//! Wire format: frames of a big-endian `u32` length and a JSON object. The first frame of a client is `hello`, the host
//! answers `welcome` (with the client's peer id) or `refuse` (with a reason).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// Version of the wire protocol; both sides must have the same.
pub const PROTOCOL: u32 = 1;
const MAGIC: &str = "SPKNET";
/// Largest data of one message, in bytes of its JSON.
pub const MAX_MESSAGE: usize = 64 * 1024;
/// Largest frame on the wire (a message with its name and envelope).
const MAX_FRAME: usize = MAX_MESSAGE + 1024;
/// Longest message name.
pub const MAX_NAME: usize = 64;
/// A peer that has more than this many messages waiting for the game is disconnected (`"flood"`).
pub const MAX_QUEUED: usize = 256 * 8;
/// ... or more than this many bytes.
pub const MAX_QUEUED_BYTES: usize = 1 << 20;
/// Messages waiting to be written to one peer before it counts as not reading (it is disconnected: `"too slow"`).
const MAX_OUTBOX: usize = 4096;
/// Time a new connection has for its `hello`, and a join for the answer.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// Most players a host accepts.
pub const MAX_PLAYERS: u32 = 64;
/// Peer id of the host.
pub const HOST: u32 = 1;

/// What happened since the last [`Net::poll`].
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A client joined (host) / the connection to the host is ready (client: peer [`HOST`]).
    Join(u32),
    /// A peer left; the reason is `"closed"` (it closed the game), `"flood"`, `"too slow"` or the error.
    Leave(u32, String),
    Message {
        from: u32,
        name: String,
        data: Value,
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

struct Peer {
    outbox: Sender<Vec<u8>>,
    queued_out: Arc<AtomicUsize>,
    stream: TcpStream,
}

#[derive(Default)]
struct Shared {
    peers: BTreeMap<u32, Peer>,
    /// Messages and bytes of each peer that the game has not taken yet.
    waiting: BTreeMap<u32, (usize, usize)>,
    /// Why this side cut a peer off (`"kicked"`, `"too slow"`): its reader reports that instead of the socket error.
    cut: BTreeMap<u32, String>,
    next_id: u32,
}

/// A host or a client. Dropping it closes every connection.
pub struct Net {
    id: u32,
    is_host: bool,
    port: u16,
    shared: Arc<Mutex<Shared>>,
    events: Receiver<Event>,
    closed: Arc<AtomicBool>,
}

/// Validates a message name: 1 to 64 characters, letters, digits, `_`, `-`, `.`, `:`.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok =
        !name.is_empty() && name.len() <= MAX_NAME && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'));
    if ok { Ok(()) } else { Err(format!("message name '{name}': 1 to {MAX_NAME} letters, digits, '_', '-', '.' or ':'")) }
}

fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    w.write_all(&(body.len() as u32).to_be_bytes())?;
    w.write_all(body)?;
    w.flush()
}

fn read_frame(r: &mut impl Read) -> io::Result<Value> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of {len} bytes (at most {MAX_FRAME})")));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("not a message: {e}")))
}

fn encode(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap_or_default()
}

/// Starts the writer thread of a connection; returns its outbox.
fn start_writer(mut stream: TcpStream, queued: Arc<AtomicUsize>) -> Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let _ = std::thread::Builder::new().name("spark-net-write".into()).spawn(move || {
        while let Ok(frame) = rx.recv() {
            queued.fetch_sub(1, Ordering::SeqCst);
            if write_frame(&mut stream, &frame).is_err() {
                break;
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
    });
    tx
}

/// Reads messages of peer `id` until the connection ends, then reports `Leave`.
fn start_reader(mut stream: TcpStream, id: u32, shared: Arc<Mutex<Shared>>, events: Sender<Event>, closed: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("spark-net-read".into()).spawn(move || {
        let _ = stream.set_read_timeout(None);
        let reason = loop {
            let frame = match read_frame(&mut stream) {
                Ok(f) => f,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    break "closed".to_string();
                }
                Err(e) => break format!("error: {e}"),
            };
            match frame.get("t").and_then(Value::as_str) {
                Some("msg") => {
                    let Some(name) = frame.get("n").and_then(Value::as_str).filter(|n| check_name(n).is_ok()) else {
                        break "error: a message without a valid name".to_string();
                    };
                    let data = frame.get("d").cloned().unwrap_or(Value::Null);
                    let size = name.len() + data.to_string().len();
                    {
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        let w = s.waiting.entry(id).or_default();
                        w.0 += 1;
                        w.1 += size;
                        if w.0 > MAX_QUEUED || w.1 > MAX_QUEUED_BYTES {
                            break "flood".to_string();
                        }
                    }
                    if events.send(Event::Message { from: id, name: name.to_string(), data }).is_err() {
                        break "closed".to_string();
                    }
                }
                Some("bye") => break frame.get("reason").and_then(Value::as_str).unwrap_or("closed").to_string(),
                _ => break "error: unknown frame".to_string(),
            }
        };
        let (had, reason) = {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.waiting.remove(&id);
            let reason = s.cut.remove(&id).unwrap_or(reason);
            let had = s.peers.remove(&id).inspect(|p| {
                let _ = p.stream.shutdown(Shutdown::Both);
            });
            (had, reason)
        };
        if had.is_some() && !closed.load(Ordering::SeqCst) {
            let _ = events.send(Event::Leave(id, reason));
        }
    });
}

impl Net {
    /// Starts hosting. The host is peer [`HOST`]; clients get 2, 3, ...
    pub fn host(cfg: HostConfig) -> Result<Self, String> {
        if cfg.max_players == 0 || cfg.max_players > MAX_PLAYERS {
            return Err(format!("max_players must be 1 to {MAX_PLAYERS}, got {}", cfg.max_players));
        }
        let ip = if cfg.public { "0.0.0.0" } else { "127.0.0.1" };
        let listener = TcpListener::bind((ip, cfg.port)).map_err(|e| format!("cannot listen on port {}: {e}", cfg.port))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let shared = Arc::new(Mutex::new(Shared { next_id: HOST + 1, ..Default::default() }));
        let (tx, events) = mpsc::channel();
        let closed = Arc::new(AtomicBool::new(false));
        let (s2, c2) = (shared.clone(), closed.clone());
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        std::thread::Builder::new()
            .name("spark-net-listen".into())
            .spawn(move || {
                while !c2.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let (s3, tx3, c3, cfg3) = (s2.clone(), tx.clone(), c2.clone(), cfg.clone());
                            let _ = std::thread::Builder::new()
                                .name("spark-net-accept".into())
                                .spawn(move || accept(stream, &cfg3, s3, tx3, c3));
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                        Err(e) => {
                            log::warn!("net: accept failed: {e}");
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { id: HOST, is_host: true, port, shared, events, closed })
    }

    /// Joins the host at `addr` (`"192.168.1.5:7777"`). Blocks until the host answered (at most 5 s).
    pub fn join(addr: &str, game: &str, password: Option<&str>) -> Result<Self, String> {
        let target: SocketAddr = addr
            .to_socket_addrs()
            .map_err(|e| format!("'{addr}': {e} (expected host:port, e.g. \"192.168.1.5:7777\")"))?
            .next()
            .ok_or_else(|| format!("'{addr}' has no address"))?;
        let mut stream = TcpStream::connect_timeout(&target, HANDSHAKE).map_err(|e| format!("cannot reach {addr}: {e}"))?;
        let _ = stream.set_nodelay(true);
        stream.set_read_timeout(Some(HANDSHAKE)).map_err(|e| e.to_string())?;
        let hello = json!({ "t": "hello", "magic": MAGIC, "v": PROTOCOL, "game": game, "pw": password });
        write_frame(&mut stream, &encode(&hello)).map_err(|e| format!("{addr}: {e}"))?;
        let answer = read_frame(&mut stream).map_err(|e| format!("{addr} did not answer like a Spark host: {e}"))?;
        let id = match answer.get("t").and_then(Value::as_str) {
            Some("welcome") => {
                answer.get("id").and_then(Value::as_u64).filter(|i| *i > u64::from(HOST)).ok_or("a welcome without an id")? as u32
            }
            Some("refuse") => {
                return Err(format!("the host refused: {}", answer.get("reason").and_then(Value::as_str).unwrap_or("no reason")));
            }
            _ => return Err(format!("{addr} did not answer like a Spark host")),
        };
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, events) = mpsc::channel();
        let closed = Arc::new(AtomicBool::new(false));
        let queued = Arc::new(AtomicUsize::new(0));
        let write_half = stream.try_clone().map_err(|e| e.to_string())?;
        let outbox = start_writer(write_half, queued.clone());
        let keep = stream.try_clone().map_err(|e| e.to_string())?;
        shared.lock().unwrap_or_else(|e| e.into_inner()).peers.insert(HOST, Peer { outbox, queued_out: queued, stream: keep });
        let _ = tx.send(Event::Join(HOST));
        start_reader(stream, HOST, shared.clone(), tx, closed.clone());
        Ok(Self { id, is_host: false, port: target.port(), shared, events, closed })
    }

    /// This side's peer id ([`HOST`] for the host).
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn is_host(&self) -> bool {
        self.is_host
    }

    /// Port the host listens on (a client: the port of the host).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Connected peers (the host: its clients; a client: `[HOST]` while connected).
    pub fn peers(&self) -> Vec<u32> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).peers.keys().copied().collect()
    }

    /// Sends a message. Errors: a bad name, data over [`MAX_MESSAGE`], an unknown peer, a client sending to another
    /// client (clients talk to the host only).
    pub fn send(&self, to: Target, name: &str, data: &Value) -> Result<(), String> {
        check_name(name)?;
        let size = encode(data).len();
        if size > MAX_MESSAGE {
            return Err(format!("message '{name}' is {} KiB; at most {} KiB", size.div_ceil(1024), MAX_MESSAGE / 1024));
        }
        let body = encode(&json!({ "t": "msg", "n": name, "d": data }));
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let ids: Vec<u32> = match to {
            Target::All => s.peers.keys().copied().collect(),
            Target::Peer(p) if !self.is_host && p != HOST => {
                return Err(format!("a client sends to the host only (peer {HOST}), not to peer {p}; the host can pass it on"));
            }
            Target::Peer(p) if s.peers.contains_key(&p) => vec![p],
            Target::Peer(p) => return Err(format!("no peer {p} (peers: {:?})", s.peers.keys().collect::<Vec<_>>())),
        };
        let mut slow = Vec::new();
        for id in ids {
            let Some(p) = s.peers.get(&id) else { continue };
            if p.queued_out.load(Ordering::SeqCst) >= MAX_OUTBOX {
                slow.push(id);
                continue;
            }
            p.queued_out.fetch_add(1, Ordering::SeqCst);
            if p.outbox.send(body.clone()).is_err() {
                p.queued_out.fetch_sub(1, Ordering::SeqCst);
            }
        }
        for id in slow {
            // It does not read what it gets: closing it ends its reader, which reports the leave.
            log::warn!("net: peer {id} does not read its messages; disconnected");
            s.cut.insert(id, "too slow".into());
            if let Some(p) = s.peers.get(&id) {
                let _ = p.stream.shutdown(Shutdown::Both);
            }
        }
        Ok(())
    }

    /// Disconnects one client (host only).
    pub fn kick(&self, peer: u32) -> Result<(), String> {
        if !self.is_host {
            return Err("only the host can kick".into());
        }
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if !s.peers.contains_key(&peer) {
            return Err(format!("no peer {peer}"));
        }
        s.cut.insert(peer, "kicked".into());
        if let Some(p) = s.peers.get(&peer) {
            // A last frame tells the client why.
            let _ = p.outbox.send(encode(&json!({ "t": "bye", "reason": "kicked" })));
            p.queued_out.fetch_add(1, Ordering::SeqCst);
            let _ = p.stream.shutdown(Shutdown::Read);
        }
        Ok(())
    }

    /// Everything that happened since the last call, in order.
    pub fn poll(&self) -> Vec<Event> {
        let events: Vec<Event> = self.events.try_iter().collect();
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.waiting.clear();
        events
    }

    /// Closes every connection (also done on drop). Peers see `Leave(.., "closed")`.
    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        for (_, p) in std::mem::take(&mut s.peers) {
            let _ = p.outbox.send(encode(&json!({ "t": "bye" })));
            p.queued_out.fetch_add(1, Ordering::SeqCst);
            // The writer sends the bye, then shuts the socket down.
            drop(p.outbox);
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
}

impl std::fmt::Debug for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Net").field("id", &self.id).field("is_host", &self.is_host).field("port", &self.port).finish()
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.close();
    }
}

/// Handshake of one new connection on the host.
fn accept(mut stream: TcpStream, cfg: &HostConfig, shared: Arc<Mutex<Shared>>, events: Sender<Event>, closed: Arc<AtomicBool>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(HANDSHAKE));
    let refuse = |stream: &mut TcpStream, reason: &str| {
        let _ = write_frame(stream, &encode(&json!({ "t": "refuse", "reason": reason })));
        let _ = stream.shutdown(Shutdown::Both);
    };
    let Ok(hello) = read_frame(&mut stream) else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let field = |k: &str| hello.get(k).and_then(Value::as_str);
    if hello.get("t").and_then(Value::as_str) != Some("hello") || field("magic") != Some(MAGIC) {
        return refuse(&mut stream, "not a Spark game");
    }
    let version = hello.get("v").and_then(Value::as_u64).unwrap_or(0);
    if version != u64::from(PROTOCOL) {
        return refuse(&mut stream, &format!("network protocol {version}, the host speaks {PROTOCOL} (use the same Spark version)"));
    }
    if field("game") != Some(cfg.game.as_str()) {
        return refuse(&mut stream, &format!("this host runs the game '{}', not '{}'", cfg.game, field("game").unwrap_or("")));
    }
    if cfg.password.as_deref() != field("pw") {
        return refuse(&mut stream, "wrong password");
    }
    let id = {
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        if closed.load(Ordering::SeqCst) {
            drop(s);
            return refuse(&mut stream, "the host is closing");
        }
        if s.peers.len() as u32 >= cfg.max_players {
            drop(s);
            return refuse(&mut stream, &format!("the game is full ({} players)", cfg.max_players));
        }
        let (Ok(write_half), Ok(keep)) = (stream.try_clone(), stream.try_clone()) else { return };
        let id = s.next_id;
        s.next_id += 1;
        let queued = Arc::new(AtomicUsize::new(1));
        let outbox = start_writer(write_half, queued.clone());
        // The welcome is the first frame the writer sends.
        let _ = outbox.send(encode(&json!({ "t": "welcome", "id": id })));
        s.peers.insert(id, Peer { outbox, queued_out: queued, stream: keep });
        id
    };
    let _ = events.send(Event::Join(id));
    start_reader(stream, id, shared, events, closed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn host(max: u32) -> Net {
        Net::host(HostConfig { port: 0, max_players: max, public: false, game: "test".into(), password: None }).unwrap()
    }

    fn addr(n: &Net) -> String {
        format!("127.0.0.1:{}", n.port())
    }

    /// Polls until `f` finds what it wants among the events (at most 5 s).
    #[track_caller]
    fn until<T>(n: &Net, mut f: impl FnMut(&Event) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            for e in n.poll() {
                if let Some(t) = f(&e) {
                    return t;
                }
            }
            assert!(start.elapsed() < Duration::from_secs(5), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Polls until `n` events matched `f` (none of them is lost between two polls).
    #[track_caller]
    fn collect<T>(net: &Net, n: usize, mut f: impl FnMut(&Event) -> Option<T>) -> Vec<T> {
        let start = Instant::now();
        let mut out = Vec::new();
        while out.len() < n {
            out.extend(net.poll().iter().filter_map(&mut f));
            assert!(start.elapsed() < Duration::from_secs(5), "timed out with {} of {n}", out.len());
            std::thread::sleep(Duration::from_millis(2));
        }
        out
    }

    #[test]
    fn host_and_clients_talk_in_order() {
        let h = host(4);
        let a = Net::join(&addr(&h), "test", None).unwrap();
        let b = Net::join(&addr(&h), "test", None).unwrap();
        assert_eq!((a.id(), b.id()), (2, 3));
        assert_eq!(until(&a, |e| matches!(e, Event::Join(HOST)).then_some(())), ());
        let mut joined = collect(&h, 2, |e| if let Event::Join(p) = e { Some(*p) } else { None });
        joined.sort();
        assert_eq!(joined, vec![2, 3]);
        for i in 0..100 {
            a.send(Target::All, "move", &json!({ "i": i, "pos": [1.5, 2, 3] })).unwrap();
        }
        let got = collect(&h, 100, |e| match e {
            Event::Message { from: 2, name, data } if name == "move" => data["i"].as_i64(),
            _ => None,
        });
        assert_eq!(got, (0..100).collect::<Vec<_>>(), "in order, none lost");
        h.send(Target::All, "state", &json!("hi")).unwrap();
        assert_eq!(
            until(&b, |e| if let Event::Message { from, data, .. } = e { Some((*from, data.clone())) } else { None }),
            (HOST, json!("hi"))
        );
        h.send(Target::Peer(3), "only-b", &json!(1)).unwrap();
        assert!(a.send(Target::Peer(3), "x", &json!(1)).unwrap_err().contains("host only"));
        assert!(h.send(Target::Peer(9), "x", &json!(1)).unwrap_err().contains("no peer 9"));
        drop(b);
        assert_eq!(until(&h, |e| if let Event::Leave(p, r) = e { Some((*p, r.clone())) } else { None }), (3, "closed".to_string()));
        assert_eq!(h.peers(), vec![2]);
    }

    #[test]
    fn wrong_game_password_version_and_full_games_are_refused() {
        let h = Net::host(HostConfig { port: 0, max_players: 1, public: false, game: "test".into(), password: Some("pw".into()) }).unwrap();
        assert!(Net::join(&addr(&h), "other", Some("pw")).unwrap_err().contains("runs the game 'test'"));
        assert!(Net::join(&addr(&h), "test", None).unwrap_err().contains("wrong password"));
        let _a = Net::join(&addr(&h), "test", Some("pw")).unwrap();
        until(&h, |e| matches!(e, Event::Join(2)).then_some(()));
        assert!(Net::join(&addr(&h), "test", Some("pw")).unwrap_err().contains("full"));
        // Not a Spark host at all.
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = silent.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = silent.accept().unwrap();
            let _ = s.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        assert!(Net::join(&format!("127.0.0.1:{port}"), "test", None).unwrap_err().contains("Spark host"));
        t.join().unwrap();
        assert!(Net::host(HostConfig { port: 0, max_players: 0, public: false, game: "x".into(), password: None }).is_err());
    }

    #[test]
    fn bad_messages_are_errors_at_send() {
        let h = host(2);
        let a = Net::join(&addr(&h), "test", None).unwrap();
        assert!(a.send(Target::All, "bad name!", &json!(1)).is_err());
        assert!(a.send(Target::All, "", &json!(1)).is_err());
        let big = "x".repeat(MAX_MESSAGE + 10);
        assert!(a.send(Target::All, "big", &json!(big)).unwrap_err().contains("KiB"));
    }

    /// A client that sends without the host taking its messages is cut off; the host keeps running.
    #[test]
    fn a_flooding_client_is_disconnected() {
        let h = host(2);
        let a = Net::join(&addr(&h), "test", None).unwrap();
        until(&h, |e| matches!(e, Event::Join(2)).then_some(()));
        // The host does not poll: messages pile up.
        for i in 0..(MAX_QUEUED + 50) {
            if a.send(Target::All, "spam", &json!(i)).is_err() {
                break;
            }
        }
        let start = Instant::now();
        let reason = loop {
            // Take the events without clearing the counters (as a host that is stuck would).
            if let Some(r) = h.events.try_iter().find_map(|e| if let Event::Leave(2, r) = e { Some(r) } else { None }) {
                break r;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "never disconnected");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(reason, "flood");
        assert!(h.peers().is_empty());
    }

    #[test]
    fn a_kicked_client_hears_why() {
        let h = host(2);
        let a = Net::join(&addr(&h), "test", None).unwrap();
        until(&h, |e| matches!(e, Event::Join(2)).then_some(()));
        h.kick(2).unwrap();
        assert_eq!(until(&h, |e| if let Event::Leave(p, r) = e { Some((*p, r.clone())) } else { None }), (2, "kicked".to_string()));
        assert_eq!(until(&a, |e| if let Event::Leave(p, r) = e { Some((*p, r.clone())) } else { None }), (HOST, "kicked".to_string()));
        assert!(a.kick(1).is_err());
    }

    #[test]
    fn closing_the_host_tells_the_clients() {
        let h = host(2);
        let a = Net::join(&addr(&h), "test", None).unwrap();
        until(&a, |e| matches!(e, Event::Join(HOST)).then_some(()));
        h.close();
        assert_eq!(until(&a, |e| if let Event::Leave(p, r) = e { Some((*p, r.clone())) } else { None }), (HOST, "closed".to_string()));
        assert!(a.peers().is_empty());
        assert!(h.is_closed());
    }
}
