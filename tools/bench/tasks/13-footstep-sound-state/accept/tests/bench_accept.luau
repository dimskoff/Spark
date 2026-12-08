-- Evaluator acceptance (owner: benchmark, not the game): save.get('sound') is the sound the game says it plays.
-- Run: spark test <game> bench_accept --json
--
-- Standing still must publish 'none' every frame; walking must publish a sound id from assets/sounds/. Both are
-- sampled frame by frame, and the walk is done twice (stand, walk, stand, walk) so a constant cannot pass.

local function sound_state()
    local value = save.get("sound", "<missing>")
    if type(value) ~= "string" then return "<" .. type(value) .. ">" end
    return value
end

local function sample(frames)
    local seen, order = {}, {}
    for _ = 1, frames do
        test.frames(1)
        local value = sound_state()
        if not seen[value] then
            seen[value] = true
            order[#order + 1] = value
        end
    end
    return order
end

local function describe(list)
    return "{" .. table.concat(list, ", ") .. "}"
end

test.step("standing still publishes 'none'")
test.wait(0.3)
local still = sample(20)
test.eq(#still, 1, "while standing still save.get('sound') must stay 'none' every frame, it was " .. describe(still))
test.eq(still[1], "none", "while standing still save.get('sound') must be 'none', it was " .. describe(still))

test.step("walking publishes the id of a sound from assets/sounds/")
test.press("d")
test.wait_until(function() return sound_state() ~= "none" end, 2, "save.set('sound', id) while walking")
local walking = {}
for _, value in ipairs(sample(30)) do
    if value ~= "none" then walking[#walking + 1] = value end
end
test.expect(#walking > 0, "walking for 0.5 s never published a sound id, the states were " .. describe(sample(1)))
for _, value in ipairs(walking) do
    test.expect(#value > 2 and value ~= "<missing>" and value ~= "<nil>",
        "a sound id while walking must be a non-empty string, it was '" .. value .. "'")
end

test.step("standing again publishes 'none'")
test.release("d")
test.wait_until(function() return sound_state() == "none" end, 2, "save.set('sound', 'none') after the player stops")
local stopped = sample(15)
test.eq(#stopped, 1, "after the player stops save.get('sound') must stay 'none', it was " .. describe(stopped))
test.eq(stopped[1], "none", "after the player stops save.get('sound') must be 'none', it was " .. describe(stopped))

test.step("walking a second time publishes the same footsteps again")
test.press("a")
test.wait_until(function() return sound_state() ~= "none" end, 2, "save.set('sound', id) while walking the second time")
local walking2 = {}
for _, value in ipairs(sample(30)) do
    if value ~= "none" then walking2[#walking2 + 1] = value end
end
test.release("a")
test.expect(#walking2 > 0, "walking a second time never published a sound id")
local shared = false
for _, first in ipairs(walking) do
    for _, second in ipairs(walking2) do
        if first == second then shared = true end
    end
end
test.expect(shared, "the footsteps of the second walk (" .. describe(walking2) .. ") share no id with the first walk (" .. describe(walking) .. ")")
