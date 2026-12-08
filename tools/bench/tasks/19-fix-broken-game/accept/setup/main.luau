-- gate: a small game with three seeded bugs. spark build, spark check and spark test should be clean again
-- (and the game should behave) once they are fixed.
-- Run:   spark .
-- Check: spark check .

local SPEED = 4
local CAMERA_OFFSET = vec3(0, 5, 9)

local player, gate, coin, sparkle
local score = 0
local show_hint = true

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(20), "#5a8f4e")
    player = spawn(Mesh.cube(), "#e04848", { name = "player", position = vec3(0, 0.5, 0), scale = vec3(0.8, 1, 0.8) })
    coin = spawn(Mesh.cube(), "#ffd34d", { name = "coin", position = vec3(1.6, 0.5, 0) })
    gate = spawn(Mesh.cube(), "#a8763a", { name = "gate", position = vec3(0, 1.2, 3), scale = vec3(2.4, 2.4, 0.3) })
    camera.position = player.position + CAMERA_OFFSET
    camera:look_at(player)
end

function update(dt)
    -- the player walks with WASD
    local move = vec3(0, 0, 0)
    if input.down("w") then move += vec3(0, 0, -1) end
    if input.down("s") then move += vec3(0, 0, 1) end
    if input.down("a") then move += vec3(-1, 0, 0) end
    if input.down("d") then move += vec3(1, 0, 0) end
    if length(move) > 0 then player.position += normalize(move) * SPEED * dt end

    -- the intro hint goes away half a second in
    if time.elasped > 0.5 then
        show_hint = false
    end

    -- walking into the coin collects it
    if coin and distance(player.position, coin.position) < 0.9 then
        destroy(coin)
        score += 1
        -- a short flash where the coin was
        sparkle = spawn(Mesh.cube(), "#fff6b0", { name = "sparkle", position = coin.position, scale = vec3(0.4, 0.4, 0.4) })
    end

    -- the flash fades out after a moment
    if sparkle and sparkle:exists() then
        sparkle.scale = sparkle.scale * 0.97
        if sparkle.scale.x < 0.05 then
            destroy(sparkle)
            sparkle = nil
        end
    end

    -- E opens the gate
    if input.pressed("e") and gate and gate:exists() then
        gate.rotation = vec3(0, math.deg(90), 0)
    end

    camera.position = player.position + CAMERA_OFFSET
    camera:look_at(player)
end

function render()
    draw.text("Score: " .. score, 20, 20, { size = 28, shadow = true })
    if show_hint then
        draw.text("WASD - walk, E - open the gate", 20, 56, { size = 18, color = "#ffffffaa" })
    end
end
