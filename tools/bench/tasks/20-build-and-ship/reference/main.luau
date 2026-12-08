-- Reference for task 20 (evaluator only, never given to the agent): the game creates the object the shipped
-- executable is checked for, so "spark build" and the packed run are exercised on a game that actually has content.

local shipper

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(20), "#5a8f4e")
    shipper = spawn(Mesh.cube(), "#ffd34d", { name = "shipper", position = vec3(0, 0.5, 0), scale = vec3(1, 1, 1) })
    camera.position = vec3(0, 4, 8)
    camera:look_at(shipper)
end

function update(dt)
    shipper.rotation = vec3(0, time.elapsed, 0)
end

function render()
    draw.text("shipped: " .. tostring(time.frame), 20, 20, { size = 22, shadow = true })
end
