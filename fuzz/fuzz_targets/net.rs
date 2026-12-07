#![no_main]

use libfuzzer_sys::fuzz_target;
use spark_net::transport::{LinkConditioner, LoopbackNet};
use spark_net::{Channel, HostConfig, Net, Transport};

// Both sides of the session read packets from the network: the host reads a `hello` from an unverified connection and
// then messages from players; a client reads `welcome`, `refuse`, `clock` and `msg` from the host. Any bytes must give
// events or be refused, never a panic, a hang or an allocation out of proportion to the input.
//
// The same frames are driven by `crates/spark-net/tests/robustness.rs` without libFuzzer, so the desktop gate covers
// them too. See `fuzz/README.md`.

const HELLO: &[u8] = br#"{"t":"hello","magic":"SPKNET","v":5,"game":"fuzz","pw":null}"#;
const WELCOME: &[u8] = br#"{"t":"welcome","id":2,"token":1,"tick":0,"rate":60}"#;

fn config() -> HostConfig {
    HostConfig { port: 0, max_players: 2, public: false, game: "fuzz".into(), password: None }
}

/// A host that has accepted one player, and a second connection that has not said `hello` yet. Both get `data`.
fn drive_host(data: &[u8]) {
    let link = LoopbackNet::new(LinkConditioner::default());
    let server = link.endpoint();
    let server_id = server.id();
    let mut player = link.endpoint();
    let player_id = player.id();
    let mut stranger = link.endpoint();
    let stranger_id = stranger.id();
    link.connect_ids(server_id, player_id);
    link.connect_ids(server_id, stranger_id);
    let mut host = Net::host_on(Box::new(server), config(), 0).unwrap();
    host.poll(); // the two `Connected` events

    // A player's frames: `msg`, engine `Raw`, or something that is neither.
    let _ = player.send(server_id, Channel::Reliable, HELLO);
    host.poll();
    let _ = player.send(server_id, Channel::Unreliable, data);
    host.poll();

    // An unverified connection's frame is parsed as a `hello`.
    let _ = stranger.send(server_id, Channel::Reliable, data);
    host.poll();
}

/// A joining client, then a connected one, reading the host's frames.
fn drive_client(data: &[u8]) {
    let link = LoopbackNet::new(LinkConditioner::default());
    let mut server = link.endpoint();
    let server_id = server.id();
    let client = link.endpoint();
    let client_id = client.id();
    link.connect_ids(server_id, client_id);
    let mut net = Net::join_on(Box::new(client), server_id, "fuzz", None, 0, None);
    net.poll(); // `Connected`: the client says `hello`

    // While joining: `welcome`, `refuse`, `clock`, or anything else.
    let _ = server.send(client_id, Channel::Reliable, data);
    net.poll();

    // After the welcome a `msg` is read; the same bytes may also be a second welcome.
    let _ = server.send(client_id, Channel::Reliable, WELCOME);
    net.poll();
    let _ = server.send(client_id, Channel::Reliable, data);
    net.poll();
}

fuzz_target!(|data: &[u8]| {
    drive_host(data);
    drive_client(data);
});
