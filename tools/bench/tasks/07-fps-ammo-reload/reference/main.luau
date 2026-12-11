-- Reference solution (evaluator only): the FPS starter plus an ammo counter and a reload on R.

local SPEED, SENSITIVITY, EYE_OFFSET = 6, 0.0025, 0.8
local MAGAZINE = 30
local MOVE = { step_height = 0, snap = 0.2 }
local player
local fall_speed = 0

-- Global so that tests/*.luau can read them.
yaw, pitch = 0, 0
score = 0
shots = 0
ammo = MAGAZINE
grounded = false

local function aim()
    return vec3(-math.sin(yaw) * math.cos(pitch), math.sin(pitch), -math.cos(yaw) * math.cos(pitch))
end

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(60), "#5a8f4e", { body = "static" })
    player = group({ name = "Player", position = vec3(0, 1.1, 5), body = {
        type = "kinematic", shape = "capsule", height = 1.8, radius = 0.35,
    } })

    local arch = group({ name = "Arch", position = vec3(0, 0, 1) })
    local parts = {
        { size = vec3(0.6, 2.5, 0.6), position = vec3(-2, 1.25, 0) },
        { size = vec3(0.6, 2.5, 0.6), position = vec3(2, 1.25, 0) },
        { size = vec3(4.6, 0.5, 0.6), position = vec3(0, 2.75, 0) },
    }
    for _, part in parts do
        spawn(Mesh.box(part.size.x, part.size.y, part.size.z), "#465874", { parent = arch, position = part.position })
    end
    arch:add_body({ type = "static", colliders = parts })

    for i = -2, 2 do
        spawn(Mesh.cube(), "#e04848", { name = "target", position = vec3(i * 4, 1.5, -12 - math.abs(i) * 2) }):add_body("static")
    end

    score, shots, ammo = 0, 0, MAGAZINE
    camera.position = player.position + vec3(0, EYE_OFFSET, 0)
    input.lock_mouse(true)
end

function fixed_update(dt)
    local forward = vec3(-math.sin(yaw), 0, -math.cos(yaw))
    local right = vec3(math.cos(yaw), 0, -math.sin(yaw))
    local move = vec3(0, 0, 0)
    if input.down("w") then move += forward end
    if input.down("s") then move -= forward end
    if input.down("d") then move += right end
    if input.down("a") then move -= right end
    if length(move) > 0 then move = normalize(move) * SPEED end
    fall_speed = math.max(fall_speed - 20 * dt, -40)
    local _, on_floor = player:move((move + vec3(0, fall_speed, 0)) * dt, MOVE)
    grounded = on_floor
    if grounded then fall_speed = 0 end
end

function update()
    local mx, my = input.mouse_delta()
    yaw -= mx * SENSITIVITY
    pitch = math.clamp(pitch - my * SENSITIVITY, -1.4, 1.4)
    camera.position = player.position + vec3(0, EYE_OFFSET, 0)
    camera:look_at(camera.position + aim())

    if input.pressed("escape") then input.lock_mouse(false) end
    if input.pressed("r") then ammo = MAGAZINE end
    if input.mouse_pressed("left") and ammo > 0 then
        ammo -= 1
        shots += 1
        local hit = raycast(camera.position, aim(), 100, { ignore = player })
        if hit and hit.object.name == "target" then
            score += 1
            hit.object:destroy()
        end
    end
end

function render()
    local cx, cy = screen.center()
    draw.line(cx - 8, cy, cx + 8, cy, "#ffffff", 2)
    draw.line(cx, cy - 8, cx, cy + 8, "#ffffff", 2)
    draw.text("Ammo: " .. ammo .. "   Targets hit: " .. score .. "   Shots: " .. shots, 20, 20, { size = 28, shadow = true })
    draw.text("Click - shoot, R - reload", 20, 56, { size = 18, color = "#ffffffaa" })
end
