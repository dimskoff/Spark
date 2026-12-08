-- Reference solution (evaluator only, never given to the agent): loads assets/level.tmj and draws it as
-- one object named 'tile' per filled cell, plus the plain tilemap draw of the same file.

local map
local CELL = 96

local function to_world(column, row)
    return vec3((column - 1) * CELL, 0, (row - 1) * CELL)
end

function start()
    map = Tilemap.load("assets/level.tmj")
    for row = 1, map.rows do
        for column = 1, map.columns do
            local id = map:get(column, row)
            if id ~= 0 then
                spawn(Mesh.cube(), "#6fbf4a", {
                    name = "tile",
                    position = to_world(column, row),
                    scale = vec3(0.9, 0.2, 0.9),
                })
            end
        end
    end
    camera.position = vec3(CELL * 1.5, 14, CELL * 4.5)
    camera:look_at(vec3(CELL * 1.5, 0, CELL * 1.5))
end

function update(dt)
end

function render()
    draw.tilemap(map, 40, 40, { scale = 3 })
    draw.text(string.format("level.tmj: %dx%d tiles", map.columns, map.rows), 40, 20, { size = 22, shadow = true })
end
