local function fails_with(fn, message)
    local ok, err = pcall(fn)
    assert(not ok and string.find(tostring(err), message, 1, true), tostring(err))
end

local down = vec3(0, -1, 0)

local function check_bridge(bridge)
    local left = raycast(vec3(-2, 4, 0), down, 10)
    assert(left and left.object == bridge, "the left part is present")
    local right = raycast(vec3(2.6, 4, 0), down, 10)
    assert(right and right.object == bridge, "the right part is rotated")
    assert(raycast(vec3(0, 4, 0), down, 10) == nil, "nothing closes the gap")
end

function start()
    local bridge = group({ name = "Bridge", body = {
        type = "static", colliders = {
            { position = vec3(-2, 0, 0), size = 1 },
            { position = vec3(2, 0, 0), shape = "cylinder", radius = 0.25, height = 1.6, rotation = vec3(0, 0, math.pi / 2) },
        },
    } })
    check_bridge(bridge)
    local saved = scene.snapshot()
    assert(string.find(saved, "colliders = [", 1, true), saved)
    assert(string.find(saved, "rotation = [0, 0, 90]", 1, true), saved)
    scene.restore(saved)
    assert(find("Bridge") ~= bridge, "the restored object is a new handle")
    bridge = find("Bridge")
    check_bridge(bridge)
    assert(scene.snapshot() == saved, "round trip does not change the scene text")

    fails_with(function() bridge:add_body({ colliders = { [2] = {} } }) end, "dense array")
    fails_with(function() bridge:add_body({ colliders = { other = {} } }) end, "dense array")
    fails_with(function() bridge:add_body({ colliders = { false } }) end, "colliders[1]: expected a collider part table")
    fails_with(function() bridge:add_body({ colliders = { { raduis = 1 } } }) end, "colliders[1]: unknown key 'raduis'")
    fails_with(function() bridge:add_body({ colliders = { { shape = "sphere", height = 1 } } }) end, "[1].height")
    fails_with(function() bridge:add_body({ colliders = { { shape = "auto", size = 1 } } }) end, "[1].size")
    fails_with(function() bridge:add_body({ colliders = { { shape = "sphere", radius = 0 } } }) end, "[1].radius")
    check_bridge(bridge)

    local wall = group({ position = vec3(0, 1, 10), body = { type = "static", colliders = { { size = vec3(1, 4, 4) } } } })
    local hero = group({ position = vec3(-4, 1, 10), body = { type = "kinematic", colliders = {
        { shape = "sphere", radius = 0.4, position = vec3(2, 0, 0) },
        { shape = "sphere", radius = 0.4, position = vec3(-1, 0, 0) },
    } } })
    local moved, grounded = hero:move(vec3(5, 0, 0), { step_height = 0, snap = 0, slide = false })
    assert(moved.x > 0.9 and moved.x < 1.15 and not grounded, "the leading part hits the wall: " .. tostring(moved))
    assert(raycast(vec3(0, 6, 10), down, 10).object == wall)
    fails_with(function() hero:move(vec3(1, 0, 0), { up = vec3(0, 0, 0) }) end, "up must be a nonzero vector")
    fails_with(function() hero:move(vec3(1, 0, 0), { max_slope = 3 }) end, "expected radians between 0 and pi/2")
    quit()
end
