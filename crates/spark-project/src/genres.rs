//! Genre starters of `spark new --template`: a platformer, a top-down game, a puzzle, a first-person shooter, a
//! multiplayer game and a desktop application. Each is a small, complete game with a scenario test that passes
//! (`spark check` and `spark test` run on every one of them in the tests of `spark new`).
//!
//! State a test needs to read is global on purpose (`player`, `score`, ...): tests run in the game's VM.

/// `(path, text)` of the game files of a genre; `{TITLE}` is replaced by the caller.
pub(crate) type Files = Vec<(&'static str, &'static str)>;

pub(crate) fn platformer() -> Files {
    vec![("main.luau", PLATFORMER), ("tests/smoke.luau", PLATFORMER_TEST)]
}

pub(crate) fn topdown() -> Files {
    vec![("main.luau", TOPDOWN), ("tests/smoke.luau", TOPDOWN_TEST)]
}

pub(crate) fn puzzle() -> Files {
    vec![("main.luau", PUZZLE), ("tests/smoke.luau", PUZZLE_TEST)]
}

pub(crate) fn fps() -> Files {
    vec![("main.luau", FPS), ("tests/smoke.luau", FPS_TEST)]
}

pub(crate) fn multiplayer() -> Files {
    vec![("main.luau", MULTIPLAYER), ("tests/duel.luau", MULTIPLAYER_TEST)]
}

pub(crate) fn app() -> Files {
    vec![("main.luau", APP), ("tests/smoke.luau", APP_TEST)]
}

const PLATFORMER: &str = r##########"-- {TITLE}: a 2D platformer drawn with draw.* only (own AABB physics, no engine bodies).
-- Controls: A/D or arrows - run, Space/W/Up - jump. Collect every coin.
-- Run:   spark .          (saving any file reloads the game instantly)

local GRAVITY, JUMP, SPEED = 1800, 760, 320

input.bind({ left = { "a", "left" }, right = { "d", "right" }, jump = { "space", "w", "up" } })

-- Platforms are { x, y, w, h } in virtual pixels (origin top-left, Y down).
local platforms = { { 0, 640, 1280, 80 }, { 200, 520, 200, 20 }, { 520, 420, 200, 20 }, { 860, 320, 200, 20 } }
local coins = { { 300, 480 }, { 620, 380 }, { 960, 280 } }

-- Global so that tests/*.luau can read it.
player = { x = 80, y = 592, w = 32, h = 48, vx = 0, vy = 0, grounded = false }
collected = 0

local function overlaps(p, r)
    return p.x < r[1] + r[3] and p.x + p.w > r[1] and p.y < r[2] + r[4] and p.y + p.h > r[2]
end

function update(dt)
    local dir = input.axis("left", "right")
    player.x += dir * SPEED * dt
    for _, r in platforms do
        if overlaps(player, r) then
            if dir > 0 then player.x = r[1] - player.w else player.x = r[1] + r[3] end
        end
    end
    player.x = math.clamp(player.x, 0, screen.width - player.w)

    if input.action_pressed("jump") and player.grounded then player.vy = -JUMP end
    player.vy += GRAVITY * dt
    player.y += player.vy * dt
    player.grounded = false
    for _, r in platforms do
        if overlaps(player, r) then
            if player.vy > 0 then
                player.y = r[2] - player.h
                player.grounded = true
            else
                player.y = r[2] + r[4]
            end
            player.vy = 0
        end
    end

    for i = #coins, 1, -1 do
        local c = coins[i]
        if math.abs(player.x + player.w / 2 - c[1]) < 28 and math.abs(player.y + player.h / 2 - c[2]) < 36 then
            table.remove(coins, i)
            collected += 1
        end
    end
end

function render()
    for _, r in platforms do draw.rect(r[1], r[2], r[3], r[4], "#4f6b3a") end
    for _, c in coins do draw.circle(c[1], c[2], 12, "#ffd34d") end
    draw.rect(player.x, player.y, player.w, player.h, "#5ad1ff")
    draw.text("Coins: " .. collected .. "/" .. (collected + #coins), 20, 20, { size = 30, shadow = true })
    if #coins == 0 then draw.text("You got them all!", screen.width / 2, 120, { size = 48, align = "center", shadow = true }) end
end
"##########;

const PLATFORMER_TEST: &str = r##########"-- Scenario test: run, jump and pick up a coin. Run: spark test .
test.step("the HUD counts the coins")
test.wait_text("Coins: 0/3")

test.step("the player runs right")
local start = player.x
test.hold("d", 0.5)
test.expect(player.x > start + 100, "the player should run right")

test.step("the player jumps")
test.tap("space")
test.wait(0.15)
test.expect(player.y < 580, "the player should be in the air")
test.wait(1)
test.expect(player.grounded, "the player should land again")
"##########;

const TOPDOWN: &str = r##########"-- {TITLE}: a top-down shooter drawn with draw.* only.
-- Controls: WASD - move, mouse - aim, left click - shoot. Enemies chase you; touching one costs health.
-- Run:   spark .          (saving any file reloads the game instantly)

local SPEED, BULLET_SPEED, ENEMY_SPEED = 260, 700, 90

-- Global so that tests/*.luau can read them.
player = { x = 640, y = 360, r = 18, hp = 5 }
bullets = {}
enemies = {}
score = 0

local spawn_timer = 0
local spawn_points = { { 40, 40 }, { 1240, 40 }, { 1240, 680 }, { 40, 680 } }
local spawn_index = 0

local function dist2(ax, ay, bx, by)
    return (ax - bx) ^ 2 + (ay - by) ^ 2
end

function update(dt)
    local dx = (input.down("d") and 1 or 0) - (input.down("a") and 1 or 0)
    local dy = (input.down("s") and 1 or 0) - (input.down("w") and 1 or 0)
    local len = math.sqrt(dx * dx + dy * dy)
    if len > 0 then
        player.x = math.clamp(player.x + dx / len * SPEED * dt, 0, screen.width)
        player.y = math.clamp(player.y + dy / len * SPEED * dt, 0, screen.height)
    end

    if input.mouse_pressed("left") then
        local mx, my = input.mouse()
        local ax, ay = mx - player.x, my - player.y
        local al = math.max(math.sqrt(ax * ax + ay * ay), 0.001)
        table.insert(bullets, { x = player.x, y = player.y, vx = ax / al * BULLET_SPEED, vy = ay / al * BULLET_SPEED, life = 1.5 })
    end

    spawn_timer -= dt
    if spawn_timer <= 0 and #enemies < 12 then
        spawn_timer = 1.5
        local p = spawn_points[spawn_index % #spawn_points + 1]
        spawn_index += 1
        table.insert(enemies, { x = p[1], y = p[2], r = 16 })
    end

    for i = #bullets, 1, -1 do
        local b = bullets[i]
        b.x += b.vx * dt
        b.y += b.vy * dt
        b.life -= dt
        local dead = b.life <= 0
        for j = #enemies, 1, -1 do
            local e = enemies[j]
            if dist2(b.x, b.y, e.x, e.y) < (e.r + 4) ^ 2 then
                table.remove(enemies, j)
                score += 1
                dead = true
                break
            end
        end
        if dead then table.remove(bullets, i) end
    end

    for i = #enemies, 1, -1 do
        local e = enemies[i]
        local ex, ey = player.x - e.x, player.y - e.y
        local el = math.max(math.sqrt(ex * ex + ey * ey), 0.001)
        e.x += ex / el * ENEMY_SPEED * dt
        e.y += ey / el * ENEMY_SPEED * dt
        if dist2(e.x, e.y, player.x, player.y) < (e.r + player.r) ^ 2 then
            table.remove(enemies, i)
            player.hp -= 1
        end
    end
    if player.hp <= 0 then restart() end
end

function render()
    for _, e in enemies do draw.circle(e.x, e.y, e.r, "#e05a5a") end
    for _, b in bullets do draw.circle(b.x, b.y, 4, "#ffe08a") end
    draw.circle(player.x, player.y, player.r, "#5ad1ff")
    draw.text("Score: " .. score .. "   HP: " .. player.hp, 20, 20, { size = 30, shadow = true })
end
"##########;

const TOPDOWN_TEST: &str = r##########"-- Scenario test: move, shoot and see the HUD. Run: spark test .
test.step("the HUD shows the score and health")
test.wait_text("Score: 0")

test.step("the player moves")
local x = player.x
test.hold("d", 0.4)
test.expect(player.x > x + 50, "the player should move right")

test.step("a click fires a bullet")
test.mouse(1000, 360)
test.click()
test.frames(2)
test.expect(#bullets > 0, "a bullet should be in the air")
"##########;

const PUZZLE: &str = r##########"-- {TITLE}: a Sokoban puzzle on a grid. Push every box ($) onto a goal (.).
-- Controls: arrows or WASD - move, Z - undo, R - restart the level.
-- Run:   spark .          (saving any file reloads the game instantly)

-- '#' wall, ' ' floor, '.' goal, '$' box, '@' player
local LEVEL = {
    "#########",
    "#   .   #",
    "#   $   #",
    "#   @   #",
    "#########",
}
local CELL = 64

local walls, goals, boxes, px, py, history

local function load_level()
    walls, goals, boxes, history = {}, {}, {}, {}
    for y, row in LEVEL do
        for x = 1, #row do
            local c = string.sub(row, x, x)
            if c == "#" then walls[x .. "," .. y] = true end
            if c == "." then goals[x .. "," .. y] = true end
            if c == "$" then boxes[x .. "," .. y] = true end
            if c == "@" then px, py = x, y end
        end
    end
end

-- Global so that tests/*.luau can read it.
moves = 0
solved = false

local function is_solved()
    for key in goals do
        if not boxes[key] then return false end
    end
    return true
end

local function snapshot()
    local copy = {}
    for k in boxes do copy[k] = true end
    table.insert(history, { px = px, py = py, boxes = copy, moves = moves })
end

local function try_move(dx, dy)
    local nx, ny = px + dx, py + dy
    if walls[nx .. "," .. ny] then return end
    local box = nx .. "," .. ny
    if boxes[box] then
        local bx, by = nx + dx, ny + dy
        local beyond = bx .. "," .. by
        if walls[beyond] or boxes[beyond] then return end
        snapshot()
        boxes[box] = nil
        boxes[beyond] = true
    else
        snapshot()
    end
    px, py = nx, ny
    moves += 1
    solved = is_solved()
end

function start()
    load_level()
    moves, solved = 0, false
end

function update(dt)
    if input.pressed("r") then
        load_level()
        moves, solved = 0, false
        return
    end
    if input.pressed("z") and #history > 0 then
        local h = table.remove(history)
        px, py, boxes, moves = h.px, h.py, h.boxes, h.moves
        solved = is_solved()
        return
    end
    if solved then return end
    if input.pressed("left") or input.pressed("a") then try_move(-1, 0) end
    if input.pressed("right") or input.pressed("d") then try_move(1, 0) end
    if input.pressed("up") or input.pressed("w") then try_move(0, -1) end
    if input.pressed("down") or input.pressed("s") then try_move(0, 1) end
end

function render()
    local ox, oy = 40, 100
    for y, row in LEVEL do
        for x = 1, #row do
            local key = x .. "," .. y
            local rx, ry = ox + (x - 1) * CELL, oy + (y - 1) * CELL
            if walls[key] then
                draw.rect(rx, ry, CELL, CELL, "#555b6e")
            else
                draw.rect(rx, ry, CELL, CELL, "#262a38")
                if goals[key] then draw.circle(rx + CELL / 2, ry + CELL / 2, 10, "#ffd34d") end
            end
            if boxes[key] then draw.rect(rx + 6, ry + 6, CELL - 12, CELL - 12, goals[key] and "#7bd88f" or "#c8873a") end
        end
    end
    draw.rect(ox + (px - 1) * CELL + 12, oy + (py - 1) * CELL + 12, CELL - 24, CELL - 24, "#5ad1ff")
    draw.text("Moves: " .. moves, 40, 30, { size = 30, shadow = true })
    if solved then draw.text("Solved!", 40, 60, { size = 36, color = "#7bd88f", shadow = true }) end
end
"##########;

const PUZZLE_TEST: &str = r##########"-- Scenario test: push the box onto the goal, undo, solve. Run: spark test .
test.step("the level starts unsolved")
test.wait_text("Moves: 0")
test.expect(not solved)

test.step("pushing the box up solves the level")
test.tap("up")
test.frames(2)
test.expect_text("Solved!")
test.eq(moves, 1)

test.step("undo takes the move back")
test.tap("z")
test.frames(2)
test.expect_text("Moves: 0")
test.expect(not solved)
"##########;

const FPS: &str = r##########"-- {TITLE}: a first-person shooter starter with a character controller and raycast targets.
-- Controls: WASD - move, mouse - look, left click - shoot, Escape - free the mouse.
-- Run:   spark .          (saving any file reloads the game instantly)

local SPEED, SENSITIVITY, EYE_OFFSET = 6, 0.0025, 0.8
local MOVE = { step_height = 0, snap = 0.2 }
local player
local fall_speed = 0

-- Global so that tests/*.luau can read them.
yaw, pitch = 0, 0
score = 0
shots = 0
grounded = false

local function aim()
    return vec3(-math.sin(yaw) * math.cos(pitch), math.sin(pitch), -math.cos(yaw) * math.cos(pitch))
end

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(60), "#5a8f4e", { body = "static" })
    player = group({ name = "Player", position = vec3(0, 1.1, 5), body = {
        type = "kinematic", shape = "capsule", height = 1.8, radius = 0.35,
    } })

    -- One body for the arch, with the same dimensions for the parts you see and the parts you hit.
    local arch = group({ name = "Arch", position = vec3(0, 0, 1) })
    local parts = {
        { size = vec3(0.6, 2.5, 0.6), position = vec3(-2, 1.25, 0) },
        { size = vec3(0.6, 2.5, 0.6), position = vec3(2, 1.25, 0) },
        { size = vec3(4.6, 0.5, 0.6), position = vec3(0, 2.75, 0) },
    }
    for _, part in parts do
        spawn(Mesh.box(part.size.x, part.size.y, part.size.z), "#465874", { parent = arch, position = part.position })
    end
    arch:add_body({ type = "static", colliders = parts })

    for i = -2, 2 do
        spawn(Mesh.cube(), "#e04848", { name = "target", position = vec3(i * 4, 1.5, -12 - math.abs(i) * 2) }):add_body("static")
    end
    camera.position = player.position + vec3(0, EYE_OFFSET, 0)
    input.lock_mouse(true)
end

function fixed_update(dt)
    local forward = vec3(-math.sin(yaw), 0, -math.cos(yaw))
    local right = vec3(math.cos(yaw), 0, -math.sin(yaw))
    local move = vec3(0, 0, 0)
    if input.down("w") then move += forward end
    if input.down("s") then move -= forward end
    if input.down("d") then move += right end
    if input.down("a") then move -= right end
    if length(move) > 0 then move = normalize(move) * SPEED end
    fall_speed = math.max(fall_speed - 20 * dt, -40)
    local _, on_floor = player:move((move + vec3(0, fall_speed, 0)) * dt, MOVE)
    grounded = on_floor
    if grounded then fall_speed = 0 end
end

function update()
    local mx, my = input.mouse_delta()
    yaw -= mx * SENSITIVITY
    pitch = math.clamp(pitch - my * SENSITIVITY, -1.4, 1.4)
    camera.position = player.position + vec3(0, EYE_OFFSET, 0)
    camera:look_at(camera.position + aim())

    if input.pressed("escape") then input.lock_mouse(false) end
    if input.mouse_pressed("left") then
        shots += 1
        local hit = raycast(camera.position, aim(), 100, { ignore = player })
        if hit and hit.object.name == "target" then
            score += 1
            hit.object:destroy()
        end
    end
end

function render()
    local cx, cy = screen.center()
    draw.line(cx - 8, cy, cx + 8, cy, "#ffffff", 2)
    draw.line(cx, cy - 8, cx, cy + 8, "#ffffff", 2)
    draw.text("Targets hit: " .. score .. "   Shots: " .. shots, 20, 20, { size = 28, shadow = true })
end
"##########;

const FPS_TEST: &str = r##########"-- Scenario test: stop at a collider, walk through the opening, and hit a target. Run: spark test .
test.step("the HUD is drawn")
test.wait_text("Targets hit: 0")
test.wait_until(function() return grounded end, 1, "the controller should land on the floor")

local function walk_until(key, reached, goal)
    test.press(key)
    test.wait_until(reached, 1, goal)
    test.release(key)
    test.frames(1)
end

test.step("the arch post stops the player and blocks shots")
walk_until("d", function() return camera.position.x >= 1.95 end, "the player to reach the post's centre line")
test.near(camera.position.x, 2, 0.15, "the player should be lined up with the post")
test.hold("w", 0.95)
test.near(camera.position.z, 1.65, 0.1, "the controller should stop at the post")
local blocked = raycast(camera.position, vec3(0, 0, -1), 30, { ignore = find("Player") })
test.expect(blocked and blocked.object.name == "Arch", "the shot should hit the same solid post")
test.click()
test.frames(2)
test.eq(shots, 1)
test.eq(score, 0)

test.step("the opening stays clear for movement and queries")
walk_until("a", function() return camera.position.x <= 0.1 end, "the player to line up with the opening")
walk_until("w", function() return camera.position.z < -1 end, "the player to pass through the opening")
test.expect(grounded, "the player should stay on the floor")
test.click()
test.frames(2)
test.eq(shots, 2)
test.expect(score == 1, "the centre target should be hit")
"##########;

const MULTIPLAYER: &str = r##########"-- {TITLE}: a multiplayer starter. The host owns the world; every player moves their own replicated cube.
-- Controls: H - host a game on this machine, J - join 127.0.0.1, WASD - move your cube.
-- Run:   spark .          (start two instances: press H in one and J in the other)
-- Test:  spark test .     (tests/duel.luau runs a host and a client on an in-process network)

local PORT = 7777
local SPEED = 5

local function add_player(peer)
    local cube = spawn(Mesh.cube(), peer == 1 and "#5ad1ff" or "#ffb347", {
        name = "player" .. peer,
        position = vec3((peer - 1) * 2, 0.5, 0),
    })
    -- The owner moves it; the host checks the moves (the validate callback may refuse them).
    net.replicate(cube, { owner = peer, validate = function(who, position, rotation) return math.abs(position.x) < 50 and math.abs(position.z) < 50 end })
end

-- Global so that tests can call them too.
function host_game()
    net.host({ port = PORT })
    add_player(1)
    net.on("join", add_player)
end

function join_game(address)
    net.join(address or ("127.0.0.1:" .. PORT))
end

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(40), "#5a8f4e")
    camera.position = vec3(0, 8, 10)
    camera:look_at(vec3(0, 0, 0))
end

function update(dt)
    if not net.connected and not net.joining then
        if input.pressed("h") then host_game() end
        if input.pressed("j") then join_game() end
    end
    local me = net.id and find("player" .. net.id)
    if me then
        local move = vec3(0, 0, 0)
        if input.down("w") then move += vec3(0, 0, -1) end
        if input.down("s") then move += vec3(0, 0, 1) end
        if input.down("a") then move += vec3(-1, 0, 0) end
        if input.down("d") then move += vec3(1, 0, 0) end
        if length(move) > 0 then me.position += normalize(move) * SPEED * dt end
    end
end

function render()
    local status = if net.is_host then "hosting" elseif net.connected then "connected as player " .. tostring(net.id) elseif net.joining then "joining..." else "H - host, J - join"
    draw.text(status, 20, 20, { size = 28, shadow = true })
    draw.text("peers: " .. #net.peers(), 20, 56, { size = 20, color = "#ffffffaa" })
end
"##########;

const MULTIPLAYER_TEST: &str = r##########"-- A host and a client on an in-process network: the client moves its own cube and the host sees it.
-- players: 2
if test.player == 1 then host_game() end
test.sync("hosting")
if test.player == 2 then join_game() end
test.wait_until(function() return net.connected end, 5, "connected")
test.sync("connected")

test.step("every player has a cube on both sides")
test.wait_until(function() return find("player1") ~= nil and find("player2") ~= nil end, 5, "both cubes")

test.step("the client moves its own cube and the host follows")
test.sync("moving")
if test.player == 2 then
    local x = find("player2").position.x
    test.hold("d", 0.5)
    test.expect(find("player2").position.x > x + 1, "the owner moves at once")
end
if test.player == 1 then
    test.wait_until(function() return find("player2").position.x > 3 end, 5, "the host sees the client's move")
end
test.sync("done")
"##########;

const APP: &str = r##########"-- {TITLE}: a desktop application starter: a task list with a text field, buttons, a scrolling list and saved data.
-- Everything is laid out from the window size, so resizing works. Data lives in save.* (a file per game).
-- Run:   spark .          (saving any file reloads the game instantly)

-- Global so that tests/*.luau can read them.
tasks = save.get("tasks", {})
draft = ""

local function add_task()
    local text = string.gsub(draft, "^%s+", "")
    if text ~= "" then
        table.insert(tasks, { text = text, done = false })
        draft = ""
        save.set("tasks", tasks)
    end
end

function start()
    ui.navigation(true)
end

function render()
    local w, h = screen.width, screen.height
    ui.panel(0, 0, w, h, "#1e2230")
    ui.label(24, 16, "Tasks", 32)

    local row = ui.split(24, 64, w - 48, 44, "row", { "*", 110 }, 12)
    local text, entered = ui.text_field("draft", row[1].x, row[1].y, row[1].w, row[1].h, draft, { hint = "What needs doing?" })
    draft = text
    if ui.button("add", row[2].x, row[2].y, row[2].w, row[2].h, "Add") or entered then add_task() end

    local open = 0
    for _, t in tasks do
        if not t.done then open += 1 end
    end
    ui.label(24, 120, open .. " open of " .. #tasks, 18, "#ffffffaa")

    ui.scroll("list", 24, 150, w - 48, h - 174, #tasks * 44, function(top)
        for i, t in tasks do
            local y = top + (i - 1) * 44
            local done = ui.checkbox("task" .. i, 24, y + 4, 28, t.done)
            if done ~= t.done then
                t.done = done
                save.set("tasks", tasks)
            end
            ui.label(64, y + 8, t.text, 22, t.done and "#7f869a" or "#ffffff")
        end
    end)
end
"##########;

const APP_TEST: &str = r##########"-- Scenario test: type a task, add it with Enter, tick it off. Run: spark test .
test.step("the empty list")
test.wait_text("0 open of 0")

test.step("a task is typed and added")
-- Widgets are found by the id the game gave them (see render in main.luau), not by coordinates.
test.click_widget("draft")
test.type("Buy milk")
test.click_widget("add")
test.frames(2)
test.expect_text("Buy milk")
test.expect_text("1 open of 1")
test.eq(#tasks, 1)

test.step("the task is ticked off")
test.click_widget("task1")
test.frames(2)
test.expect(tasks[1].done, "the checkbox should mark the task done")
test.expect_text("0 open of 1")
"##########;
