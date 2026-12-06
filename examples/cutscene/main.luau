-- A small scripted introduction. The same timeline can start sounds and animation clips.
local door
scene_done = false

function start()
    camera.position = vec3(0, 3, 10)
    camera:look_at(vec3(0, 1, 0))
    spawn(Mesh.box(12, 0.2, 12), "#364c54", { position = vec3(0, -0.1, 0) })
    spawn(Mesh.box(1, 4, 1), "#9ba7a0", { position = vec3(-2, 2, 0) })
    spawn(Mesh.box(1, 4, 1), "#9ba7a0", { position = vec3(2, 2, 0) })
    spawn(Mesh.box(5, 1, 1), "#9ba7a0", { position = vec3(0, 4.5, 0) })
    door = spawn(Mesh.box(3, 4, 0.35), "#bc854d", { name = "door", position = vec3(0, 2, 0) })
    timeline({
        { at = 0, target = camera, to = { position = vec3(0, 3, 6) }, duration = 2 },
        { at = 1, target = door, to = { position = vec3(0, 6, 0) }, duration = 2 },
        { at = 3, action = function() scene_done = true end },
    })
end

function render()
    draw.text(if scene_done then "The door is open" else "The door is opening...", 24, 24, { size = 24 })
end
