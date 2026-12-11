-- Reference solution (evaluator only, never given to the agent): a cube named 'player' driven by WASD,
-- with the camera following it.

local SPEED = 4
local CAMERA_OFFSET = vec3(0, 6, 9)
local player

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(30), "#5a8f4e")
    player = spawn(Mesh.cube(), "#e04848", { name = "player", position = vec3(0, 0.5, 0), scale = vec3(0.6, 1, 0.6) })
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
    camera.position = player.position + CAMERA_OFFSET
    camera:look_at(player)
end

function render()
    draw.text("WASD - move", 20, 20, { size = 20, color = "#ffffffaa" })
end
