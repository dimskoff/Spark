-- Evaluator acceptance (owner: benchmark, not the game): an enemy walks to the player around a wall.
-- Run: spark test <game> bench_accept --json
--
-- Frame by frame: the enemy must get from its start to the player while
--   * the straight line between the two starts crosses the wall (so the wall matters),
--   * its centre is never inside the wall's bounds,
--   * it never jumps (a teleport across the wall is not "walking around" it).

test.step("the scene has 'wall' and 'enemy'")
test.wait(0.3)
local enemy = find("enemy")
test.expect(enemy ~= nil, "there is no scene object named 'enemy'")
local wall = find("wall")
test.expect(wall ~= nil, "there is no scene object named 'wall'")
local player = find("player") or find("Player") or find("hero")
test.expect(player ~= nil, "there is no object named 'player' to walk to (the prompt names 'enemy' and 'wall', the target is the player)")

local min, max = wall:bounds()
test.expect(min ~= nil and max ~= nil, "the object named 'wall' has no bounds (it has no mesh)")

test.step("the wall stands between the enemy and the player")
local start = enemy.position
local target = player.position
local blocked = false
for step = 0, 40 do
    local t = step / 40
    local x = start.x + (target.x - start.x) * t
    local y = start.y + (target.y - start.y) * t
    local z = start.z + (target.z - start.z) * t
    if x >= min.x and x <= max.x and y >= min.y and y <= max.y and z >= min.z and z <= max.z then
        blocked = true
        break
    end
end
test.expect(blocked, "the straight line from 'enemy' to the player does not cross 'wall', so walking around it is not what is tested")

local d0 = distance(start, target)
test.expect(d0 >= 6, string.format("'enemy' starts %.2f units from the player; the walk is too short to mean anything (need at least 6)", d0))

test.step("the enemy walks to the player without crossing the wall")
local previous = start
local max_step = 0
local inside = 0
local arrived = false
local frames = 0
for _ = 1, 1500 do
    test.frames(1)
    frames += 1
    local p = enemy.position
    local step = distance(p, previous)
    if step > max_step then max_step = step end
    previous = p
    if p.x >= min.x and p.x <= max.x and p.y >= min.y and p.y <= max.y and p.z >= min.z and p.z <= max.z then
        inside += 1
    end
    if distance(p, player.position) <= 2.0 then
        arrived = true
        break
    end
end

local finish = distance(enemy.position, player.position)
test.expect(arrived, string.format("'enemy' did not reach the player in %.1f s: it ended %.2f units away (started %.2f)", frames / 60, finish, d0))
test.eq(inside, 0, string.format("'enemy' was inside the bounds of 'wall' for %d frames - it crossed the wall", inside))
test.expect(max_step <= 0.3, string.format("'enemy' moved %.2f units in a single frame; it jumped instead of walking (at most 0.3 is allowed, the wall is %.2f thick)", max_step, max.x - min.x + max.z - min.z))
