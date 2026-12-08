-- Evaluator acceptance: a coin collector with a 'Score: n' HUD over ten objects named 'coin'.
-- Run: spark test <game> bench_accept --json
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

test.step("nine coins show 'Score: 9', not 'Score: 10'")
for i = 1, 9 do
    p.position = spots[i]
    test.frames(3)
end
test.wait_until(function() return test.sees("Score: 9") end, 5, "text 'Score: 9' on screen")
test.expect(not test.sees("Score: 10"), "after nine of ten coins the HUD must not show 'Score: 10' (drawn: " .. table.concat(test.texts(), " | ") .. ")")
test.expect(not test.sees("Score: 0"), "the HUD must leave 'Score: 0' once coins are collected (drawn: " .. table.concat(test.texts(), " | ") .. ")")

test.step("the tenth coin shows 'Score: 10'")
p.position = spots[10]
test.wait_text("Score: 10")
