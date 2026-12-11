-- Showcase: a day in 40 seconds. Only the sun moves; the physically based sky and its lighting follow it.
local DAY_SECONDS = 40
local START = 0.36 -- part of the day at the start: late afternoon

local function place_sun(t)
    local angle = (START + t / DAY_SECONDS) * math.pi * 2
    -- The sun rises in the east (+X), peaks at 60 degrees, sets in the west.
    local dir = vec3(-math.cos(angle), -math.sin(angle) * 0.87, -0.5)
    sun(dir, "#fff1dc", 2.6)
end

function start()
    sky({ atmosphere = true, turbidity = 2.5, lighting = 1.0 })
    place_sun(0)
    graphics.tonemap = "aces"
    spawn(Mesh.plane(80), Material.pbr("#5b6b4a", 0.0, 0.9))
    for i = 0, 5 do
        local h = 1 + (i % 3)
        spawn(Mesh.cube(1), Material.pbr("#c9c2b5", 0.0, 0.6), { position = vec3((i - 2.5) * 2.5, h / 2, 2), scale = vec3(1.2, h, 1.2) })
    end
    spawn(Mesh.sphere(0.8), Material.pbr("#dcdcdc", 1.0, 0.1), { position = vec3(0, 0.8, -1) })
    camera.position = vec3(0, 3, -9)
    camera:look_at(vec3(0, 1.5, 2))
    camera.fov = 65
end

function update(dt)
    place_sun(time.elapsed)
end
