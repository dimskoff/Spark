-- Navigation contract: carving obstacles, painted area prices, runtime links and their traversal event.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

function start()
    spawn(Mesh.box(20, 1, 20), "#536f55", { position = vec3(0, -0.5, 0), body = "static" })
    -- A wall across the whole bake splits it into two islands until a runtime link joins them.
    spawn(Mesh.box(1, 3, 18), "#986e53", { position = vec3(0, 1.5, 0), body = "static" })
    local count = nav.bake({ min = vec3(-9, -1, -9), max = vec3(9, 4, 9), cell = 0.5, radius = 0.35, height = 1.8 })
    expect(count > 0, "navigation surface is empty")
    expect(nav.path(vec3(-6, 0, 0), vec3(6, 0, 0)) == nil, "the wall keeps the islands apart")

    -- Dynamic obstacles: steering-only and carving, plus the unknown-key error.
    local crate = spawn(Mesh.cube(1), "#b08a52", { position = vec3(3, 0.5, 5) })
    expect(nav.obstacle(crate, { radius = 0.2 }), "a dynamic obstacle is registered")
    expect(nav.obstacle(crate, { carve = true, pad = 0.3 }), "pad is accepted as the clearance")
    expect(not pcall(function() return nav.obstacle(crate, { smell = 1 }) end), "unknown obstacle options error")
    expect(nav.unobstacle(crate), "a dynamic obstacle is removed")
    expect(not nav.unobstacle(crate), "removing it again reports false")

    -- Painted areas: a mark then a price, and an unknown name.
    expect(nav.mark("mud", vec3(-2, -1, 2), vec3(2, 1, 8)), "a volume is painted")
    expect(nav.area("mud", 25), "a painted area is priced")
    expect(not nav.area("lava", 2), "an unpainted area has no price")
    expect(not pcall(function() return nav.area("mud", 0) end), "a price below 0.01 is an error")
    expect(not pcall(function() return nav.area("mud", 1001) end), "a price above 1000 is an error")

    -- Runtime link: refuse a degenerate one, then join the islands and report the crossing.
    expect(not pcall(function() return nav.link(vec3(-1, 0, 0), vec3(-1, 0, 0)) end), "a zero-length link errors")
    expect(not pcall(function() return nav.link(vec3(100, 100, 100), vec3(0, 0.2, 0)) end),
        "an anchor off the baked surface errors")
    local crossed = nil
    local link = nav.link(vec3(-1, 0, 0), vec3(1, 0, 0), {
        bidirectional = true,
        cost = 1,
        on_traverse = function(object, handle)
            crossed = { object = object, handle = handle }
        end,
    })
    expect(type(link) == "number", "nav.link returns a handle")

    local walker = spawn(Mesh.cube(0.7), "#ffce73", { position = vec3(-6, 0.35, 0) })
    expect(nav.go(walker, vec3(6, 0, 0), { max_speed = 4, radius = 0.35, stop = 0.2, avoidance_priority = 0.3 }),
        "the linked route is walkable")
    for _ = 1, 600 do
        if nav.arrived(walker) then
            break
        end
        wait_frames(1)
    end
    expect(nav.arrived(walker), "the walker reaches the far island")
    expect(crossed ~= nil and crossed.handle == link and crossed.object == walker, "on_traverse names the walker and the link")
    expect(distance(walker.position, vec3(6, 0, 0)) < 0.8, "the walker stands at the far target")

    expect(nav.unlink(link), "the runtime link is removed")
    expect(not nav.unlink(link), "unlinking it again reports false")

    print("nav contract ok")
    quit()
end
