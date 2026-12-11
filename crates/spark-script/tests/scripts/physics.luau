-- Physics + sound contract. Runs headless with the rapier backend and no audio backend.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

local function near(a, b, eps)
    return math.abs(a - b) < (eps or 0.05)
end

local function check_landing()
    expect(physics.gravity.y < -9, "default gravity")
    local ground = spawn(Mesh.plane(40, 40), "gray", { name = "ground", body = "static" })
    expect(ground.body == "static", "body getter")
    local box = spawn(Mesh.cube(), "orange", { name = "box", position = vec3(0, 4, 0), body = "dynamic" })
    local hits, global_hits, speed = 0, 0, 0
    box:on("collision", function(other, info)
        if other == ground then
            hits += 1
            speed = math.max(speed, info.speed)
        end
    end)
    local off = on("collision", function(a, b, info)
        global_hits += 1
    end)
    wait(2)
    off:off()
    expect(near(box.y, 0.5), "box landed on the ground, y = " .. box.y)
    expect(hits >= 1, "obj:on('collision') fired")
    expect(global_hits >= 1, "global on('collision') fired")
    expect(speed > 3, "impact speed reported, got " .. speed)
    expect(box.velocity.y > -0.1, "box is at rest")

    local hit = raycast(vec3(0, 10, 0), vec3(0, -1, 0))
    expect(hit ~= nil and hit.object == box, "raycast hits the box")
    expect(near(hit.point.y, 1) and near(hit.distance, 9) and near(hit.normal.y, 1), "raycast point / distance / normal")
    local hit2 = raycast(vec3(0, 10, 0), vec3(0, -1, 0), 100, { ignore = box })
    expect(hit2 ~= nil and hit2.object == ground, "raycast ignore")
    expect(raycast(vec3(0, 10, 0), vec3(0, 1, 0), 100) == nil, "raycast miss")

    -- pick: rendered triangles, no colliders needed
    local p = pick(vec3(0, 10, 0), vec3(0, -1, 0))
    expect(p ~= nil and p.object == box, "pick hits the box")
    expect(near(p.point.y, 1, 0.05) and near(p.normal.y, 1) and near(p.distance, 9, 0.05), "pick point / normal / distance")
    expect(pick(vec3(0, 10, 0), vec3(0, -1, 0), 100, { ignore = box }).object == ground, "pick ignore")
    local deco = spawn(Mesh.cube(0.5), "red", { position = vec3(8, 1, 0) })
    local knob = spawn(Mesh.sphere(0.1), "white", { parent = deco, position = vec3(0, 0, 0.3) })
    local pk = pick(vec3(8, 1, 5), vec3(0, 0, -1))
    expect(pk ~= nil and pk.object == knob, "pick finds child mesh first")
    expect(pick(vec3(8, 1, 5), vec3(0, 0, -1), 100, { ignore = deco }) == nil, "pick ignore skips children")
    expect(pick(vec3(8, 1, 5), vec3(0, 0, -1), 4) == nil, "pick max distance")
    deco.visible = false
    expect(pick(vec3(8, 1, 5), vec3(0, 0, -1)) == nil, "pick skips hidden")
    deco:destroy()
    return ground, box
end

local function check_velocity_and_impulse()
    local ball = spawn(Mesh.sphere(0.5), "white", {
        position = vec3(5, 3, 0),
        body = { type = "dynamic", gravity_scale = 0 },
    })
    ball.velocity = vec3(0, 0, 2)
    wait(1)
    expect(near(ball.z, 2, 0.15), "velocity moves the ball, z = " .. ball.z)
    ball.velocity = vec3(0, 0, 0)
    wait_frames(1)
    ball:impulse(vec3(1, 0, 0))
    wait_frames(2)
    expect(ball.velocity.x > 0.1, "impulse changes velocity")
    -- Teleport: moving a body by hand moves the simulated body.
    ball.position = vec3(8, 3, 0)
    ball.velocity = vec3(0, 0, 0)
    wait_frames(2)
    expect(near(ball.x, 8, 0.1), "teleport sticks, x = " .. ball.x)
    ball:destroy()
end

local function check_sensor()
    local zone = spawn(Mesh.cube(2), "green", { position = vec3(-5, 2, 0), body = { type = "static", sensor = true } })
    expect(zone.sensor, "sensor getter")
    local entered, left = false, false
    zone:on("collision", function(other, info)
        expect(info.sensor, "sensor flag in info")
        entered = true
    end)
    zone:on("collision_end", function()
        left = true
    end)
    local faller = spawn(Mesh.cube(0.5), "red", { position = vec3(-5, 6, 0), body = { mass = 2, bounciness = 0 } })
    expect(faller.mass == 2, "mass getter")
    wait_until(function()
        return left
    end, 3)
    expect(entered and left, "sensor enter / leave")
end

local function check_kinematic_and_gravity()
    local platform = spawn(Mesh.box(2, 0.2, 2), "blue", { position = vec3(10, 1, 0), body = "kinematic" })
    local rider = spawn(Mesh.cube(0.5), "yellow", { position = vec3(10, 1.5, 0), body = "dynamic" })
    wait(0.5)
    for i = 1, 30 do
        platform.y += 0.02
        wait_frames(1)
    end
    expect(rider.y > 1.6, "kinematic platform lifts the rider, y = " .. rider.y)

    physics.gravity = vec3(0, 5, 0)
    wait(0.5)
    expect(rider.velocity.y > 0.5, "reversed gravity")
    physics.gravity = vec3(0, -9.81, 0)
    rider:remove_body()
    expect(rider.body == nil, "remove_body")
end

local function check_errors()
    expect(not pcall(function()
        spawn(Mesh.cube(), "red", { body = "flying" })
    end), "bad body type errors")
    expect(not pcall(function()
        spawn(Mesh.cube(), "red", { body = { shape = "donut" } })
    end), "bad shape errors")
    expect(not pcall(function()
        spawn(Mesh.cube(), "red", { body = { wings = 2 } })
    end), "unknown body key errors")
    local plain = spawn(Mesh.cube(), "red", { position = vec3(0, -50, 0) })
    expect(not pcall(function()
        plain:impulse(vec3(1, 0, 0))
    end), "impulse without a body errors")
    plain:add_body({ shape = "sphere", radius = 0.3 })
    expect(plain.body == "dynamic", "add_body")
    plain:destroy()
end

local function check_sound()
    expect(not pcall(function()
        sound.play("missing.wav")
    end), "missing sound file errors")
    expect(not pcall(function()
        sound.play("physics.luau", { loudness = 2 })
    end), "unknown play option errors")
    expect(sound.enabled() == false, "no audio backend in tests")
    expect(sound.volume == 1, "master volume default")
    sound.volume = 0.5
    expect(sound.volume == 0.5, "master volume set")
    -- Any existing file is accepted by the API; without a backend it never plays.
    local s = sound.play("physics.luau", { volume = 0.5, pitch = 1.2, loop = true })
    s:set_volume(0.2, 0.5)
    s:stop(0.1)
    expect(s.playing == false, "muted sound is not playing")
    local sfx = sound.bus("sfx")
    sfx:effects({ lowpass = 800, reverb = 0.4, room = 0.9 }, 0.5)
    sfx:effects({ lowpass = false })
    expect(not pcall(function() sfx:effects({ echo = 1 } :: any) end), "unknown effect")
    sound.play("physics.luau", { at = vec3(0, 0, 0), occlusion = true, bus = sfx })
    -- A 3D handle stays 3D after the frame that queued it; without a device the call is a no-op, not an error.
    local pos = sound.play("physics.luau", { at = vec3(1, 1, 0), loop = true, range = 10 })
    wait_frames(5)
    expect(pcall(function() pos:set_position(vec3(2, 1, 0)) end), "a 3D sound can be moved later without a device")
    pos:stop()
    -- A bus one letter away from one that exists is a typo; other names are new buses.
    local ok, err = pcall(function() sound.play("physics.luau", { bus = "sxf" }) end)
    expect(not ok and string.find(tostring(err), "did you mean 'sfx'", 1, true) ~= nil, "bus typo: " .. tostring(err))
    sound.bus("music")
    -- Impossible values are errors, not silence or a crash later.
    expect(not pcall(function() sound.play("physics.luau", { volume = -1 }) end), "negative volume")
    expect(not pcall(function() sound.play("physics.luau", { pitch = 0 }) end), "zero pitch")
    expect(not pcall(function() sound.play("physics.luau", { pan = 3 }) end), "pan beyond -1..1")
    expect(not pcall(function() s:set_volume(0.5, -2) end), "negative fade")
    sound.stop_all()
end

local function check_layers_queries_and_joints()
    local a = spawn(Mesh.sphere(0.5), "white", { position = vec3(0, 20, 20), body = { type = "static", layer = "a" } })
    local b = spawn(Mesh.sphere(0.5), "white", { position = vec3(0, 18, 20), body = { type = "static", sensor = true } })
    expect(a.layer == "a" and b.layer == "default", "layer getter")
    wait_frames(2)
    local from, down = vec3(0, 25, 20), vec3(0, -1, 0)
    expect(raycast(from, down, 100, { layers = "a" }).object == a, "raycast layers")
    local ok, err = pcall(function() raycast(from, down, 4.6, { layers = { "aa" } }) end)
    expect(not ok and string.find(tostring(err), "did you mean 'a'", 1, true) ~= nil, "a query layer no body has is an error: " .. tostring(err))
    physics.layers_collide("ghosts", "a", false)
    expect(raycast(from, down, 4.6, { layers = { "ghosts" } }) == nil, "a layer named by layers_collide is known")
    -- 32 layers at most: the 33rd is refused instead of sharing a bit with another.
    local many = {}
    for i = 1, 40 do
        local ok2 = pcall(function()
            table.insert(many, spawn(Mesh.cube(), "white", { position = vec3(100 + i, 0, 0), body = { type = "static", layer = "l" .. i } }))
        end)
        if not ok2 then break end
    end
    expect(#many < 40 and #many >= 28, "the 33rd layer is an error, got " .. #many .. " bodies")
    for _, o in many do o:destroy() end
    local all = physics.raycast_all(from, down, 10, { sensors = true })
    expect(#all == 2 and all[1].object == a and all[2].object == b, "raycast_all sorted")
    expect(physics.overlap(1, vec3(0, 20, 20))[1] == a, "overlap sphere")
    expect(#physics.overlap(vec3(0.2, 0.2, 0.2), vec3(0, 24, 20)) == 0, "overlap box")
    local hit = physics.sweep({ shape = "capsule", radius = 0.3, height = 1 }, from, down, 100)
    expect(hit ~= nil and hit.object == a and near(hit.distance, 4), "sweep")
    b.layer = "a"
    wait_frames(2)
    expect(#physics.overlap(2, vec3(0, 19, 20), { layers = "a", sensors = true }) == 2, "layer setter")

    expect(physics.layers_collide("a", "default"), "collides by default")
    physics.layers_collide("a", "default", false)
    expect(not physics.layers_collide("default", "a"), "symmetric")

    local weight = spawn(Mesh.sphere(0.3), "red", { position = vec3(2, 20, 20), body = "dynamic" })
    local rope = physics.joint(a, weight, { type = "rope", length = 2 })
    wait(1)
    local far = vector.magnitude(weight.position - a.position)
    expect(far < 2.2, "rope holds, distance " .. far)
    expect(rope.alive, "alive")
    expect(not pcall(function() rope:set_motor(1) end), "a rope has no motor")
    weight:destroy()
    wait_frames(2)
    expect(not rope.alive and not rope:remove(), "gone with its object")

    local door = spawn(Mesh.box(1, 2, 0.1), "brown", { position = vec3(1, 20, 24), body = { type = "dynamic", gravity_scale = 0 } })
    local frame = spawn(Mesh.box(0.2, 2, 0.2), "gray", { position = vec3(0, 20, 24), body = "static" })
    local hinge = physics.joint(frame, door, { type = "hinge", anchor = frame, axis = vec3(0, 1, 0), limits = { min = -1, max = 1 }, motor = { speed = 1 } })
    wait(2)
    expect(near(math.abs(door.rotation.y), 1, 0.1), "stops at its limit, " .. door.rotation.y)
    expect(not pcall(function() hinge:set_motor(1, -5) end), "a negative motor force")
    hinge:set_motor(nil)
    expect(hinge:remove(), "remove")

    -- Slider: the motor drives only its own axis.
    local rail = spawn(Mesh.box(0.2, 0.2, 3), "gray", { position = vec3(-4, 20, 28), body = "static" })
    local cart = spawn(Mesh.cube(0.3), "blue", { position = vec3(-4, 20, 28), body = { type = "dynamic", gravity_scale = 0 } })
    local slider = physics.joint(rail, cart, {
        type = "slider", anchor = cart, axis = vec3(0, 0, 1), limits = { min = -2, max = 2 }, motor = { speed = 1, force = 100 },
    })
    wait(1)
    expect(cart.z - rail.z > 0.4 and near(cart.x, rail.x) and near(cart.y, rail.y), "slider axis: " .. tostring(cart.position))
    slider:remove()

    -- Ball: it turns but cannot translate.
    local post = spawn(Mesh.sphere(0.2), "gray", { position = vec3(0, 20, 32), body = "static" })
    local orb = spawn(Mesh.sphere(0.2), "white", { position = vec3(0, 20, 32), body = { type = "dynamic", gravity_scale = 0 } })
    local ball = physics.joint(post, orb, { type = "ball", anchor = post })
    orb:impulse(vec3(1, 0, 0))
    wait(0.5)
    expect(vector.magnitude(orb.position - post.position) < 0.1, "ball does not translate")
    ball:remove()

    -- Spring: the anchors meet at the rest length.
    local top = spawn(Mesh.sphere(0.2), "gray", { position = vec3(4, 20, 32), body = "static" })
    local weight = spawn(Mesh.sphere(0.2), "red", { position = vec3(4, 17, 32), body = { type = "dynamic", gravity_scale = 0 } })
    local spring = physics.joint(top, weight, { type = "spring", length = 1, stiffness = 300, damping = 20 })
    wait(2)
    local reach = vector.magnitude(weight.position - top.position)
    expect(math.abs(reach - 1) < 0.3, "spring pulls to its length: " .. reach)
    spring:remove()

    for _, bad in {
        { type = "glue" }, { wings = 1 }, { type = "ball", motor = { speed = 1 } }, { type = "hinge", limits = { min = 2, max = 1 } },
        -- `limits` takes `min`/`max`; the old positional pair still parses, any other key is a mistake
        { type = "hinge", limits = { lo = -1, hi = 1 } },
        { type = "rope", length = -1 },
        -- options of another type are mistakes, not ignored
        { type = "ball", limits = { -1, 1 } }, { type = "fixed", length = 1 }, { type = "rope", stiffness = 3 },
        { type = "hinge", motor = { speed = 1, power = 2 } }, { type = "ball", axis = vec3(0, 1, 0) },
    } do
        expect(not pcall(function() physics.joint(frame, door, bad :: any) end), "bad joint")
    end
    expect(not pcall(function() physics.overlap("ball" :: any, vec3(0, 0, 0)) end), "bad shape")
    expect(not pcall(function() raycast(from, down, 1, { layer = "a" } :: any) end), "unknown query option")
    expect(not pcall(function() raycast(from, down, 0 / 0) end), "NaN as max")
    expect(not pcall(function() physics.sweep(0.5, from, down, -1) end), "negative max")
    expect(not pcall(function() pick(from, down, 1, { ignor = a } :: any) end), "unknown pick option")
end

local function check_nav_and_particles()
    local floor = spawn(Mesh.box(20, 1, 20), "gray", { position = vec3(100, -0.5, 0), body = "static" })
    local wall = spawn(Mesh.box(1, 3, 12), "gray", { position = vec3(100, 1.5, -4), body = "static" })
    local roof = spawn(Mesh.box(4, 0.5, 4), "gray", { position = vec3(106, 3.5, 6), body = "static" })
    -- in the same frame: bodies are there for the grid
    local n = nav.bake({ min = vec3(90, -1, -10), max = vec3(110, 8, 10), cell = 0.5, radius = 0.4 })
    expect(n > 1200 and n < 1700, "walkable places: " .. n)
    local path = nav.path(vec3(95, 0, -5), vec3(105, 0, -5))
    expect(path ~= nil and #path >= 2, "around the wall")
    for _, p in path do
        expect(math.abs(p.x - 100) > 0.9 or p.z > 2.3, "no corner inside of the wall")
    end
    expect(near(nav.nearest(vec3(106, 4, 6)).y, 3.75), "on the roof")
    expect(near(nav.nearest(vec3(106, 0.2, 6)).y, 0), "and below it")
    expect(nav.path(vec3(95, 0, 0), vec3(106, 3.75, 6)) == nil, "no stairs to the roof")

    local guard = spawn(Mesh.cylinder(0.3, 1.8), "blue", { position = vec3(95, 0.95, -5),
        body = { type = "kinematic", shape = "capsule", radius = 0.3, height = 1.8 } })
    expect(nav.go(guard, vec3(105, 0, -5), { speed = 8 }), "there is a way")
    expect(nav.walking(guard) and not nav.arrived(guard), "walking")
    wait_until(function() return nav.arrived(guard) end, 8)
    expect(nav.arrived(guard) and near(guard.x, 105, 0.4) and near(guard.z, -5, 0.4), "arrived")
    expect(near(guard.y, 0.9, 0.15), "on the ground, y = " .. guard.y)
    expect(not nav.go(guard, vec3(500, 0, 0)), "no way")
    expect(not pcall(nav.bake, { size = 3 } :: any), "unknown option")
    for _, o in { floor, wall, roof, guard } do o:destroy() end

    local p = spawn(Mesh.cube(), "red", {}):particles({ rate = 60, life = { 0.5, 1 }, color = { "red", "#00000000" }, size = { 0.1, 1 }, shape = 2 })
    wait(0.5)
    expect(p.count > 10 and p.emitting, "particles: " .. p.count)
    p.emitting = false
    p:burst(5)
    wait(1.2)
    expect(p.count == 0, "all gone")
    expect(p:remove() and not p:remove(), "removed")
    expect(not pcall(function() spawn(Mesh.cube(), "red"):particles({ sparkle = 1 } :: any) end), "unknown key")
end

function start()
    local at = vec3(100, 2, 0)
    local origin = vec3(100, 10, 0)
    local down = vec3(0, -1, 0)
    local fresh = spawn(Mesh.cube(), "white", { position = at, body = "static" })
    local hit = raycast(origin, down)
    expect(hit ~= nil and hit.object == fresh, "raycast sees a new body before the first step")
    expect(physics.raycast_all(origin, down)[1].object == fresh, "raycast_all sees the new body")
    expect(physics.overlap(1, at)[1] == fresh, "overlap sees the new body")
    expect(physics.sweep(0.5, origin, down, 20).object == fresh, "sweep sees the new body")
    fresh.x += 5
    expect(raycast(origin, down) == nil, "raycast sees a static body move")
    fresh.x -= 5
    expect(raycast(origin, down).object == fresh, "raycast sees a static body return")
    fresh:destroy()
    expect(raycast(origin, down) == nil, "raycast drops destroyed bodies immediately")
    -- A water volume needs a real box with the surface inside it; a degenerate one is a mistake, not a feature.
    expect(not pcall(function() physics.water({ min = vec3(0, 0, 0), max = vec3(0, 0, 0), level = 0 }) end), "zero-size water errors")
    expect(not pcall(function() physics.water({ min = vec3(0, 0, 0), max = vec3(4, 5, 4), level = 8 }) end), "level above max.y errors")
    expect(not pcall(function() physics.water({ min = vec3(0, 0, 0), max = vec3(4, 5, 4), level = -1 }) end), "level below min.y errors")
    local pool = physics.water({ min = vec3(-2, 0, -2), max = vec3(2, 3, 2), level = 2 })
    expect(pool.alive and near(pool:height(0, 0), 2, 0.01), "a valid pool reports its surface")
    expect(pool:remove(), "the pool is removed")
    check_landing()
    check_velocity_and_impulse()
    check_sensor()
    check_kinematic_and_gravity()
    check_errors()
    check_layers_queries_and_joints()
    check_nav_and_particles()
    check_sound()
    print("physics contract ok")
    quit()
end
