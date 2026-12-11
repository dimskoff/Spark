-- A guard scenario on a baked nav surface: patrol, see the player, chase, lose him behind a wall, search the last
-- known position, then forget it.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

local guard, player, eyes, brain
local PATROL = { vec3(-5, 0, -3), vec3(-5, 0, 3) }
local CHASE_SPEED = 4
local PATROL_SPEED = 2

function start()
    spawn(Mesh.box(30, 1, 30), "#536f55", { position = vec3(0, -0.5, 0), body = "static" })
    spawn(Mesh.box(1, 3, 8), "#986e53", { position = vec3(0, 1.5, 0), body = "static" })

    -- Bake before the guard exists, so it is not an obstacle on its own surface.
    local places = nav.bake({ min = vec3(-10, -1, -10), max = vec3(10, 4, 10), cell = 0.5, radius = 0.3, height = 1.8 })
    expect(places > 0, "the nav surface is not empty")

    guard = spawn(Mesh.cube(0.6), "#c84a4a", {
        name = "Guard",
        position = vec3(-5, 0.9, -3),
        body = { type = "kinematic", shape = "capsule", radius = 0.3, height = 1.8 },
    })
    -- The player starts beyond the sight range: the guard has to patrol first.
    player = spawn(Mesh.cube(0.5), "#4a7ac8", { name = "Player", position = vec3(-5, 0.5, 14) })
    eyes = ai.perceive(guard, { sight = { range = 15, fov_deg = 120, targets = { player }, memory = 2 } })
    expect(ai.patrol(guard, {}) == nil, "an empty patrol list returns nil, not an error")

    brain = ai.tree({ "selector",
        { "sequence",
            { "condition", function() return eyes:sees(player) end },
            { "action", function(agent)
                if not ai.move_to(agent, player, CHASE_SPEED) then return "failure" end
                return "running"
            end },
        },
        { "sequence",
            { "condition", function() return eyes:last_known(player) ~= nil end },
            { "action", function(agent)
                local at = eyes:last_known(player)
                if at == nil or not ai.move_to(agent, at, PATROL_SPEED) then return "failure" end
                return "running"
            end },
        },
        { "action", function(agent)
            ai.patrol(agent, PATROL, PATROL_SPEED)
            return "running"
        end },
    })

    task(function()
        local z0 = guard.position.z
        wait(0.8)
        expect(guard.position.z > z0 + 0.3, "the guard patrols: " .. tostring(guard.position.z))

        -- The player steps into the open, inside the cone and the range.
        player.position = vec3(-5, 0.5, 6)
        local started = time.elapsed
        while not eyes:sees(player) and time.elapsed - started < 3 do wait(0.05) end
        expect(eyes:sees(player), "the guard sees the player")

        local before_chase = distance(guard:world_position(), player:world_position())
        wait(0.5)
        local after_chase = distance(guard:world_position(), player:world_position())
        expect(after_chase < before_chase - 0.2, "the guard chases: " .. before_chase .. " -> " .. after_chase)

        -- The player reaches the wall on the other side; it is out of sight but the guard remembers where he was.
        player.position = vec3(4, 0.5, 0)
        wait(0.05)
        expect(not eyes:sees(player), "the wall hides the player")
        local known = eyes:last_known(player)
        expect(known ~= nil, "the guard remembers the last known position")
        expect(distance(known, vec3(-5, 0.5, 6)) < 1, "the memory holds the position before the wall")

        local before_search = distance(guard:world_position(), known)
        wait(0.8)
        local after_search = distance(guard:world_position(), known)
        expect(after_search < before_search - 0.2, "the guard searches the last known position: " .. before_search .. " -> " .. after_search)

        -- The memory runs out and the guard goes back to its patrol.
        wait(1.5)
        expect(eyes:last_known(player) == nil, "the last known position decays")

        print("ai scenario ok")
        quit()
    end)
end

function update(dt)
    if guard ~= nil and guard:exists() then
        brain:tick(guard, dt)
    end
end
