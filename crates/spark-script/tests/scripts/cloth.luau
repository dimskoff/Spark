-- Cloth contract: attach a deterministic Verlet grid, read its particles, steer it and detach.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

local function finite(v)
    return v.x == v.x and v.y == v.y and v.z == v.z
        and math.abs(v.x) < math.huge and math.abs(v.y) < math.huge and math.abs(v.z) < math.huge
end

function start()
    spawn(Mesh.plane(60, 60), "gray", { position = vec3(0, 0, 0), body = "static" })

    local flag = spawn(Mesh.plane(1, 1), "red", { position = vec3(0, 2, 0) })
    local h = cloth.attach(flag, {
        width = 1,
        height = 1,
        columns = 8,
        rows = 6,
        pin = "top",
        wind = vec3(2, 0, 0),
        gust = 0.3,
    })
    expect(#h.particles == 8 * 6, "one particle per grid point, got " .. #h.particles)
    -- `cloth.of` is the same handle for the same cloth, so equality works.
    expect(cloth.of(flag) == h, "cloth.of returns the attached handle")
    expect(cloth.of(flag) == cloth.of(flag), "cloth.of is stable across calls")
    for i = 1, #h.particles do
        expect(finite(h.particles[i]), "particle " .. i .. " is finite")
        -- The solver writes world-space positions; the top row hangs around y = 2.5.
        expect(math.abs(h.particles[i].y) < 10, "particle " .. i .. " stays near the scene, y = " .. h.particles[i].y)
    end

    wait(1)
    local lowest = math.huge
    for i = 1, #h.particles do
        expect(finite(h.particles[i]), "particle " .. i .. " stays finite after a second")
        lowest = math.min(lowest, h.particles[i].y)
    end
    expect(lowest < 1.6, "gravity pulls the free rows down, lowest y = " .. lowest)

    -- Writable wind and gust; gust never goes negative.
    h.wind = vec3(3, 0, 0)
    expect(h.wind.x == 3, "wind is writable, got " .. h.wind.x)
    h.gust = -5
    expect(h.gust == 0, "gust clamps to 0, got " .. h.gust)

    -- Pins are grid operations: valid coordinates change the cloth, invalid ones answer false.
    expect(h:pin(3, 4, true) == true, "a particle inside the grid pins")
    expect(h:pin(99, 99, true) == false, "a particle outside the grid is rejected")
    h:reset()
    for i = 1, #h.particles do
        expect(finite(h.particles[i]), "reset keeps particle " .. i .. " finite")
    end

    -- Object and sphere colliders are both accepted.
    local ball = spawn(Mesh.sphere(1), "blue", { position = vec3(0, 1.8, 0) })
    local curtain = spawn(Mesh.plane(1, 1), "green", { position = vec3(0, 2, 0) })
    local c = cloth.attach(curtain, {
        columns = 6,
        rows = 6,
        pin = "left",
        colliders = { ball, { center = vec3(1, 1, 0), radius = 0.5 } },
    })
    expect(#c.particles == 36, "the collider cloth has its own grid")
    wait_frames(2)
    for i = 1, #c.particles do
        expect(finite(c.particles[i]), "collider cloth particle " .. i .. " is finite")
    end

    -- Unknown keys, wrong ranges and bad pin coordinates are errors, not silent defaults.
    local plain = spawn(Mesh.plane(1, 1))
    expect(not pcall(function()
        return cloth.attach(plain, { nope = 1 })
    end), "an unknown key errors")
    expect(not pcall(function()
        return cloth.attach(spawn(Mesh.plane(1, 1)), { columns = 1 })
    end), "a grid below 2 columns errors")
    expect(not pcall(function()
        return cloth.attach(spawn(Mesh.plane(1, 1)), { pin = "middle" })
    end), "an unknown pin word errors")
    expect(not pcall(function()
        return cloth.attach(spawn(Mesh.plane(1, 1)), { columns = 4, rows = 4, pin = { { col = 9, row = 9 } } })
    end), "a pin outside the grid errors")

    -- Detach removes the component; the handle then raises a stale-handle error.
    h:detach()
    expect(not pcall(function()
        return h.wind
    end), "a detached handle raises an error")
    expect(not pcall(function()
        return h.particles
    end), "particles on a detached handle are an error")

    print("cloth contract ok")
    quit()
end
