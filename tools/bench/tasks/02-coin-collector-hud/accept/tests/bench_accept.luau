-- Evaluator acceptance: a coin collector with a 'Score: n' HUD over ten objects named 'coin'.
-- Run: spark test <game> bench_accept --json
--
-- The task text promises two things: the HUD is drawn text starting with 'Score: 0', and collecting all ten
-- coins puts 'Score: 10' on the screen. What is checked here is exactly that, plus the invariant that makes it
-- mean something: the number on screen is the number of coins actually collected, at every step, and it never
-- shows 10 while a coin is still on screen. How many coins one step collects is the game's business (a player
-- standing between two coins picks up both), so the check follows the coins that are left instead of assuming
-- one pickup per teleport.
test.step("the HUD starts at 'Score: 0'")
test.wait(0.3)
test.expect_text("Score: 0")

test.step("there are ten 'coin' objects and a 'player'")
local coins = find_all("coin")
test.eq(#coins, 10, "the number of objects named 'coin'")
local p = find("player")
test.expect(p ~= nil, "there is no scene object named 'player'")
local spots = {}
for i, coin in ipairs(coins) do spots[i] = coin.position end

local function shown()
    for _, line in ipairs(test.texts()) do
        local n = string.match(line, "Score: (%d+)")
        if n then return tonumber(n) end
    end
    return nil
end

test.step("the HUD counts the coins collected and only shows 'Score: 10' when all ten are gone")
local function collect_at(position, label)
    p.position = position
    test.frames(3)
    local left = #find_all("coin")
    local value = shown()
    test.expect(value ~= nil,
        "the HUD does not draw 'Score: n' " .. label .. " (drawn: " .. table.concat(test.texts(), " | ") .. ")")
    test.eq(value, 10 - left,
        string.format("%s: %d coin(s) are still on screen, so the HUD must show '%d', it shows 'Score: %s'",
            label, left, 10 - left, tostring(value)))
    if left > 0 then
        test.expect(not test.sees("Score: 10"),
            string.format("%s: the HUD shows 'Score: 10' while %d coin(s) are still on screen (drawn: %s)",
                label, left, table.concat(test.texts(), " | ")))
    end
    return left
end

for i = 1, 10 do
    if #find_all("coin") == 0 then break end
    collect_at(spots[i], "after walking to coin " .. tostring(i))
end
local guard = 0
while #find_all("coin") > 0 and guard < 10 do
    guard = guard + 1
    collect_at(find_all("coin")[1].position, "while collecting the last coins")
end

test.step("collecting all ten shows 'Score: 10'")
test.eq(#find_all("coin"), 0, "all ten coins must be collected by the end of the run")
test.wait_text("Score: 10")
