-- Reference solution (evaluator only, never given to the agent): a door that opens on E with a tween.

local door
local open = false

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(30), "#5a8f4e")
    spawn(Mesh.cube(), "#b8b2a4", { position = vec3(0, 1.5, -0.4), scale = vec3(2.6, 3, 0.4) })
    door = spawn(Mesh.cube(), "#a8763a", { name = "door", position = vec3(0, 1.25, 0), scale = vec3(1.8, 2.4, 0.18) })
    camera.position = vec3(0, 3, 7)
    camera:look_at(vec3(0, 1.2, 0))
end

function update(dt)
    if input.pressed("e") then
        open = not open
        tween(door, { rotation = vec3(0, if open then math.rad(90) else 0, 0) }, 0.8, "out_cubic")
    end
end

function render()
    draw.text(if open then "the door is open" else "E - open the door", 20, 20, { size = 22, shadow = true })
end
