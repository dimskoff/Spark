-- footsteps: a 2D game drawn with draw.* only. Coordinates are virtual pixels: origin top-left, Y down.
-- Run:   spark .          (saving any file reloads the game instantly)

local SPEED = 420
local player = { x = 640, y = 560, size = 40 }

function update(dt)
    local dx, dy = 0, 0
    if input.down("a") or input.down("left") then dx -= 1 end
    if input.down("d") or input.down("right") then dx += 1 end
    if input.down("w") or input.down("up") then dy -= 1 end
    if input.down("s") or input.down("down") then dy += 1 end
    player.x = math.clamp(player.x + dx * SPEED * dt, 0, screen.width)
    player.y = math.clamp(player.y + dy * SPEED * dt, 0, screen.height)
end

function render()
    draw.rect(player.x, player.y, player.size, player.size, "#5ad1ff", { align = "center" })
    draw.text("WASD / arrows - walk", 20, 20, { size = 24, shadow = true })
end
