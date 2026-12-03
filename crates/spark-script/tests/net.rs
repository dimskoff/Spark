//! `net` (ADR 0008): two games in one process, a host and a client on 127.0.0.1.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use spark_core::{Game, World, run_frame};
use spark_script::ScriptGame;

static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Run {
    game: ScriptGame,
    world: World,
    dir: PathBuf,
}

impl Run {
    fn new(title: &str, main: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("spark-net-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.luau"), main).unwrap();
        std::fs::write(dir.join("game.toml"), format!("title = \"{title}\"\n")).unwrap();
        let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false).timeout(Some(Duration::from_secs(10)));
        let mut world = World::new();
        game.start(&mut world);
        assert!(game.error().is_none(), "{:?}", game.error());
        Self { game, world, dir }
    }

    fn frame(&mut self) {
        run_frame(&mut self.game, &mut self.world, 1.0 / 60.0);
        assert!(self.game.error().is_none(), "{:?}", self.game.error());
    }

    fn has(&self, name: &str) -> bool {
        self.world.scene.find(name).is_some()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Runs both games until `done` (at most 5 s).
fn until(a: &mut Run, b: &mut Run, mut done: impl FnMut(&Run, &Run) -> bool) {
    let start = Instant::now();
    while !done(a, b) {
        a.frame();
        b.frame();
        assert!(start.elapsed() < Duration::from_secs(5), "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A free port on 127.0.0.1 (taken and given back; nothing else on this machine grabs it in the next milliseconds).
fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn host_src(port: u16) -> String {
    format!(
        r#"
net.host({{ port = {port} }})
net.on("join", function(peer) spawn(Mesh.cube(), "red", {{ name = "joined" .. peer }}) end)
net.on("leave", function(peer, why) spawn(Mesh.cube(), "red", {{ name = "left" .. peer .. why }}) end)
net.on("ping", function(peer, data)
    assert(data.pos == vec3(1, 2, 3) and data.list[2] == "b" and data.nested.ok == true)
    net.send(peer, "pong", {{ n = data.n + 1 }})
end)
-- Mistakes are errors with the fix.
local function fails(name, f, part)
    local ok, err = pcall(f)
    if not ok and string.find(tostring(err), part, 1, true) then spawn(Mesh.cube(), "red", {{ name = name }}) end
end
fails("e_fn", function() net.send("all", "f", {{ fn = print }}) end, "cannot send a function")
fails("e_twice", function() net.host({{ port = 0 }}) end, "already hosting")
fails("e_key", function() net.host({{ prot = 1 }}) end, "did you mean 'port'")
fails("e_name", function() net.on("bad name", function() end) end, "message name")
fails("e_member", function() return net.sned end, "did you mean 'send'")
fails("e_to", function() net.send(0, "x", 1) end, "\"all\" or a peer number")
fails("e_channel", function() net.send("all", "x", 1, {{ channel = "reliabel" }}) end, "did you mean 'reliable'")
"#
    )
}

#[test]
fn a_host_and_a_client_exchange_messages() {
    let port = free_port();
    let mut host = Run::new("Net Test", &host_src(port));
    for e in ["e_fn", "e_twice", "e_key", "e_name", "e_member", "e_to", "e_channel"] {
        assert!(host.has(e), "{e} was not an error with its fix");
    }
    let client_src = format!(
        r#"
net.join("127.0.0.1:{port}")
assert(net.joining and not net.connected)
net.on("join", function(peer)
    assert(net.id == 2 and not net.is_host and net.connected and peer == 1)
    net.send("all", "ping", {{ n = 41, pos = vec3(1, 2, 3), list = {{ "a", "b" }}, nested = {{ ok = true }} }})
    net.send("all", "fast", 1, {{ channel = "unreliable" }})
end)
net.on("pong", function(peer, data) spawn(Mesh.cube(), "red", {{ name = "pong" .. data.n .. "from" .. peer }}) end)
function update() if input.pressed("q") then net.close() end end
"#
    );
    let mut client = Run::new("Net Test", &client_src);
    until(&mut host, &mut client, |h, c| h.has("joined2") && c.has("pong42from1"));
    // The client closes: the host hears it.
    client.world.input.key_event(spark_core::Key::Q, true);
    until(&mut host, &mut client, |h, _| h.has("left2closed"));
}

#[test]
fn another_game_is_refused() {
    let port = free_port();
    let mut host = Run::new("Game A", &host_src(port));
    let mut other = Run::new(
        "Game B",
        &format!(
            "net.join('127.0.0.1:{port}')\n\
             net.on('leave', function(peer, why) if string.find(why, \"runs the game 'Game A'\", 1, true) then spawn(Mesh.cube(), 'red', {{ name = 'refused' }}) end end)\n\
             local ok2, err2 = pcall(net.send, 'all', 'x', 1)\n\
             if not ok2 and string.find(tostring(err2), 'not connected', 1, true) then spawn(Mesh.cube(), 'red', {{ name = 'not_connected' }}) end\n"
        ),
    );
    assert!(other.has("not_connected"));
    until(&mut host, &mut other, |_, o| o.has("refused"));
}
/// The editor's frozen preview has no network: a game hosting in start() opens no port there.
#[test]
fn the_editor_preview_has_no_network() {
    let dir = std::env::temp_dir().join(format!("spark-net-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.luau"), "function start() net.host({ port = 0 }) end\n").unwrap();
    let mut game = ScriptGame::new(dir.join("main.luau")).network(false);
    let mut world = World::new();
    game.start(&mut world);
    assert!(game.error().is_some_and(|e| e.contains("no network in the editor")), "{:?}", game.error());
    let _ = std::fs::remove_dir_all(&dir);
}
