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

    /// Bytes the client received from the host, from `net.stats(1)` (the client script stores it in `stats`).
    fn game_bytes_received(&mut self) -> u64 {
        // The script keeps it in a global; read it through a scene object it names (no Rust access to Luau globals).
        self.world.scene.find("bytes").map(|id| self.world.scene[id].transform.position.x as u64).unwrap_or(0)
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

fn x_of(run: &Run, name: &str) -> Option<f32> {
    run.world.scene.find(name).map(|id| run.world.scene[id].transform.position.x)
}

/// Replication: a host object appears on a client (also one that joins later), follows the host's moves smoothly, gets
/// its synced field, is kinematic there, and goes away when the host destroys it.
#[test]
fn replicated_objects_follow_the_host() {
    let port = free_port();
    let host_src = format!(
        r#"
net.host({{ port = {port} }})
net.send_rate = 30
local crate = spawn(Mesh.cube(), "red", {{ name = "crate", body = {{ kind = "dynamic" }} }})
crate.position = vec3(0, 5, 0)
net.replicate(crate, {{ sync = {{ "color" }} }})
assert(net.replicated(crate))
local ok, err = pcall(net.replicate, crate)
assert(not ok and string.find(tostring(err), "replicated already", 1, true))
local ok2, err2 = pcall(net.replicate, crate, {{ sync = {{ "colour" }} }})
assert(not ok2)
crate:remove_body()
function update()
    if input.pressed("m") then crate.position = vec3(5, 5, 0); crate.color = "blue" end
    if input.pressed("d") then crate:destroy() end
end
"#
    );
    let mut host = Run::new("Net Test", &host_src);
    let client_src = format!("net.join('127.0.0.1:{port}')\nnet.interpolation = 0.05\n");
    let mut client = Run::new("Net Test", &client_src);
    until(&mut host, &mut client, |_, c| c.has("crate"));
    {
        let id = client.world.scene.find("crate").unwrap();
        assert!(client.world.scene[id].body.as_ref().is_none_or(|b| b.kind == spark_core::physics::BodyKind::Kinematic));
    }
    host.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |_, c| x_of(c, "crate").is_some_and(|x| (x - 5.0).abs() < 0.01));
    {
        let id = client.world.scene.find("crate").unwrap();
        let hid = host.world.scene.find("crate").unwrap();
        assert_eq!(client.world.scene[id].material.color, host.world.scene[hid].material.color, "synced field");
        assert_ne!(client.world.scene[id].material.color, spark_core::Color::RED);
    }
    // A player joining later gets the object where it is now.
    let late_src = format!("net.join('127.0.0.1:{port}')\n");
    let mut late = Run::new("Net Test", &late_src);
    until(&mut host, &mut late, |_, l| x_of(l, "crate").is_some_and(|x| (x - 5.0).abs() < 0.01));
    host.world.input.key_event(spark_core::Key::M, false);
    host.world.input.key_event(spark_core::Key::D, true);
    until(&mut host, &mut client, |_, c| !c.has("crate"));
    until(&mut host, &mut late, |_, l| !l.has("crate"));
}

/// The measure of ADR 0009 step G5: 100 objects that all move every frame stay within the 64 KiB/s budget per client,
/// and the client sees all of them move.
#[test]
fn a_hundred_moving_objects_fit_the_bandwidth_budget() {
    let port = free_port();
    let host_src = format!(
        r#"
net.host({{ port = {port} }})
local crates = {{}}
for i = 1, 100 do
    local c = spawn(Mesh.cube(), "red", {{ name = "c" .. i, position = vec3(i, 0, 0) }})
    net.replicate(c)
    crates[i] = c
end
local t = 0
function update(dt)
    t += dt
    for i, c in crates do c.position = vec3(i, math.sin(t * 3 + i), math.cos(t * 2 + i)) end
end
"#
    );
    let mut host = Run::new("Net Test", &host_src);
    let mut client = Run::new(
        "Net Test",
        &format!(
            "net.join('127.0.0.1:{port}')\nlocal shown = spawn(Mesh.cube(), 'red', {{ name = 'bytes' }})\n\
             function update() if net.connected then local s = net.stats(1); if s then shown.position = vec3(s.bytes_received, 0, 0) end end end\n"
        ),
    );
    until(&mut host, &mut client, |_, c| (1..=100).all(|i| c.has(&format!("c{i}"))));
    // Real time: three seconds of frames at about 60 per second on both sides.
    let start = Instant::now();
    let y0: Vec<f32> = (1..=100).map(|i| y_of(&client, &format!("c{i}"))).collect();
    let mut frames = 0;
    while start.elapsed() < Duration::from_secs(3) {
        host.frame();
        client.frame();
        frames += 1;
        std::thread::sleep(Duration::from_millis(15));
    }
    let moved = (1..=100).filter(|i| (y_of(&client, &format!("c{i}")) - y0[*i - 1]).abs() > 0.01).count();
    assert!(moved >= 95, "{moved} of 100 moved on the client ({frames} frames)");
    let bytes = client.game_bytes_received();
    let per_second = bytes as f64 / start.elapsed().as_secs_f64();
    eprintln!("100 moving objects: {per_second:.0} bytes/s to the client");
    assert!(per_second < 64.0 * 1024.0, "{per_second:.0} bytes/s");
}

fn y_of(run: &Run, name: &str) -> f32 {
    run.world.scene.find(name).map(|id| run.world.scene[id].transform.position.y).unwrap_or(f32::NAN)
}
