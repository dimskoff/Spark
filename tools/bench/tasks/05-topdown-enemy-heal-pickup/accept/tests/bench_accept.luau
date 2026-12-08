-- Evaluator acceptance: an enemy that drops a healing pickup; the HP is published with save.set('hp', n).
-- Run: spark test <game> bench_accept --json
-- No save.clear() here on purpose: the baseline for "higher than before" is the value the game itself published
-- before the kill, and headless saves are in memory only (nothing can leak in from an earlier run).
test.step("the scene has an object named 'enemy'")
test.wait(0.4)
test.expect(find("enemy") ~= nil, "there is no scene object named 'enemy'")
local before = save.get("hp")

-- no input: walk a little in every direction, so a pickup that must be walked over is reached too
local function poke()
    for _, key in ipairs({ "d", "s", "a", "w" }) do
        test.press(key)
        test.frames(8)
        test.release(key)
    end
end

local function kill_enemy()
    for i = 1, 30 do
        local e = find("enemy")
        if not e then return true end
        local pos = e.position
        test.mouse(pos.x, pos.y)
        test.click()
        test.frames(8)
    end
    return find("enemy") == nil
end

test.step("the enemy can be killed")
test.expect(kill_enemy(), "the enemy must die from the player's shots")

test.step("the kill alone does not change the published HP")
local after_kill = save.get("hp")
test.expect(after_kill == before, string.format("killing the enemy must not itself change the HP; only the pickup heals (before %s, after the kill %s)", tostring(before), tostring(after_kill)))

test.step("after the pickup the published HP is higher than before")
local healed = nil
for round = 1, 12 do
    local h = save.get("hp")
    if type(h) == "number" and (type(before) ~= "number" or h > before) then healed = h break end
    poke()
end
test.expect(healed ~= nil, string.format("save.get('hp') must be higher than %s after the kill and the pickup (it is %s)", tostring(before), tostring(save.get("hp"))))

test.step("if the game has a second enemy, its pickup raises it again")
-- a game with a second enemy must repeat the same change, so a value written once cannot pass
if type(healed) == "number" and find("enemy") then
    test.expect(kill_enemy(), "the second enemy must die from the player's shots")
    local again = nil
    for round = 1, 12 do
        local h = save.get("hp")
        if type(h) == "number" and h > healed then again = h break end
        poke()
    end
    test.expect(again ~= nil, string.format("the second kill and pickup must raise save.get('hp') above %s (it is %s)", tostring(healed), tostring(save.get("hp"))))
end
