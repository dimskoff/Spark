-- Reference solution (evaluator only, never given to the agent): the enemy walks around the wall to the player.
-- It aims at the wall's near end, then at the far end, then at the player, so it never enters the wall.

local SPEED = 4
local ENEMY_SPEED = 3
local CAMERA_OFFSET = vec3(0, 12, 16)

local player, enemy, wall
local phase = 1

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(30), "#5a8f4e")
    wall = spawn(Mesh.cube(), "#8a8f96", { name = "wall", position = vec3(0, 1.2, 0), scale = vec3(0.6, 2.4, 6) })
    player = spawn(Mesh.cube(), "#e04848", { name = "player", position = vec3(0, 0.5, 7), scale = vec3(0.8, 1, 0.8) })
    enemy = spawn(Mesh.cube(), "#3a6fd0", { name = "enemy", position = vec3(0, 0.5, -7), scale = vec3(0.8, 1, 0.8) })
    camera.position = vec3(0, 14, 16)
    camera:look_at(vec3(0, 0, 0))
end

local function walk_towards(object, target, speed, dt)
    local delta = vec3(target.x - object.position.x, 0, target.z - object.position.z)
    local distance_left = length(delta)
    if distance_left < 0.001 then return false end
    local step = math.min(distance_left, speed * dt)
    object.position = object.position + normalize(delta) * step
    return true
end

function update(dt)
    -- the player: WASD
    local move = vec3(0, 0, 0)
    if input.down("w") then move += vec3(0, 0, -1) end
    if input.down("s") then move += vec3(0, 0, 1) end
    if input.down("a") then move += vec3(-1, 0, 0) end
    if input.down("d") then move += vec3(1, 0, 0) end
    if length(move) > 0 then player.position += normalize(move) * SPEED * dt end

    -- the enemy: the direct line is blocked, so visit the two corners beside the wall, then the player
    local cx, cz = wall.position.x, wall.position.z
    local side = wall.scale.x * 0.5 + 1.3
    local half = wall.scale.z * 0.5 + 1.3
    local aim
    if phase == 1 then
        aim = vec3(cx + side, enemy.position.y, cz - half)
    elseif phase == 2 then
        aim = vec3(cx + side, enemy.position.y, cz + half)
    else
        aim = player.position
    end
    walk_towards(enemy, aim, ENEMY_SPEED, dt)
    if phase < 3 and distance(enemy.position, aim) < 0.4 then
        phase += 1
    end

    camera.position = player.position + CAMERA_OFFSET
    camera:look_at(player)
end

function render()
    draw.text("the enemy walks around the wall", 20, 20, { size = 20, color = "#ffffffaa" })
end