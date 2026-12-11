-- Reference solution (evaluator only, never given to the agent): a box named 'box' that explodes into particles
-- when it is destroyed. Space / E / F / Enter, or a left click, destroys it.

local box
local burst

function start()
    background("#101820")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(20), "#5a8f4e")
    box = spawn(Mesh.cube(), "#c8873a", { name = "box", position = vec3(0, 1.2, 0), scale = vec3(1.2, 1.2, 1.2) })
    camera.position = vec3(0, 3.2, 7)
    camera:look_at(vec3(0, 1.2, 0))
end

local function explode(at)
    -- the emitter stays alive while its particles live; it is removed once they have expired
    local emitter = group({ position = at })
    local particles = emitter:particles({
        rate = 0,
        life = { 0.45, 0.85 },
        speed = { 3, 8 },
        spread = math.pi,
        size = { 0.5, 0.02 },
        color = { "#ffdd66ff", "#ff330000" },
        gravity = vec3(0, -5, 0),
        blend = "additive",
        max = 400,
    })
    particles:burst(220)
    after(1.4, function()
        if emitter:exists() then destroy(emitter) end
    end)
end

local function destroy_box()
    if not box or not box:exists() then return end
    local at = box.position
    destroy(box)
    box = nil
    explode(at)
end

function update(dt)
    if input.pressed("space") or input.pressed("e") or input.pressed("f") or input.pressed("enter") then
        destroy_box()
    end
    if input.mouse_pressed("left") then
        destroy_box()
    end
end

function render()
    draw.text(if box then "space - destroy the box" else "the box is gone", 20, 20, { size = 22, shadow = true })
end
