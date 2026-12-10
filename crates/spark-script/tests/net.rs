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
        Self::new_with(title, main, &[])
    }

    /// A game with more files next to main.luau.
    fn new_with(title: &str, main: &str, files: &[(&str, &str)]) -> Self {
        Self::start(title, main, files, None)
    }

    fn start(title: &str, main: &str, files: &[(&str, &str)], lab: Option<spark_script::NetLab>) -> Self {
        let dir =
            std::env::temp_dir().join(format!("spark-net-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.luau"), main).unwrap();
        std::fs::write(dir.join("game.toml"), format!("title = \"{title}\"\n")).unwrap();
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false).timeout(Some(Duration::from_secs(10)));
        if let Some(lab) = lab {
            game = game.net_lab(lab);
        }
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

/// Ports are process-wide: a test that opens one holds this for its whole run, so a port taken by another
/// test's client cannot collide with the host that is about to bind it.
static NET: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn net_lock() -> std::sync::MutexGuard<'static, ()> {
    NET.lock().unwrap_or_else(|e| e.into_inner())
}

/// A free port on 127.0.0.1. Tests hold [`net_lock`] while they use it.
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
    let _net = net_lock();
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
fn a_kicked_client_has_no_peer_number() {
    let _net = net_lock();
    let port = free_port();
    let mut host = Run::new(
        "Net Test",
        &format!(
            "net.host({{ port = {port} }})\n\
             net.on('join', function(peer) spawn(Mesh.cube(), 'red', {{ name = 'joined' .. peer }}) end)\n\
             function update() if input.pressed('k') then net.kick(2) end end\n"
        ),
    );
    let mut client = Run::new(
        "Net Test",
        &format!(
            "net.join('127.0.0.1:{port}')\n\
             net.on('leave', function(peer, why)\n\
                 if why == 'kicked' then\n\
                     assert(net.id == nil, 'net.id after a kick: ' .. tostring(net.id))\n\
                     spawn(Mesh.cube(), 'red', {{ name = 'kicked' }})\n\
                 end\n\
             end)\n"
        ),
    );
    until(&mut host, &mut client, |h, _| h.has("joined2"));
    host.world.input.key_event(spark_core::Key::K, true);
    until(&mut host, &mut client, |_, c| c.has("kicked"));
}

#[test]
fn another_game_is_refused() {
    let _net = net_lock();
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
    let _net = net_lock();
    let port = free_port();
    let host_src = format!(
        r#"
net.host({{ port = {port} }})
net.send_rate = 30
local crate = spawn(Mesh.cube(), "red", {{ name = "crate", body = {{ kind = "dynamic" }} }})
crate.position = vec3(0, 5, 0)
net.replicate(crate, {{ sync = {{ "color" }} }})
assert(net.replicated(crate))
local parent = spawn(Mesh.cube(), "red", {{ name = "network_parent" }})
local child = spawn(Mesh.cube(), "red", {{ parent = parent, name = "network_child" }})
net.replicate(child)
local parent_ok, parent_error = pcall(net.replicate, parent)
assert(not parent_ok and string.find(tostring(parent_error), "descendant is replicated already", 1, true))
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

#[test]
fn closing_and_rehosting_clears_the_previous_replication_session() {
    let _net = net_lock();
    let port = free_port();
    let _host = Run::new(
        "Net Test",
        &format!(
            r#"
net.host({{ port = {port} }})
local obj = spawn(Mesh.cube(), "red", {{ name = "persistent" }})
net.replicate(obj)
assert(net.replicated(obj))
net.close()
assert(not net.replicated(obj))
net.host({{ port = {port} }})
net.replicate(obj)
assert(net.replicated(obj))
"#
        ),
    );
}

#[test]
fn closing_and_rejoining_removes_old_client_replicas() {
    let _net = net_lock();
    let port = free_port();
    let mut host = Run::new(
        "Net Test",
        &format!(
            r#"
net.host({{ port = {port} }})
local obj = spawn(Mesh.cube(), "red", {{ name = "shared" }})
net.replicate(obj)
net.on("leave", function(peer)
    spawn(Mesh.cube(), "red", {{ name = "left" .. peer }})
end)
"#
        ),
    );
    let mut client = Run::new(
        "Net Test",
        &format!(
            r#"
net.join("127.0.0.1:{port}")
function update()
    if input.pressed("q") then net.close() end
    if input.pressed("r") then net.join("127.0.0.1:{port}") end
end
"#
        ),
    );
    until(&mut host, &mut client, |_, c| c.has("shared"));
    client.world.input.key_event(spark_core::Key::Q, true);
    client.frame();
    assert!(!client.has("shared"));
    client.world.input.key_event(spark_core::Key::Q, false);
    until(&mut host, &mut client, |h, _| h.has("left2"));
    client.world.input.key_event(spark_core::Key::R, true);
    until(&mut host, &mut client, |_, c| c.has("shared"));
}

#[test]
fn replicas_converge_after_a_timed_out_link_reconnects() {
    let lab = spark_script::NetLab::new(spark_script::LinkConditioner::default());
    let mut host = Run::start(
        "Reconnect replication",
        r#"
net.host({ port = 7777 })
local item = spawn(Mesh.cube(), "red", { name = "reconnected" })
net.replicate(item)
function update()
    if input.pressed("m") then item.position = vec3(7, 0, 0) end
end
"#,
        &[],
        Some(lab.clone()),
    );
    let mut client = Run::start("Reconnect replication", "net.join('127.0.0.1:7777')\nnet.interpolation = 0", &[], Some(lab.clone()));
    until(&mut host, &mut client, |_, c| c.has("reconnected"));
    lab.loopback().cut(1, 2, "timeout");
    host.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |_, c| x_of(c, "reconnected").is_some_and(|x| (x - 7.0).abs() < 0.01));
}

#[test]
fn owner_is_visible_to_other_clients_and_returns_to_host_on_leave() {
    let _net = net_lock();
    let port = free_port();
    let mut host = Run::new(
        "Net Test",
        &format!(
            r#"
net.host({{ port = {port} }})
net.on("join", function(peer)
    if peer == 2 then
        local player = spawn(Mesh.cube(), "red", {{ name = "owned" }})
        net.replicate(player, {{ owner = peer }})
    end
end)
"#
        ),
    );
    let mut owner = Run::new(
        "Net Test",
        &format!(
            r#"
net.join("127.0.0.1:{port}")
function update()
    if input.pressed("q") then net.close() end
end
"#
        ),
    );
    until(&mut host, &mut owner, |_, c| c.has("owned"));
    let mut observer = Run::new(
        "Net Test",
        &format!(
            r#"
net.join("127.0.0.1:{port}")
local previous = 0
function update()
    local obj = find("owned")
    if obj then
        local current = net.owner(obj)
        if current ~= previous then
            previous = current
            spawn(Mesh.cube(), "red", {{ name = "owner" .. current }})
        end
    end
end
"#
        ),
    );
    let start = Instant::now();
    while !observer.has("owner2") {
        host.frame();
        owner.frame();
        observer.frame();
        assert!(start.elapsed() < Duration::from_secs(5), "observer did not see owner 2");
        std::thread::sleep(Duration::from_millis(2));
    }
    owner.world.input.key_event(spark_core::Key::Q, true);
    owner.frame();
    until(&mut host, &mut observer, |_, c| c.has("owner1"));
}

/// A field bigger than one send's credit must not permanently block later objects.
#[test]
fn large_sync_field_does_not_starve_other_objects() {
    let _net = net_lock();
    let port = free_port();
    let mut host = Run::new(
        "Net Test",
        &format!(
            r#"
net.host({{ port = {port} }})
net.bandwidth = 1024
net.send_rate = 20
local first = spawn(Mesh.cube(), "red", {{ name = "first" }})
local second = spawn(Mesh.cube(), "blue", {{ name = "second" }})
net.replicate(first, {{ sync = {{ "name" }} }})
net.replicate(second)
function update()
    if input.pressed("m") then
        first.name = string.rep("a", 500)
        second.position = vec3(5, 0, 0)
    end
end
"#
        ),
    );
    let mut client = Run::new("Net Test", &format!("net.join('127.0.0.1:{port}')"));
    until(&mut host, &mut client, |_, c| c.has("first") && c.has("second"));
    host.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |_, c| c.has(&"a".repeat(500)) && x_of(c, "second").is_some_and(|x| (x - 5.0).abs() < 0.01));
}

/// The measure of ADR 0009 step G5: 100 objects that all move every frame stay within the 64 KiB/s budget per client,
/// and the client sees all of them move.
#[test]
fn a_hundred_moving_objects_fit_the_bandwidth_budget() {
    let _net = net_lock();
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

#[test]
fn conditioned_replication_moves_and_converges_for_every_object() {
    let lab = spark_script::NetLab::new(spark_script::LinkConditioner {
        latency: Duration::from_millis(55),
        jitter: Duration::from_millis(50),
        loss: 0.15,
        duplicate: 0.1,
        seed: 493,
    });
    let mut host = Run::start(
        "Conditioned replication",
        r#"
net.host({ port = 7777 })
net.bandwidth = 8192
local objects = {}
for i = 1, 100 do
    local obj = spawn(Mesh.cube(), "red", { name = "object" .. i })
    net.replicate(obj)
    objects[i] = obj
end
local moving = true
local distance = 0
function update(dt)
    if input.pressed("m") then moving = false end
    if moving then distance += dt end
    for i, obj in objects do obj.position = vec3(i, if moving then distance else -i, 0) end
end
"#,
        &[],
        Some(lab.clone()),
    );
    let mut client = Run::start("Conditioned replication", "net.join('127.0.0.1:7777')", &[], Some(lab));
    until(&mut host, &mut client, |_, c| (1..=100).all(|i| y_of(c, &format!("object{i}")) > 0.0));
    host.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |_, c| (1..=100).all(|i| (y_of(c, &format!("object{i}")) + i as f32).abs() < 0.01));
}

/// ADR 0010 soak: loss, duplication and jitter together with a link cut while 100 objects are moving; after traffic
/// settles every replica converges to the final host state.
#[test]
fn replication_survives_loss_reordering_and_a_cut_link_together() {
    let lab = spark_script::NetLab::new(spark_script::LinkConditioner {
        latency: Duration::from_millis(40),
        jitter: Duration::from_millis(60),
        loss: 0.2,
        duplicate: 0.15,
        seed: 20_261_205,
    });
    let mut host = Run::start(
        "Soak replication",
        r#"
net.host({ port = 7777 })
net.bandwidth = 8192
local objects = {}
for i = 1, 100 do
    local obj = spawn(Mesh.cube(), "red", { name = "soak" .. i })
    net.replicate(obj)
    objects[i] = obj
end
local moving = true
local distance = 0
function update(dt)
    if input.pressed("m") then moving = false end
    if moving then distance += dt end
    for i, obj in objects do obj.position = vec3(i, if moving then distance else -i, 0) end
end
"#,
        &[],
        Some(lab.clone()),
    );
    let mut client = Run::start("Soak replication", "net.join('127.0.0.1:7777')\nnet.interpolation = 0", &[], Some(lab.clone()));
    until(&mut host, &mut client, |_, c| (1..=100).all(|i| y_of(c, &format!("soak{i}")) > 0.0));
    lab.loopback().cut(1, 2, "timeout");
    for _ in 0..120 {
        host.frame();
        client.frame();
    }
    host.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |_, c| (1..=100).all(|i| (y_of(c, &format!("soak{i}")) + i as f32).abs() < 0.01));
}

fn y_of(run: &Run, name: &str) -> f32 {
    run.world.scene.find(name).map(|id| run.world.scene[id].transform.position.y).unwrap_or(f32::NAN)
}

/// Step G6: a client moves the object it owns at once and the host follows; a move the host's `validate` refuses is
/// corrected on the client; RPCs run `rpc_` methods of object scripts on the other side, other methods cannot be called.
#[test]
fn owners_move_their_objects_and_rpcs_call_scripts() {
    let _net = net_lock();
    let port = free_port();
    let door = "local Door = {}\n\
                function Door:rpc_open(peer, n) spawn(Mesh.cube(), 'red', { name = 'opened_by_' .. peer .. '_' .. n }) end\n\
                function Door:rpc_ring(peer) spawn(Mesh.cube(), 'red', { name = 'rang_from_' .. peer }) end\n\
                function Door:secret() end\n\
                return Door\n";
    let host_src = format!(
        r#"
net.host({{ port = {port} }})
local door = spawn(Mesh.cube(), "gray", {{ name = "door" }})
door:attach_script("door.luau")
net.replicate(door)
net.on("join", function(peer)
    local p = spawn(Mesh.cube(), "red", {{ name = "player" .. peer }})
    net.replicate(p, {{ owner = peer, validate = function(who, pos, rot) return pos.x < 10 end }})
    assert(net.owner(p) == peer)
end)
function update()
    if input.pressed("r") then net.rpc(door, "rpc_ring") end
end
"#
    );
    let mut host = Run::new_with("Net Test", &host_src, &[("door.luau", door)]);
    let client_src = format!(
        r#"
net.join("127.0.0.1:{port}")
local ok, err
function update()
    local me = find("player" .. tostring(net.id))
    local door = find("door")
    if me and input.pressed("m") then me.position = vec3(3, 0, 0) end
    if me and input.pressed("f") then me.position = vec3(20, 0, 0) end
    if door and input.pressed("o") then
        net.rpc(door, "rpc_open", 5)
        ok, err = pcall(net.rpc, door, "secret")
        if not ok and string.find(tostring(err), "must start with rpc_", 1, true) then spawn(Mesh.cube(), "red", {{ name = "refused_secret" }}) end
    end
end
"#
    );
    // The same game on both sides: the client has the script file too.
    let mut client = Run::new_with("Net Test", &client_src, &[("door.luau", door)]);
    until(&mut host, &mut client, |_, c| c.has("player2") && c.has("door"));
    // The owner moves it; the host follows.
    client.world.input.key_event(spark_core::Key::M, true);
    until(&mut host, &mut client, |h, _| x_of(h, "player2").is_some_and(|x| (x - 3.0).abs() < 0.01));
    client.world.input.key_event(spark_core::Key::M, false);
    // A move validate refuses: the host stays, the client is put back.
    client.world.input.key_event(spark_core::Key::F, true);
    until(&mut host, &mut client, |_, c| x_of(c, "player2").is_some_and(|x| (x - 3.0).abs() < 0.01));
    assert!(x_of(&host, "player2").is_some_and(|x| (x - 3.0).abs() < 0.01));
    client.world.input.key_event(spark_core::Key::F, false);
    // RPCs both ways.
    client.world.input.key_event(spark_core::Key::O, true);
    until(&mut host, &mut client, |h, c| h.has("opened_by_2_5") && c.has("refused_secret"));
    host.world.input.key_event(spark_core::Key::R, true);
    until(&mut host, &mut client, |_, c| c.has("rang_from_1"));
}

/// net.relevance: an object far from a player's own object gets no states there; when it comes near, it is sent.
#[test]
fn far_objects_get_no_states_until_they_come_near() {
    let _net = net_lock();
    let port = free_port();
    let host_src = format!(
        r#"
net.host({{ port = {port} }})
net.relevance = 10
local far = spawn(Mesh.cube(), "red", {{ name = "far", position = vec3(50, 0, 0) }})
net.replicate(far)
net.on("join", function(peer) net.replicate(spawn(Mesh.cube(), "red", {{ name = "me" .. peer }}), {{ owner = peer }}) end)
function update()
    if input.pressed("u") then far.position = vec3(50, 7, 0) end
    if input.pressed("n") then far.position = vec3(2, 7, 0) end
end
"#
    );
    let mut host = Run::new("Net Test", &host_src);
    let mut client = Run::new("Net Test", &format!("net.join('127.0.0.1:{port}')\n"));
    until(&mut host, &mut client, |_, c| c.has("far") && c.has("me2"));
    host.world.input.key_event(spark_core::Key::U, true);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        host.frame();
        client.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(y_of(&client, "far").abs() < 0.01, "a far object got a state: y = {}", y_of(&client, "far"));
    host.world.input.key_event(spark_core::Key::U, false);
    host.world.input.key_event(spark_core::Key::N, true);
    until(&mut host, &mut client, |_, c| (y_of(c, "far") - 7.0).abs() < 0.01 && x_of(c, "far").is_some_and(|x| (x - 2.0).abs() < 0.01));
}

/// The F1 overlay has a network section: role, player, tick and the link of every peer. Two games on one in-process
/// network (`ScriptGame::net_lab`, as `spark test` runs them): no socket is opened.
#[test]
fn the_debug_overlay_shows_the_network() {
    let lab = spark_script::NetLab::new(spark_script::LinkConditioner::default());
    let mk = |main: &str| {
        let dir =
            std::env::temp_dir().join(format!("spark-net-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.luau"), main).unwrap();
        std::fs::write(dir.join("game.toml"), "title = \"overlay\"\n").unwrap();
        let mut game = ScriptGame::new(dir.join("main.luau")).hot_reload(false).net_lab(lab.clone());
        let mut world = World::new();
        game.start(&mut world);
        // F1 (a game start resets the overlay).
        world.debug.set_enabled(true);
        assert!(game.error().is_none(), "{:?}", game.error());
        (game, world, dir)
    };
    let (mut hg, mut hw, hd) = mk("net.host({ port = 4000 })\n");
    let (mut cg, mut cw, cd) = mk("net.join('127.0.0.1:4000')\n");
    let lines = |w: &World| w.debug.build_lines("", 0, 0, 0, 0).into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
    let start = Instant::now();
    let (mut host_text, mut client_text) = (String::new(), String::new());
    while !(host_text.contains("peer 2:") && client_text.contains("net: client, player 2")) {
        assert!(start.elapsed() < Duration::from_secs(5), "host:\n{host_text}\nclient:\n{client_text}\n{:?} {:?}", hg.error(), cg.error());
        run_frame(&mut hg, &mut hw, 1.0 / 60.0);
        host_text = lines(&hw);
        run_frame(&mut cg, &mut cw, 1.0 / 60.0);
        client_text = lines(&cw);
        hw.debug.clear_lines();
        cw.debug.clear_lines();
    }
    assert!(host_text.contains("net: host :4000, player 1"), "{host_text}");
    assert!(client_text.contains("peer 1: rtt"), "{client_text}");
    let _ = std::fs::remove_dir_all(hd);
    let _ = std::fs::remove_dir_all(cd);
}
