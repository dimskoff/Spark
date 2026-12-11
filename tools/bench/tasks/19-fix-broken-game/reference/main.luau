-- Reference solution (evaluator only, never given to the agent): the broken game with its three bugs fixed.
--   1. time.elasped        -> time.elapsed          (typo in a branch)
--   2. math.deg(90)        -> math.rad(90)          (wrong radians conversion)
--   3. coin.position after destroy(coin) -> the position is taken before the coin is destroyed (stale handle)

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
    local move = vec3(0, 0, 0)
    if input.down("w") then move += vec3(0, 0, -1) end
    if input.down("s") then move += vec3(0, 0, 1) end
    if input.down("a") then move += vec3(-1, 0, 0) end
    if input.down("d") then move += vec3(1, 0, 0) end
    if length(move) > 0 then player.position += normalize(move) * SPEED * dt end

    if time.elapsed > 0.5 then
        show_hint = false
    end

    if coin and coin:exists() and distance(player.position, coin.position) < 0.9 then
        local at = coin.position
        destroy(coin)
        coin = nil
        score += 1
        sparkle = spawn(Mesh.cube(), "#fff6b0", { name = "sparkle", position = at, scale = vec3(0.4, 0.4, 0.4) })
    end

    if sparkle and sparkle:exists() then
        sparkle.scale = sparkle.scale * 0.97
        if sparkle.scale.x < 0.05 then
            destroy(sparkle)
            sparkle = nil
        end
    end

    if input.pressed("e") and gate and gate:exists() then
        gate.rotation = vec3(0, math.rad(90), 0)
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
