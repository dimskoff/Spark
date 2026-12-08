-- Reference solution (evaluator only, never given to the agent): a small score game whose best five
-- runs are kept in save.get('best'), highest score first.
-- Press space to end the run; the run's score goes into the table.

local SPEED = 420
local player = { x = 640, y = 560, size = 40 }
local score = 0
local coin = { x = 640, y = 300, r = 14 }

local function move_coin()
    coin.x = 120 + math.random() * (screen.width - 240)
    coin.y = 120 + math.random() * (screen.height - 320)
end

local function best_table()
    local t = save.get("best", {})
    if type(t) ~= "table" then t = {} end
    return t
end

local function end_run()
    local best = best_table()
    best[#best + 1] = score
    table.sort(best, function(a, b) return a > b end)
    while #best > 5 do table.remove(best) end
    save.set("best", best)
    score = 0
    player.x, player.y = 640, 560
    move_coin()
end

function start()
    move_coin()
end

function update(dt)
    local dx, dy = 0, 0
    if input.down("a") or input.down("left") then dx -= 1 end
    if input.down("d") or input.down("right") then dx += 1 end
    if input.down("w") or input.down("up") then dy -= 1 end
    if input.down("s") or input.down("down") then dy += 1 end
    player.x = math.clamp(player.x + dx * SPEED * dt, 0, screen.width)
    player.y = math.clamp(player.y + dy * SPEED * dt, 0, screen.height)
    local ox, oy = player.x - coin.x, player.y - coin.y
    if ox * ox + oy * oy < (player.size * 0.5 + coin.r) ^ 2 then
        score += 1
        move_coin()
    end
    if input.pressed("space") then end_run() end
end

function render()
    draw.rect(player.x, player.y, player.size, player.size, "#5ad1ff", { align = "center" })
    draw.circle(coin.x, coin.y, coin.r, "#ffd34d")
    draw.text("Score: " .. score, 20, 20, { size = 32, shadow = true })
    local parts = {}
    local best = best_table()
    for i = 1, #best do parts[i] = tostring(best[i]) end
    draw.text("Best: " .. table.concat(parts, " "), 20, 62, { size = 24 })
    draw.text("space - end the run", 20, 96, { size = 18, color = "#ffffffaa" })
end
