//! Session and messages on UDP and on the loopback transport with a bad link.

use super::*;
use crate::transport::LoopbackNet;

fn cfg(max: u32, password: Option<&str>) -> HostConfig {
    HostConfig { port: 0, max_players: max, public: false, game: "test".into(), password: password.map(str::to_string) }
}

fn host(max: u32) -> Net {
    Net::host(cfg(max, None)).unwrap()
}

fn addr(n: &Net) -> String {
    format!("127.0.0.1:{}", n.port())
}

/// Polls every side until `done` saw what it wants; returns the events of each side (at most 10 s).
#[track_caller]
fn run(nets: &mut [&mut Net], mut done: impl FnMut(&[Vec<Event>]) -> bool) -> Vec<Vec<Event>> {
    let start = Instant::now();
    let mut seen: Vec<Vec<Event>> = vec![Vec::new(); nets.len()];
    loop {
        for (i, n) in nets.iter_mut().enumerate() {
            seen[i].extend(n.poll());
        }
        if done(&seen) {
            return seen;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out: {seen:?}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn messages(events: &[Event], name: &str) -> Vec<Value> {
    events
        .iter()
        .filter_map(|e| if let Event::Message { name: n, data, .. } = e { (n == name).then(|| data.clone()) } else { None })
        .collect()
}

fn left(events: &[Event], peer: u32) -> Option<String> {
    events.iter().find_map(|e| if let Event::Leave(p, r) = e { (*p == peer).then(|| r.clone()) } else { None })
}

#[test]
fn host_and_clients_talk_in_order() {
    let mut h = host(4);
    let mut a = Net::join(&addr(&h), "test", None).unwrap();
    let mut b = Net::join(&addr(&h), "test", None).unwrap();
    assert!(a.is_joining());
    let seen = run(&mut [&mut h, &mut a, &mut b], |s| {
        s[0].iter().filter(|e| matches!(e, Event::Join(_))).count() == 2
            && s[1].contains(&Event::Join(HOST))
            && s[2].contains(&Event::Join(HOST))
    });
    let mut joined: Vec<u32> = seen[0].iter().filter_map(|e| if let Event::Join(p) = e { Some(*p) } else { None }).collect();
    joined.sort();
    assert_eq!(joined, vec![2, 3]);
    let mut ids = [a.id(), b.id()];
    ids.sort();
    assert_eq!(ids, [2, 3]);
    let a_id = a.id();
    for i in 0..100 {
        a.send(Target::All, "move", &json!({ "i": i, "pos": [1.5, 2, 3] }), Channel::Reliable).unwrap();
    }
    let seen = run(&mut [&mut h, &mut a], |s| messages(&s[0], "move").len() == 100);
    let got: Vec<i64> = messages(&seen[0], "move").iter().map(|d| d["i"].as_i64().unwrap()).collect();
    assert_eq!(got, (0..100).collect::<Vec<_>>(), "in order, none lost");
    assert!(seen[0].iter().all(|e| !matches!(e, Event::Message { from, .. } if *from != a_id)));
    h.send(Target::All, "state", &json!("hi"), Channel::Unreliable).unwrap();
    let seen = run(&mut [&mut h, &mut b], |s| !messages(&s[1], "state").is_empty());
    assert!(seen[1].iter().any(|e| matches!(e, Event::Message { from: HOST, channel: Channel::Unreliable, .. })));
    assert!(a.send(Target::Peer(b.id()), "x", &json!(1), Channel::Reliable).unwrap_err().contains("host only"));
    assert!(h.send(Target::Peer(9), "x", &json!(1), Channel::Reliable).unwrap_err().contains("no player 9"));
    let b_id = b.id();
    drop(b);
    let seen = run(&mut [&mut h], |s| left(&s[0], b_id).is_some());
    assert_eq!(left(&seen[0], b_id).as_deref(), Some("closed"));
    assert_eq!(h.peers(), vec![a_id]);
    assert!(h.stats(a_id).is_some_and(|s| s.rtt > Duration::ZERO));
}

#[test]
fn wrong_game_password_and_full_games_are_refused() {
    let mut h = Net::host(cfg(1, Some("pw"))).unwrap();
    for (game, pw, part) in [("other", Some("pw"), "runs the game 'test'"), ("test", None, "wrong password")] {
        let mut c = Net::join(&addr(&h), game, pw).unwrap();
        let seen = run(&mut [&mut h, &mut c], |s| left(&s[1], HOST).is_some());
        let why = left(&seen[1], HOST).unwrap();
        assert!(why.contains(part), "{why}");
        assert!(c.is_closed() && !c.is_joining());
    }
    let mut a = Net::join(&addr(&h), "test", Some("pw")).unwrap();
    run(&mut [&mut h, &mut a], |s| s[1].contains(&Event::Join(HOST)));
    let mut b = Net::join(&addr(&h), "test", Some("pw")).unwrap();
    let seen = run(&mut [&mut h, &mut a, &mut b], |s| left(&s[2], HOST).is_some());
    assert!(left(&seen[2], HOST).unwrap().contains("full"));
    assert!(Net::host(cfg(0, None)).is_err());
}

#[test]
fn mismatched_protocol_is_refused_with_versions() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let (server, mut client) = (link.endpoint(), link.endpoint());
    let server_id = server.id();
    link.connect(&server, &client);
    let mut host = Net::host_on(Box::new(server), cfg(2, None), 0).unwrap();
    host.poll();
    let old = PROTOCOL - 1;
    let hello = json!({ "t": "hello", "magic": MAGIC, "v": old, "game": "test" });
    client.send(server_id, Channel::Reliable, &encode(&hello)).unwrap();
    assert!(host.poll().is_empty());
    let mut events = Vec::new();
    client.poll(&mut events);
    let reply = events
        .into_iter()
        .find_map(|event| match event {
            TransportEvent::Packet(_, Channel::Reliable, bytes) => serde_json::from_slice::<Value>(&bytes).ok(),
            _ => None,
        })
        .unwrap();
    assert_eq!(reply["t"], "refuse");
    assert_eq!(reply["diagnostic"], json!({ "code": "protocol_mismatch", "expected": PROTOCOL, "received": old }));
    assert!(host.peers().is_empty());
}

#[test]
fn a_silent_address_times_out() {
    let free = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let mut c = Net::join(&format!("127.0.0.1:{port}"), "test", None).unwrap();
    let start = Instant::now();
    let seen = run(&mut [&mut c], |s| left(&s[0], HOST).is_some());
    assert!(start.elapsed() >= Duration::from_secs(4));
    assert!(left(&seen[0], HOST).unwrap().contains("did not answer"), "{seen:?}");
}

#[test]
fn bad_messages_are_errors_at_send() {
    let mut h = host(2);
    let mut a = Net::join(&addr(&h), "test", None).unwrap();
    run(&mut [&mut h, &mut a], |s| s[1].contains(&Event::Join(HOST)));
    assert!(a.send(Target::All, "bad name!", &json!(1), Channel::Reliable).is_err());
    assert!(a.send(Target::All, "", &json!(1), Channel::Reliable).is_err());
    let big = "x".repeat(MAX_MESSAGE + 10);
    assert!(a.send(Target::All, "big", &json!(big), Channel::Reliable).unwrap_err().contains("KiB"));
    // The largest allowed message arrives whole (fragmented on the wire).
    let max = "y".repeat(MAX_MESSAGE - 10);
    a.send(Target::All, "max", &json!(max), Channel::Reliable).unwrap();
    let seen = run(&mut [&mut h, &mut a], |s| !messages(&s[0], "max").is_empty());
    assert_eq!(messages(&seen[0], "max")[0], json!(max));
}

/// A client that sends more in one frame than the limits allow is cut off; the host keeps running. On loopback, which
/// keeps everything (over UDP the system drops what does not fit its buffer before the game sees it).
#[test]
fn a_flooding_client_is_disconnected() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let (server, client) = (link.endpoint(), link.endpoint());
    let server_id = server.id();
    link.connect(&server, &client);
    let mut h = Net::host_on(Box::new(server), cfg(2, None), 0).unwrap();
    let mut a = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    run(&mut [&mut h, &mut a], |s| s[1].contains(&Event::Join(server_id)));
    let id = a.id();
    for i in 0..(MAX_QUEUED + 50) {
        a.send(Target::All, "spam", &json!(i), Channel::Unreliable).unwrap();
    }
    let seen = run(&mut [&mut h], |s| left(&s[0], id).is_some());
    assert_eq!(left(&seen[0], id).as_deref(), Some("flood"));
    assert!(h.peers().is_empty());
}

#[test]
fn a_kicked_client_hears_why_and_closing_the_host_tells_everybody() {
    let mut h = host(2);
    let mut a = Net::join(&addr(&h), "test", None).unwrap();
    let mut b = Net::join(&addr(&h), "test", None).unwrap();
    run(&mut [&mut h, &mut a, &mut b], |s| s[1].contains(&Event::Join(HOST)) && s[2].contains(&Event::Join(HOST)));
    let a_id = a.id();
    h.kick(a_id).unwrap();
    let seen = run(&mut [&mut h, &mut a], |s| left(&s[0], a_id).is_some() && left(&s[1], HOST).is_some());
    assert_eq!(left(&seen[0], a_id).as_deref(), Some("kicked"));
    assert_eq!(left(&seen[1], HOST).as_deref(), Some("kicked"));
    assert!(a.kick(1).is_err());
    h.close();
    let seen = run(&mut [&mut b], |s| left(&s[0], HOST).is_some());
    assert_eq!(left(&seen[0], HOST).as_deref(), Some("closed"));
    assert!(h.is_closed() && b.peers().is_empty());
}

/// The same session on the loopback transport with 20 % loss and jitter: reliable messages all arrive in order,
/// the sequenced channel never goes backwards. No sockets involved: what the replication layer will be tested on.
#[test]
fn a_lossy_loopback_link_keeps_the_reliable_channel_whole() {
    let link = LoopbackNet::new(LinkConditioner {
        latency: Duration::from_millis(5),
        jitter: Duration::from_millis(10),
        loss: 0.2,
        duplicate: 0.05,
        seed: 9,
    });
    let (server, client) = (link.endpoint(), link.endpoint());
    let server_id = server.id();
    link.connect(&server, &client);
    let mut h = Net::host_on(Box::new(server), cfg(2, None), 0).unwrap();
    let mut c = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    run(&mut [&mut h, &mut c], |s| s[1].contains(&Event::Join(server_id)));
    for i in 0..300 {
        c.send(Target::Peer(server_id), "r", &json!(i), Channel::Reliable).unwrap();
        c.send(Target::Peer(server_id), "s", &json!(i), Channel::Sequenced).unwrap();
    }
    let seen = run(&mut [&mut h, &mut c], |s| messages(&s[0], "r").len() == 300);
    let r: Vec<i64> = messages(&seen[0], "r").iter().map(|v| v.as_i64().unwrap()).collect();
    assert_eq!(r, (0..300).collect::<Vec<_>>());
    let s: Vec<i64> = messages(&seen[0], "s").iter().map(|v| v.as_i64().unwrap()).collect();
    assert!(s.windows(2).all(|w| w[0] < w[1]) && s.len() < 300, "{} sequenced", s.len());
}

/// Everything the endpoint has for the game right now.
fn drain(t: &mut crate::transport::Loopback) -> Vec<TransportEvent> {
    let mut out = Vec::new();
    t.poll(&mut out);
    out
}

/// The virtual clock: with `pause_clock` a packet is due exactly when the latency of the link has passed, on every
/// channel alike, however little real time the test takes. This is what lets a prediction scenario count frames
/// (100 ms = 6 frames at 60 Hz) instead of hoping that the test is slow enough.
#[test]
fn the_paused_clock_delivers_a_packet_when_its_latency_passed() {
    let link = LoopbackNet::new(LinkConditioner { latency: Duration::from_millis(100), ..Default::default() });
    let (mut a, mut b) = (link.endpoint(), link.endpoint());
    link.connect(&a, &b);
    link.pause_clock();
    let bid = b.id();
    drain(&mut b); // the Connected event of the connect
    for c in Channel::ALL {
        a.send(bid, c, c.name().as_bytes()).unwrap();
    }
    link.advance(Duration::from_millis(99));
    assert_eq!(drain(&mut b), vec![], "nothing arrives before the 100 ms of the link are up");
    link.advance(Duration::from_millis(2));
    let arrived: Vec<(Channel, Vec<u8>)> = drain(&mut b)
        .into_iter()
        .map(|e| match e {
            TransportEvent::Packet(_, channel, bytes) => (channel, bytes),
            other => panic!("{other:?}"),
        })
        .collect();
    let want: Vec<(Channel, Vec<u8>)> = Channel::ALL.iter().map(|c| (*c, c.name().as_bytes().to_vec())).collect();
    assert_eq!(arrived, want, "reliable and unreliable wait for the same clock");
}

/// Without `pause_clock` the link keeps real time: no virtual step, the packet arrives once the 5 ms really passed.
#[test]
fn without_a_paused_clock_the_link_runs_on_real_time() {
    let link = LoopbackNet::new(LinkConditioner { latency: Duration::from_millis(5), ..Default::default() });
    let (mut a, mut b) = (link.endpoint(), link.endpoint());
    link.connect(&a, &b);
    let (aid, bid) = (a.id(), b.id());
    drain(&mut b);
    a.send(bid, Channel::Reliable, b"late").unwrap();
    assert_eq!(drain(&mut b), vec![], "not before the 5 ms passed");
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(drain(&mut b), vec![TransportEvent::Packet(aid, Channel::Reliable, b"late".to_vec())]);
}

/// A seed that matches an endpoint's id used to leave that endpoint's generator at the zero state, where every roll is
/// 0.0: it lost every unreliable packet (`0.0 < loss`), while reliable traffic kept working. Both sides of the
/// collision: `seed: 1` is the first endpoint, `seed: 2` the second.
#[test]
fn a_seed_matching_an_endpoint_still_loses_only_some_packets() {
    for (seed, from_second) in [(1u64, false), (2u64, true)] {
        let link = LoopbackNet::new(LinkConditioner { loss: 0.05, seed, ..Default::default() });
        let (mut a, mut b) = (link.endpoint(), link.endpoint());
        link.connect(&a, &b);
        let (aid, bid) = (a.id(), b.id());
        let (sender, receiver, to) = if from_second { (&mut b, &mut a, aid) } else { (&mut a, &mut b, bid) };
        assert_eq!(u64::from(sender.id()), seed, "the endpoint whose id equals the seed");
        drain(receiver);
        for i in 0..200u8 {
            sender.send(to, Channel::Unreliable, &[i]).unwrap();
        }
        let got = drain(receiver).into_iter().filter(|e| matches!(e, TransportEvent::Packet(..))).count();
        assert!(got >= 150, "{got} of 200 unreliable packets arrived with seed {seed}: the generator is stuck at zero");
        assert!(got < 200, "{got} of 200 arrived with 5 % loss and seed {seed}: some must be lost");
    }
}

/// A client whose link dies comes back with the same number; reliable messages sent meanwhile (both ways) arrive, and
/// the host reports neither a leave nor a new join.
#[test]
fn a_lost_link_reconnects_with_the_same_player_number() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let (server, client) = (link.endpoint(), link.endpoint());
    let (server_id, first_client) = (server.id(), client.id());
    link.connect(&server, &client);
    let mut h = Net::host_on(Box::new(server), cfg(2, None), 0).unwrap();
    let again = link.clone();
    let dial: Dial = Box::new(move || {
        let e = again.endpoint();
        again.connect_ids(e.id(), server_id);
        Ok((Box::new(e) as Box<dyn Transport>, server_id))
    });
    let mut c = Net::join_on(Box::new(client), server_id, "test", None, 0, Some(dial));
    run(&mut [&mut h, &mut c], |s| s[1].contains(&Event::Join(server_id)));
    let id = c.id();
    h.set_tick(600, 60.0);
    link.cut(server_id, first_client, "timeout");
    // The host does not know yet whether it comes back: the player stays, messages wait.
    let seen = run(&mut [&mut h], |_| true);
    assert!(seen[0].is_empty(), "{seen:?}");
    assert_eq!(h.peers(), vec![id]);
    for i in 0..3 {
        h.send(Target::Peer(id), "while_lost", &json!(i), Channel::Reliable).unwrap();
    }
    c.send(Target::All, "from_client", &json!("x"), Channel::Reliable).unwrap();
    let seen = run(&mut [&mut h, &mut c], |s| messages(&s[1], "while_lost").len() == 3 && !messages(&s[0], "from_client").is_empty());
    assert_eq!(messages(&seen[1], "while_lost"), vec![json!(0), json!(1), json!(2)]);
    assert!(!seen[0].iter().any(|e| matches!(e, Event::Join(_) | Event::Leave(..))), "{:?}", seen[0]);
    assert!(!seen[1].iter().any(|e| matches!(e, Event::Join(_) | Event::Leave(..))), "{:?}", seen[1]);
    assert_eq!(c.id(), id);
    assert!(!c.is_reconnecting());
    // The clock came with the welcome: about 600 ticks.
    assert!((c.tick() - 600.0).abs() < 30.0, "{}", c.tick());
}

/// Without a way to dial again, a lost link ends the session on both sides (the host after RECONNECT).
#[test]
fn a_link_that_stays_lost_ends_the_session() {
    let link = LoopbackNet::new(LinkConditioner::default());
    let (server, client) = (link.endpoint(), link.endpoint());
    let (server_id, client_id) = (server.id(), client.id());
    link.connect(&server, &client);
    let mut h = Net::host_on(Box::new(server), cfg(2, None), 0).unwrap();
    let mut c = Net::join_on(Box::new(client), server_id, "test", None, 0, None);
    run(&mut [&mut h, &mut c], |s| s[1].contains(&Event::Join(server_id)));
    let id = c.id();
    link.cut(server_id, client_id, "timeout");
    let seen = run(&mut [&mut c], |s| left(&s[0], server_id).is_some() || left(&s[0], HOST).is_some());
    assert!(seen[0].iter().any(|e| matches!(e, Event::Leave(_, r) if r == "timeout")), "{seen:?}");
    let start = Instant::now();
    let seen = run(&mut [&mut h], |s| left(&s[0], id).is_some());
    assert_eq!(left(&seen[0], id).as_deref(), Some("timeout"));
    assert!(start.elapsed() >= RECONNECT - Duration::from_millis(500));
}

#[test]
fn the_host_clock_reaches_clients() {
    let mut h = host(2);
    let mut a = Net::join(&addr(&h), "test", None).unwrap();
    run(&mut [&mut h, &mut a], |s| s[1].contains(&Event::Join(HOST)));
    h.set_tick(1000, 60.0);
    // A clock message goes out every CLOCK_EVERY; the client then knows the tick (and counts on by itself).
    let start = Instant::now();
    while a.tick() < 990.0 {
        h.poll();
        a.poll();
        assert!(start.elapsed() < Duration::from_secs(3), "{}", a.tick());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.tick() < 1100.0, "{}", a.tick());
}

/// The in-process network of `spark test`: hosting and joining by port, a port taken twice is an error, a closed
/// host frees its port, and joining a port nobody hosts fails like an unreachable address.
#[test]
fn a_net_lab_hosts_and_joins_by_port() {
    let lab = NetLab::new(LinkConditioner::default());
    let mut h = lab.host(HostConfig { port: 7777, ..cfg(4, None) }).unwrap();
    assert_eq!(h.port(), 7777);
    assert!(lab.host(HostConfig { port: 7777, ..cfg(4, None) }).unwrap_err().contains("already in use"));
    let mut c = lab.join("127.0.0.1:7777", "test", None).unwrap();
    let seen = run(&mut [&mut h, &mut c], |s| s[1].contains(&Event::Join(HOST)));
    assert!(seen[0].contains(&Event::Join(2)), "{seen:?}");
    c.send(Target::Peer(HOST), "hi", &json!({ "n": 1 }), Channel::Reliable).unwrap();
    let seen = run(&mut [&mut h, &mut c], |s| !messages(&s[0], "hi").is_empty());
    assert_eq!(messages(&seen[0], "hi"), vec![json!({ "n": 1 })]);
    drop(h);
    let h2 = lab.host(HostConfig { port: 7777, ..cfg(4, None) }).unwrap();
    assert_eq!(h2.port(), 7777, "the port of a dropped host is free again");
    assert!(lab.join("nowhere", "test", None).is_err(), "no port");
    let mut lost = lab.join("127.0.0.1:9", "test", None).unwrap();
    let seen = run(&mut [&mut lost], |s| left(&s[0], HOST).is_some());
    assert!(left(&seen[0], HOST).is_some());
}
