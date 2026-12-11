-- Reference solution (evaluator only, never given to the agent): footstep sounds while walking.
-- The id of the sound being played is published as save.set('sound', id) every frame; 'none' when nothing plays.

local SPEED = 420
local STEP_FILES = { "footstep1", "footstep2" }
local STEP_EVERY = 0.28

local player = { x = 640, y = 560, size = 40 }
local step_index = 1
local step_timer = 0
local playing = nil

function start()
    save.set("sound", "none")
end

function update(dt)
    local dx, dy = 0, 0
    if input.down("a") or input.down("left") then dx -= 1 end
    if input.down("d") or input.down("right") then dx += 1 end
    if input.down("w") or input.down("up") then dy -= 1 end
    if input.down("s") or input.down("down") then dy += 1 end
    player.x = math.clamp(player.x + dx * SPEED * dt, 0, screen.width)
    player.y = math.clamp(player.y + dy * SPEED * dt, 0, screen.height)

    local walking = dx ~= 0 or dy ~= 0
    if walking then
        step_timer -= dt
        if step_timer <= 0 then
            step_index = step_index % #STEP_FILES + 1
            playing = STEP_FILES[step_index]
            sound.play("assets/sounds/" .. playing .. ".wav", { volume = 0.6 })
            step_timer = STEP_EVERY
        end
        save.set("sound", playing)
    else
        step_timer = 0
        playing = nil
        save.set("sound", "none")
    end
end

function render()
    draw.rect(player.x, player.y, player.size, player.size, "#5ad1ff", { align = "center" })
    draw.text("WASD / arrows - walk", 20, 20, { size = 24, shadow = true })
    draw.text("sound: " .. tostring(save.get("sound")), 20, 56, { size = 18, color = "#ffffffaa" })
end
