-- Contract test: save (memory only in tests), glTF models + animation, tween, character controller, window.
-- Runs from a temp folder next to a generated model (tests/common/mod.rs): skinned humanoid with idle / walk / reach clips.
local FIGURE = "assets/rig.glb"

local function check_state_machine_ik_and_root_motion()
    local m = spawn(FIGURE, { name = "machine" })
    m:animate({
        initial = "move",
        states = { move = { blend = { param = "speed", { 0, "idle" }, { 1, "walk" } } }, hit = { clip = "reach", loop = false } },
        transitions = { { from = "move", to = "hit", when = "hit" }, { from = "hit", to = "move", after = 1, fade = 0.1 } },
        triggers = { "hit" },
    })
    wait(0.2)
    assert(m:animation_state() == "move")
    m:set_param("speed", 0.5)
    wait(0.5)
    assert(m:is_playing("walk") and m:is_playing("idle"), "both clips of the blend play")
    m:trigger("hit")
    wait(0.3)
    assert(m:animation_state() == "hit", "trigger")
    wait(1.2)
    assert(m:animation_state() == "move", "back after the clip")
    assert(not pcall(function() m:set_param("nope", 1) end), "unknown parameter")
    assert(not pcall(function() m:animate({ initial = "x", states = { a = "idle" } }) end), "unknown state")
    assert(not pcall(function() m:animate({ initial = "a", states = { a = "dance" } }) end), "unknown clip")

    -- A masked additive layer plays over the state machine and restores the arm when removed.
    local marker_count = 0
    local grabbed = nil
    m:animation_events("reach", { { time = 0.5, name = "grab",
        payload = { damage = 10, surface = "gravel", loud = true, at = vec3(1, 2, 3) } } })
    local marker_listener = m:on("animation_event", function(name, clip, time, payload)
        if name == "grab" then
            marker_count += 1
            grabbed = payload
        end
    end)
    m:play_layer("arm", "reach", { loop = false, weight = 0.5, additive = true, mask = { "hand.R" } })
    wait(1.1)
    assert(math.abs(m:find("hand.R").z + 0.5) < 0.05, "masked additive arm")
    assert(m:animation_state() == "move", "base state machine keeps running")
    assert(marker_count == 1, "layer marker fires once")
    assert(grabbed ~= nil, "the marker carries its payload")
    assert(grabbed.damage == 10 and grabbed.surface == "gravel" and grabbed.loud == true, "payload values")
    assert(grabbed.at.x == 1 and grabbed.at.y == 2 and grabbed.at.z == 3, "a vector payload")
    marker_listener:off()
    local ok, err = pcall(function()
        m:animation_events("reach", { { time = 0.5, name = "grab", payload = { bad = {} } } })
    end)
    assert(not ok and string.find(tostring(err), "grab", 1, true), "the error names the marker: " .. tostring(err))
    assert(not pcall(function() m:play_layer("bad", "reach", { mask = { "unknown" } }) end))
    assert(m:stop_layer("arm") and not m:stop_layer("arm"))
    wait_frames(2)
    assert(math.abs(m:find("hand.R").z) < 0.05, "layer removal restores the arm")
    -- A layer fades in, its weight can be moved, and a fading stop removes it once the weight reaches 0.
    m:play_layer("arm", "reach", { loop = false, additive = true, mask = { "hand.R" }, fade = 1 })
    wait(0.5)
    local half = m:find("hand.R").z
    assert(half < -0.1 and half > -0.45, "a layer fading in is partly applied, z = " .. half)
    assert(m:set_layer_weight("arm", 0, 0), "the playing layer takes a new weight")
    wait_frames(2)
    assert(math.abs(m:find("hand.R").z) < 0.05, "weight 0 removes its effect")
    assert(m:stop_layer("arm", 0.2), "a fading stop starts")
    wait(0.4)
    assert(not m:stop_layer("arm"), "the faded-out layer is gone")

    m:animate({ initial = "move", states = { move = { blend2d = {
        x = "side", y = "forward", { 0, 0, "idle" }, { 1, 0, "walk" }, { 0, 1, "reach" },
    } } } })
    m:set_param("side", 0.5)
    m:set_param("forward", 0.5)
    wait_frames(2)
    assert(m:is_playing("walk") and m:is_playing("reach"), "both axes contribute to the blend")
    assert(not pcall(function() m:animate({ states = { move = { blend2d = {
        x = "side", y = "forward", { 0, 0, "idle" }, { 0, 0, "walk" },
    } } }, initial = "move" }) end), "duplicate blend samples rejected")

    -- Root motion: the hand of "reach" moves 1 unit to -Z in a second.
    m:root_motion("hand.R")
    m:play("reach", { loop = false, fade = 0 })
    wait(1.3)
    assert(math.abs(m.z + 1) < 0.1, "root motion moved the object, z = " .. m.z)
    assert(math.abs(m:find("hand.R").z) < 0.05, "and not the bone")
    m:root_motion(nil)
    m:stop(0)

    -- IK: spine -> hand.R has two bones only with root; the head looks at a point.
    local target = m.position + vec3(0.5, 1.5, 0)
    m:ik("arm", { upper = "root", lower = "spine", tip = "hand.R", target = target })
    wait_frames(2)
    assert(distance(m:find("hand.R"):world_position(), target) < 0.02, "ik reaches its target")
    m:ik("arm", nil)
    m:ik("head", { bone = "head", target = m.position + vec3(50, 2.1, 0) })
    wait_frames(2)
    assert(m:find("head"):forward().x > 0.9, "the head looks right")
    m:ik("head", nil)
    wait_frames(2)
    assert(m:find("head"):forward().z < -0.99, "and back")
    assert(not pcall(function() m:ik("x", { bone = "tail", target = target }) end), "unknown bone")

    -- A model that comes out of scene text is animated again.
    m:stop(0)
    local text = scene.snapshot()
    scene.restore(text)
    local back = find("machine")
    assert(back ~= nil and #back:animations() == 3, "animations after a restore")
    back:play("walk")
    wait(0.5)
    assert(back:is_playing("walk"))
    back:destroy()
end

function start()
    -- gamepads (none in tests) and mixer buses
    assert(input.pads() == 0 and input.pad_name() == nil)
    assert(not input.pad_down("a") and not input.pad_pressed("start", 2))
    assert(not pcall(function() sound.play("missing.wav", { hrtf = true }) end), "HRTF needs a position")
    assert(input.pad_axis("left_x") == 0)
    local sx, sy = input.pad_stick("right")
    assert(sx == 0 and sy == 0)
    assert(not pcall(input.pad_down, "triangle"))
    local music = sound.bus("music")
    assert(music.volume == 1 and not music.paused and music.name == "music")
    music:set_volume(0.3, 1)
    assert(math.abs(sound.bus("music").volume - 0.3) < 1e-6)
    music.paused = true
    assert(sound.bus("music").paused)
    music:resume()
    music:stop(0.5)
    assert(not pcall(sound.bus, ""))

    -- save
    assert(save.get("x", 5) == 5)
    save.set("x", { a = 1, list = { 1, 2, 3 }, v = vec3(1, 2, 3), s = "hi", b = true })
    local x = save.get("x")
    assert(x.a == 1 and #x.list == 3 and x.list[3] == 3 and x.v.y == 2 and x.s == "hi" and x.b == true, "save roundtrip")
    assert(save.has("x"))
    save.delete("x")
    assert(not save.has("x") and save.path() == nil)
    assert(not pcall(save.set, "f", function() end), "functions cannot be saved")
    save.set("gaps", { [1] = "a", [3] = "b", [10.5] = "c", name = "d", inner = { [-2] = true } })
    local gaps = save.get("gaps")
    assert(gaps[1] == "a" and gaps[3] == "b" and gaps[10.5] == "c" and gaps.name == "d", "number keys stay numbers")
    assert(gaps["1"] == nil and gaps.inner[-2] == true, "and are not texts")
    save.set("marks", { ["$pairs"] = { { 1, 2 } } })
    assert(save.get("marks")["$pairs"][1][2] == 2, "a table that looks like the marks of the file")
    save.set("marks", { ["$vec"] = { 1, 2, 3 } })
    assert(type(save.get("marks")) == "table", "not a vector")
    save.set("texts", { ["1"] = "a" })
    assert(save.get("texts")["1"] == "a" and save.get("texts")[1] == nil, "text keys stay texts")
    assert(not pcall(save.set, "n", vec3(0, 0, 0) / 0), "NaN in a vector")
    save.clear()

    -- models
    do
        local kit = Model.load(FIGURE)
        local one = spawn(kit, "red")
        local ok, err = pcall(function() kit:free() end)
        assert(not ok and string.find(tostring(err), "still use"), "in use: " .. tostring(err))
        one:destroy()
        kit:free()
        assert(not pcall(function() kit:free() end), "freed already")
        assert(not pcall(spawn, kit), "a freed model cannot be spawned")
        assert(#Model.load(FIGURE).animations == 3, "loaded again")
        local t = Texture.solid("red")
        t:free()
        assert(tostring(Texture.solid("red")) ~= tostring(t), "a freed texture is made again")
    end
    local m = Model.load(FIGURE)
    assert(#m.animations == 3, "clip count " .. #m.animations)
    assert(m:duration("walk") > 1)
    assert(m.size.y > 2.3, "model size")
    do
        -- one table for several spawns of one node: `node` stays in it
        local props = { node = "head", position = vec3(-5, 0, 0) }
        local a = spawn(m, props)
        assert(props.node == "head", "the caller's table was changed")
        local b = spawn(m, props)
        assert(#b:children() == #a:children(), "the second spawn made the whole model")
        a:destroy()
        b:destroy()
        -- a destroyed object says so instead of answering as if it were idle
        for name, call in {
            stop = function() b:stop() end, is_playing = function() return b:is_playing() end,
            find = function() return b:find("head") end, children = function() return b:children() end,
            paint = function() b:paint("red") end, emit = function() b:emit("hit") end,
            after = function() b:after(1, function() end) end,
        } do
            local ok, err = pcall(call)
            assert(not ok and string.find(tostring(err), "destroyed"), name .. ": " .. tostring(err))
        end
    end
    local f = spawn(m, "black", { position = vec3(1, 0, 0) })
    local head = f:find("head")
    assert(head, "head bone")
    local y0 = head:world_position().y
    assert(y0 > 2 and y0 < 2.3, "head y " .. y0)
    f:play("reach", { loop = false, fade = 0, speed = 4 })
    wait(0.6)
    assert(not f:is_playing("reach"), "one-shot finished")
    local hp = f:find("hand.R"):world_position()
    assert(hp.z < -0.5, "hand reached forward, z " .. hp.z)
    local lo = f:find("body"):bounds()
    assert(lo.z < -0.8, "skinned bounds follow the pose " .. lo.z)
    f:play("walk")
    wait(0.1)
    assert(f:animation() == "walk" and f:is_playing(), "walk playing")
    f:set_animation_speed(0)
    local t = f:animation_time()
    wait(0.1)
    assert(f:animation_time() == t, "frozen")
    assert(not pcall(function() f:play("dance") end), "unknown clip errors")
    f:paint("red")
    assert(f:find("body").color.r > 0.8)
    f:destroy()
    local g = spawn(FIGURE, { name = "g" })
    assert(g.name == "g" and g:find("foot.L"))

    -- tween
    local box = spawn(Mesh.cube(), "red")
    local done = false
    tween(box, { position = vec3(0, 2, 0), color = "#00ff00" }, 0.25, { ease = "linear", done = function() done = true end })
    wait(0.4)
    assert(done and math.abs(box.y - 2) < 1e-3, "tween y " .. box.y)
    assert(box.color.g > 0.99, "color tween")
    local h = tween(box, { x = 5 }, 1)
    wait(0.1)
    h:cancel()
    local bx = box.x
    wait(0.1)
    assert(box.x == bx and bx > 0, "cancel")
    assert(not pcall(tween, box, { x = 1 }, 1, "wobble"), "unknown ease errors")

    -- character controller
    spawn(Mesh.box(20, 1, 20), "gray", { position = vec3(0, -0.5, 0), body = "static" })
    spawn(Mesh.box(1, 3, 6), "gray", { position = vec3(3, 1.5, 0), body = "static" })
    local hero = group({ position = vec3(0, 1.5, 0), body = { type = "kinematic", shape = "capsule", radius = 0.3, height = 1.8 } })
    wait_frames(2)
    local grounded = false
    for _ = 1, 150 do
        local _, gr = hero:move(vec3(4, -5, 0) * time.dt)
        grounded = gr
        wait_frames(1)
    end
    assert(grounded, "grounded")
    assert(hero.x < 2.55 and hero.x > 1.9, "blocked by the wall, x " .. hero.x)
    assert(hero.y > 0.7 and hero.y < 1.4, "standing on the floor, y " .. hero.y)
    assert(not pcall(function() box:move(vec3(1, 0, 0)) end), "move needs a body")

    window.title = "x"
    assert(window.title == "x" and window.fullscreen == false)
    check_state_machine_ik_and_root_motion()
    quit()
end
