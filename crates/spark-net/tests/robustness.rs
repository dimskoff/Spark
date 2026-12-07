//! Frames from the network: any bytes give events or a refusal, never a panic, a hang or an allocation out of
//! proportion to the input. Deterministic (seeded); the coverage-guided version is `fuzz/fuzz_targets/net.rs`.
//!
//! Both sides are driven: a host reads a `hello` from an unverified connection and then messages and engine `Raw` data
//! from players; a client reads `welcome`, `refuse`, `clock` and `msg` from the host.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use spark_net::transport::{LinkConditioner, Loopback, LoopbackNet};
use spark_net::{Channel, Event, HostConfig, Net, Transport, TransportEvent};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn config() -> HostConfig {
    HostConfig { port: 0, max_players: 2, public: false, game: "test".into(), password: None }
}

const HELLO: &[u8] = br#"{"t":"hello","magic":"SPKNET","v":5,"game":"test"}"#;
const WELCOME: &[u8] = br#"{"t":"welcome","id":2,"token":7,"tick":10,"rate":60}"#;

/// A host, one connected endpoint, and the host's id on the loopback hub. The endpoint is not a player until it says
/// `hello`.
fn host_and_peer() -> (LoopbackNet, Net, Loopback, u32) {
    let link = LoopbackNet::new(LinkConditioner::default());
    let server = link.endpoint();
    let server_id = server.id();
    let peer = link.endpoint();
    link.connect_ids(server_id, peer.id());
    let host = Net::host_on(Box::new(server), config(), 0).unwrap();
    (link, host, peer, server_id)
}

fn join(host: &mut Net, peer: &mut Loopback, server: u32) {
    peer.send(server, Channel::Reliable, HELLO).unwrap();
    host.poll();
}

fn messages(events: &[Event]) -> Vec<(String, serde_json::Value)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Message { name, data, .. } => Some((name.clone(), data.clone())),
            _ => None,
        })
        .collect()
}

fn leave(events: &[Event], who: u32) -> Option<String> {
    events.iter().find_map(|e| match e {
        Event::Leave(p, why) if *p == who => Some(why.clone()),
        _ => None,
    })
}

/// The packet a peer received, as JSON (the host's `welcome` / `refuse`).
fn reply(peer: &mut Loopback) -> Option<serde_json::Value> {
    let mut events = Vec::new();
    peer.poll(&mut events);
    events.into_iter().find_map(|e| match e {
        TransportEvent::Packet(_, _, bytes) => serde_json::from_slice(&bytes).ok(),
        _ => None,
    })
}

#[test]
fn a_host_reads_messages_and_engine_data() {
    let (_link, mut host, mut peer, server) = host_and_peer();
    host.poll();
    join(&mut host, &mut peer, server);
    let player = *host.peers().first().expect("the hello made a player");

    peer.send(server, Channel::Unreliable, br#"{"t":"msg","n":"move","d":{"x":1.5}}"#).unwrap();
    let events = host.poll();
    assert_eq!(messages(&events), [("move".to_string(), serde_json::json!({ "x": 1.5 }))]);

    peer.send(server, Channel::Sequenced, b"\xB5engine bytes").unwrap();
    let events = host.poll();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Raw { from, bytes, channel: Channel::Sequenced } if *from == player && bytes == b"engine bytes")),
        "{events:?}"
    );

    // Neither JSON nor one of ours: the player is dropped with the reason, not accepted.
    peer.send(server, Channel::Reliable, b"not json at all").unwrap();
    let events = host.poll();
    assert_eq!(leave(&events, player).as_deref(), Some("error: a message that is not one"), "{events:?}");
    assert!(host.peers().is_empty());
}

#[test]
fn a_message_name_is_validated() {
    for name in ["bad name", "", "x".repeat(65).as_str()] {
        let (_link, mut host, mut peer, server) = host_and_peer();
        host.poll();
        join(&mut host, &mut peer, server);
        let player = *host.peers().first().unwrap();
        let frame = serde_json::json!({ "t": "msg", "n": name, "d": 1 });
        peer.send(server, Channel::Reliable, &serde_json::to_vec(&frame).unwrap()).unwrap();
        let events = host.poll();
        assert_eq!(leave(&events, player).as_deref(), Some("error: a message that is not one"), "name {name:?}");
        assert!(messages(&events).is_empty());
    }
}

#[test]
fn an_unverified_connection_is_only_a_hello() {
    let (link, mut host, _peer, server) = host_and_peer();
    host.poll();
    let junk: &[&[u8]] = &[
        b"",
        b"{",
        b"[]",
        b"null",
        b"{\"t\":\"hello\"}",
        b"{\"t\":\"hello\",\"magic\":\"SPKNET\",\"v\":4,\"game\":\"test\"}",
        b"{\"t\":\"hello\",\"magic\":\"SPKNET\",\"v\":5,\"game\":\"other\"}",
        b"{\"t\":5,\"magic\":true,\"v\":\"5\",\"game\":[]}",
        b"\xB5engine data before the hello",
        &[0xFF; 4096],
    ];
    for frame in junk {
        // A fresh connection, so every frame is parsed as a `hello` (a used one is no longer pending).
        let mut other = link.endpoint();
        link.connect_ids(server, other.id());
        host.poll();
        other.send(server, Channel::Reliable, frame).unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| host.poll())).is_ok(), "panicked on {frame:?}");
        assert!(host.peers().is_empty(), "{frame:?} was accepted as a player");
    }
    // A refused hello says why, with a machine-readable diagnostic.
    let mut other = link.endpoint();
    link.connect_ids(server, other.id());
    host.poll();
    other.send(server, Channel::Reliable, br#"{"t":"hello","magic":"SPKNET","v":4,"game":"test"}"#).unwrap();
    host.poll();
    let answer = reply(&mut other).expect("a refusal");
    assert_eq!(answer["t"], "refuse");
    assert!(answer["reason"].as_str().unwrap().contains("protocol 4"), "{answer}");
    assert_eq!(answer["diagnostic"]["code"], "protocol_mismatch");
}

#[test]
fn too_many_or_too_big_packets_drop_the_player() {
    // More packets than MAX_QUEUED in one poll.
    let (_link, mut host, mut peer, server) = host_and_peer();
    host.poll();
    join(&mut host, &mut peer, server);
    let player = *host.peers().first().unwrap();
    let frame = br#"{"t":"msg","n":"x","d":0}"#;
    for _ in 0..=spark_net::MAX_QUEUED {
        peer.send(server, Channel::Unreliable, frame).unwrap();
    }
    let events = host.poll();
    assert_eq!(leave(&events, player).as_deref(), Some("flood"), "the packet limit");

    // More bytes than MAX_QUEUED_BYTES in one poll: 17 * 64 KiB.
    let (_link, mut host, mut peer, server) = host_and_peer();
    host.poll();
    join(&mut host, &mut peer, server);
    let player = *host.peers().first().unwrap();
    let mut big = br#"{"t":"msg","n":"x","d":""#.to_vec();
    big.resize(64 * 1024, b'x');
    big.extend_from_slice(br#""}"#);
    for _ in 0..(spark_net::MAX_QUEUED_BYTES / big.len()) + 1 {
        peer.send(server, Channel::Unreliable, &big).unwrap();
    }
    let events = host.poll();
    assert_eq!(leave(&events, player).as_deref(), Some("flood"), "the byte limit");
}

#[test]
fn a_client_reads_the_hosts_frames() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let mut server = link.endpoint();
    let server_id = server.id();
    let client = link.endpoint();
    let client_id = client.id();
    link.connect_ids(server_id, client_id);
    let mut client = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    client.poll(); // `Connected`: says hello
    assert!(client.is_joining());

    // Before the welcome, unrelated frames are ignored and nothing panics.
    for frame in [&b"garbage"[..], b"{\"t\":\"msg\",\"n\":\"early\",\"d\":1}", b"{\"t\":\"clock\",\"tick\":5,\"rate\":60}"] {
        server.send(client_id, Channel::Reliable, frame).unwrap();
        let events = catch_unwind(AssertUnwindSafe(|| client.poll())).unwrap_or_else(|_| panic!("panicked on {frame:?}"));
        assert!(client.is_joining(), "{frame:?} ended the session");
        assert!(messages(&events).is_empty(), "{frame:?} was delivered before the welcome");
    }

    // A welcome without a usable id ends the session instead of accepting it.
    server.send(client_id, Channel::Reliable, br#"{"t":"welcome","id":0}"#).unwrap();
    let events = client.poll();
    assert_eq!(leave(&events, spark_net::HOST).as_deref(), Some("a welcome without an id"));
    assert!(client.is_closed());

    // A real welcome, then a clock and a message.
    let link = LoopbackNet::new(LinkConditioner::default());
    let mut server = link.endpoint();
    let server_id = server.id();
    let client = link.endpoint();
    let client_id = client.id();
    link.connect_ids(server_id, client_id);
    let mut client = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    client.poll();
    server.send(client_id, Channel::Reliable, WELCOME).unwrap();
    let events = client.poll();
    assert!(events.contains(&Event::Join(spark_net::HOST)), "{events:?}");
    assert_eq!(client.id(), 2);
    assert!(client.tick() >= 10.0);
    server.send(client_id, Channel::Sequenced, br#"{"t":"clock","tick":100,"rate":30}"#).unwrap();
    client.poll();
    assert!(client.tick() >= 100.0);
    server.send(client_id, Channel::Reliable, br#"{"t":"msg","n":"state","d":[1,2]}"#).unwrap();
    let events = client.poll();
    assert_eq!(messages(&events), [("state".to_string(), serde_json::json!([1, 2]))]);
}

#[test]
fn a_refusal_ends_the_client_with_the_hosts_reason() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let mut server = link.endpoint();
    let server_id = server.id();
    let client = link.endpoint();
    let client_id = client.id();
    link.connect_ids(server_id, client_id);
    let mut client = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    client.poll();
    server.send(client_id, Channel::Reliable, br#"{"t":"refuse","reason":"wrong password"}"#).unwrap();
    let events = client.poll();
    assert_eq!(leave(&events, spark_net::HOST).as_deref(), Some("the host refused: wrong password"));
    assert!(client.is_closed());
}

/// The same frames as `fuzz/fuzz_targets/net.rs`, on one input.
fn drive_host(data: &[u8]) {
    let link = LoopbackNet::new(LinkConditioner::default());
    let server = link.endpoint();
    let server_id = server.id();
    let mut player = link.endpoint();
    let mut stranger = link.endpoint();
    link.connect_ids(server_id, player.id());
    link.connect_ids(server_id, stranger.id());
    let mut host = Net::host_on(Box::new(server), config(), 0).unwrap();
    host.poll();
    let _ = player.send(server_id, Channel::Reliable, HELLO);
    host.poll();
    let _ = player.send(server_id, Channel::Unreliable, data);
    host.poll();
    let _ = stranger.send(server_id, Channel::Reliable, data);
    host.poll();
}

fn drive_client(data: &[u8]) {
    let link = LoopbackNet::new(LinkConditioner::default());
    let mut server = link.endpoint();
    let server_id = server.id();
    let client = link.endpoint();
    let client_id = client.id();
    link.connect_ids(server_id, client_id);
    let mut client = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    client.poll();
    let _ = server.send(client_id, Channel::Reliable, data);
    client.poll();
    let _ = server.send(client_id, Channel::Reliable, WELCOME);
    client.poll();
    let _ = server.send(client_id, Channel::Reliable, data);
    client.poll();
}

const FRAMES: &[&[u8]] = &[
    br#"{"t":"msg","n":"move","d":{"x":1}}"#,
    br#"{"t":"msg","n":"","d":null}"#,
    br#"{"t":"hello","magic":"SPKNET","v":5,"game":"test","resume":7}"#,
    br#"{"t":"welcome","id":2,"token":3,"tick":0,"rate":60}"#,
    br#"{"t":"refuse","reason":"full"}"#,
    br#"{"t":"clock","tick":-1,"rate":0}"#,
    b"\xB5\x00\x01raw",
    b"{}",
    b"",
];

fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..1 + rng.below(4) {
        if v.is_empty() {
            v.push(rng.next() as u8);
        }
        match rng.below(6) {
            0 => {
                let i = rng.below(v.len());
                v[i] ^= 1 << rng.below(8);
            }
            1 => {
                let i = rng.below(v.len());
                v[i] = rng.next() as u8;
            }
            2 => {
                let i = rng.below(v.len() + 1);
                v.insert(i, rng.next() as u8);
            }
            3 => {
                let i = rng.below(v.len());
                let n = (1 + rng.below(16)).min(v.len() - i);
                v.drain(i..i + n);
            }
            4 => v.truncate(rng.below(v.len() + 1)),
            _ => {
                // splice a piece of another frame
                let other = FRAMES[rng.below(FRAMES.len())];
                let from = rng.below(other.len().max(1));
                let n = (1 + rng.below(24)).min(other.len().saturating_sub(from));
                let at = rng.below(v.len() + 1);
                v.splice(at..at, other[from..from + n].iter().copied());
            }
        }
    }
    v
}

#[test]
fn mutated_frames_never_panic() {
    let started = Instant::now();
    let mut rng = Rng(0x4E_0001);
    let mut panics = Vec::new();
    let iterations = 2000;
    for it in 0..iterations {
        let base = FRAMES[rng.below(FRAMES.len())];
        let input = mutate(&mut rng, base);
        if catch_unwind(AssertUnwindSafe(|| {
            drive_host(&input);
            drive_client(&input);
        }))
        .is_err()
        {
            panics.push((it, input));
        }
    }
    println!("net frames: {iterations} mutants, {} panics, {:?}", panics.len(), started.elapsed());
    assert!(panics.is_empty(), "panics at iterations {:?}", panics.iter().map(|(i, _)| *i).collect::<Vec<_>>());
    assert!(started.elapsed() < Duration::from_secs(120), "too slow ({:?})", started.elapsed());
}
