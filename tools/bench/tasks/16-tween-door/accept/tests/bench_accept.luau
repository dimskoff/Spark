-- Evaluator acceptance (owner: benchmark, not the game): pressing E opens 'door' with a tween.
-- Run: spark test <game> bench_accept --json
--
-- "With a tween" is checked as a gradual rotation: the door must pass through in-between angles frame by frame,
-- not jump to the open pose. Before the key is pressed the door must not move on its own.

test.wait(0.2)
local door = find("door")
test.expect(door ~= nil, "there is no scene object named 'door'")

local function rot()
    local r = door.rotation
    return vec3(r.x, r.y, r.z)
end

local function changed(a, b)
    return length(vec3(b.x - a.x, b.y - a.y, b.z - a.z))
end

test.step("the door does not move while nothing happens")
local still0 = rot()
test.wait(0.4)
local still1 = rot()
test.expect(changed(still0, still1) < 0.01,
    string.format("the door rotated %.4f radians in 0.4 s with no input", changed(still0, still1)))

test.step("pressing E opens the door")
local closed = rot()
test.tap("e")
local open = closed
local samples = {}
for _ = 1, 150 do
    test.frames(1)
    local now = rot()
    samples[#samples + 1] = now
    if changed(now, closed) > changed(open, closed) then open = now end
end

local opened = changed(open, closed)
test.expect(opened >= 0.8,
    string.format("pressing E rotated the door by only %.3f radians (need at least 0.8, about 45 degrees)", opened))

test.step("the opening is a tween, not a jump")
local intermediate = 0
for _, sample in ipairs(samples) do
    local from_start = changed(sample, closed)
    local to_end = changed(sample, open)
    if from_start > 0.1 and to_end > 0.1 then
        intermediate += 1
    end
end
test.expect(intermediate >= 3,
    string.format("the door was at an in-between angle in only %d frame(s): it snapped instead of tweening", intermediate))

test.step("the open door stays open")
local settled = rot()
test.wait(0.5)
local after = rot()
test.expect(changed(settled, after) < 0.02,
    string.format("the open door kept rotating %.4f radians after it reached its open angle", changed(settled, after)))