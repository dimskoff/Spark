-- Reference solution (evaluator only): the 2D coin collector with ten coin objects named 'coin', a player
-- object named 'player', and a "Score: n" HUD.

local SPEED = 420
local PLAYER_SIZE, COIN_R = 40, 14
local COIN_COUNT = 10
player = nil -- the scene object named 'player'
local coins, score = {}, 0

local function spot(i)
    local x = 120 + ((i - 1) % 5) * 240
    local y = 180 + math.floor((i - 1) / 5) * 300
    return vec3(x, y, 0)
end

function start()
    player = group({ name = "player", position = vec3(640, 620, 0) })
    coins, score = {}, 0
    for i = 1, COIN_COUNT do
        coins[i] = group({ name = "coin", position = spot(i) })
    end
end

function update(dt)
    local dx, dy = 0, 0
    if input.down("a") or input.down("left") then dx -= 1 end
    if input.down("d") or input.down("right") then dx += 1 end
    if input.down("w") or input.down("up") then dy -= 1 end
    if input.down("s") or input.down("down") then dy += 1 end
    dx += input.pad_axis("left_x")
    dy -= input.pad_axis("left_y")
    if dx ~= 0 or dy ~= 0 then
        local len = math.max(math.sqrt(dx * dx + dy * dy), 0.001)
        player.position = vec3(
            math.clamp(player.position.x + dx / len * SPEED * dt, 0, screen.width),
            math.clamp(player.position.y + dy / len * SPEED * dt, 0, screen.height),
            0)
    end
    for i = #coins, 1, -1 do
        local c = coins[i]
        if c:exists() then
            local ox, oy = player.position.x - c.position.x, player.position.y - c.position.y
            if ox * ox + oy * oy < (PLAYER_SIZE * 0.5 + COIN_R) ^ 2 then
                c:destroy()
                score += 1
                table.remove(coins, i)
            end
        end
    end
end

function render()
    for _, c in coins do
        if c:exists() then draw.circle(c.position.x, c.position.y, COIN_R, "#ffd34d") end
    end
    draw.rect(player.position.x, player.position.y, PLAYER_SIZE, PLAYER_SIZE, "#5ad1ff", { align = "center" })
    draw.text("Score: " .. score, 20, 20, { size = 32, shadow = true })
    draw.text("WASD / arrows / left stick - move, collect every coin", 20, 62, { size = 18, color = "#ffffffaa" })
end
