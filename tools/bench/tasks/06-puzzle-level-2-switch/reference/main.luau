-- Reference solution (evaluator only): the Sokoban puzzle with a second level. Solving a level loads the next
-- one, shows it as "Level n" and publishes save.set("level", n).

-- '#' wall, ' ' floor, '.' goal, '$' box, '@' player
local LEVELS = {
    {
        "#########",
        "#   .   #",
        "#   $   #",
        "#   @   #",
        "#########",
    },
    {
        "##########",
        "#   .    #",
        "#   $    #",
        "#   @    #",
        "#     .  #",
        "##########",
    },
}
local CELL = 64

local grid, walls, goals, boxes, px, py, history, level

local function load_level(n)
    level = n
    grid = LEVELS[n]
    walls, goals, boxes, history = {}, {}, {}, {}
    for y, row in grid do
        for x = 1, #row do
            local c = string.sub(row, x, x)
            if c == "#" then walls[x .. "," .. y] = true end
            if c == "." then goals[x .. "," .. y] = true end
            if c == "$" then boxes[x .. "," .. y] = true end
            if c == "@" then px, py = x, y end
        end
    end
    moves, solved = 0, false
    save.set("level", n)
end

local function is_solved()
    for key in goals do
        if not boxes[key] then return false end
    end
    return true
end

local function snapshot()
    local copy = {}
    for k in boxes do copy[k] = true end
    table.insert(history, { px = px, py = py, boxes = copy, moves = moves })
end

local function try_move(dx, dy)
    local nx, ny = px + dx, py + dy
    if walls[nx .. "," .. ny] then return end
    local box = nx .. "," .. ny
    if boxes[box] then
        local bx, by = nx + dx, ny + dy
        local beyond = bx .. "," .. by
        if walls[beyond] or boxes[beyond] then return end
        snapshot()
        boxes[box] = nil
        boxes[beyond] = true
    else
        snapshot()
    end
    px, py = nx, ny
    moves += 1
    solved = is_solved()
    if solved and level < #LEVELS then load_level(level + 1) end
end

function start()
    load_level(1)
end

function update(dt)
    if input.pressed("r") then
        load_level(level)
        return
    end
    if input.pressed("z") and #history > 0 then
        local h = table.remove(history)
        px, py, boxes, moves = h.px, h.py, h.boxes, h.moves
        solved = is_solved()
        return
    end
    if solved then return end
    if input.pressed("left") or input.pressed("a") then try_move(-1, 0) end
    if input.pressed("right") or input.pressed("d") then try_move(1, 0) end
    if input.pressed("up") or input.pressed("w") then try_move(0, -1) end
    if input.pressed("down") or input.pressed("s") then try_move(0, 1) end
end

function render()
    local ox, oy = 40, 100
    for y, row in grid do
        for x = 1, #row do
            local key = x .. "," .. y
            local rx, ry = ox + (x - 1) * CELL, oy + (y - 1) * CELL
            if walls[key] then
                draw.rect(rx, ry, CELL, CELL, "#555b6e")
            else
                draw.rect(rx, ry, CELL, CELL, "#262a38")
                if goals[key] then draw.circle(rx + CELL / 2, ry + CELL / 2, 10, "#ffd34d") end
            end
            if boxes[key] then draw.rect(rx + 6, ry + 6, CELL - 12, CELL - 12, goals[key] and "#7bd88f" or "#c8873a") end
        end
    end
    draw.rect(ox + (px - 1) * CELL + 12, oy + (py - 1) * CELL + 12, CELL - 24, CELL - 24, "#5ad1ff")
    draw.text("Level " .. level .. "   Moves: " .. moves, 40, 30, { size = 30, shadow = true })
    if solved then draw.text("Solved!", 40, 60, { size = 36, color = "#7bd88f", shadow = true }) end
end
