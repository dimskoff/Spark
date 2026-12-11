-- Reference solution (evaluator only): top-down shooter. One enemy named 'enemy' chases the player; killing it
-- drops a pickup that is taken up and heals the player. The HP is published with save.set("hp", n) when it changes.

local SPEED, BULLET_SPEED, ENEMY_SPEED = 260, 700, 110
local PLAYER_R, ENEMY_R = 18, 16

player = { x = 640, y = 360, r = PLAYER_R, hp = 5 }
bullets, pickups = {}, {}
local foe = nil

local function publish()
    save.set("hp", player.hp)
end

local function heal()
    player.hp = player.hp + 1
    publish()
end

function start()
    player = { x = 640, y = 360, r = PLAYER_R, hp = 5 }
    bullets, pickups = {}, {}
    publish()
    foe = group({ name = "enemy", position = vec3(320, 360, 0) })
end

function update(dt)
    local mx = (input.down("d") and 1 or 0) - (input.down("a") and 1 or 0)
    local my = (input.down("s") and 1 or 0) - (input.down("w") and 1 or 0)
    local ml = math.sqrt(mx * mx + my * my)
    if ml > 0 then
        player.x = math.clamp(player.x + mx / ml * SPEED * dt, 0, screen.width)
        player.y = math.clamp(player.y + my / ml * SPEED * dt, 0, screen.height)
    end

    if input.mouse_pressed("left") then
        local ax, ay = input.mouse()
        local dx, dy = ax - player.x, ay - player.y
        local dl = math.max(math.sqrt(dx * dx + dy * dy), 0.001)
        table.insert(bullets, { x = player.x, y = player.y, vx = dx / dl * BULLET_SPEED, vy = dy / dl * BULLET_SPEED, life = 1.4 })
    end

    if foe and foe:exists() then
        local tx, ty = player.x - foe.x, player.y - foe.y
        local tl = math.max(math.sqrt(tx * tx + ty * ty), 0.001)
        -- it chases, but it never damages the player: the prompt only asks for the healing drop
        foe.position = vec3(foe.x + tx / tl * ENEMY_SPEED * dt, foe.y + ty / tl * ENEMY_SPEED * dt, 0)
    end

    for i = #bullets, 1, -1 do
        local b = bullets[i]
        b.x += b.vx * dt
        b.y += b.vy * dt
        b.life -= dt
        local dead = b.life <= 0
        if foe and foe:exists() then
            local ex, ey = foe.x, foe.y
            if (b.x - ex) ^ 2 + (b.y - ey) ^ 2 < (ENEMY_R + 6) ^ 2 then
                dead = true
                local drop = foe.position
                foe:destroy()
                foe = nil
                table.insert(pickups, group({ name = "pickup", position = drop }))
            end
        end
        if dead then table.remove(bullets, i) end
    end

    for i = #pickups, 1, -1 do
        local pk = pickups[i]
        local tx, ty = player.x - pk.x, player.y - pk.y
        local tl = math.max(math.sqrt(tx * tx + ty * ty), 0.001)
        pk.position = vec3(pk.x + tx / tl * 260 * dt, pk.y + ty / tl * 260 * dt, 0)
        if tl < 24 then
            pk:destroy()
            table.remove(pickups, i)
            heal()
        end
    end
end

function render()
    for _, pk in pickups do draw.circle(pk.x, pk.y, 10, "#7bd88f") end
    for _, b in bullets do draw.circle(b.x, b.y, 4, "#ffe08a") end
    if foe and foe:exists() then draw.circle(foe.x, foe.y, ENEMY_R, "#e05a5a") end
    draw.circle(player.x, player.y, player.r, "#5ad1ff")
    draw.text("HP: " .. player.hp, 20, 20, { size = 30, shadow = true })
    draw.text("WASD - move, click - shoot", 20, 60, { size = 18, color = "#ffffffaa" })
end
