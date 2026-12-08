-- tiledmap: a 2D game drawn with draw.* only. Coordinates are virtual pixels: origin top-left, Y down.
-- Run:   spark .          (saving any file reloads the game instantly)
-- Ship:  spark build .    (one .exe with everything inside)

local SPEED = 420
local player = { x = 640, y = 560, size = 40 }
local score = 0
local coin = { x = 300, y = 300, r = 14 }

local function move_coin()
    coin.x = 60 + math.random() * (screen.width - 120)
    coin.y = 60 + math.random() * (screen.height - 200)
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
end

function render()
    draw.rect(player.x, player.y, player.size, player.size, "#5ad1ff", { align = "center" })
    draw.circle(coin.x, coin.y, coin.r, "#ffd34d")
    draw.text("Coins: " .. score, 20, 20, { size = 32, shadow = true })
end
