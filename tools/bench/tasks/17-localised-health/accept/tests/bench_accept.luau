-- Evaluator acceptance (owner: benchmark, not the game): the HUD in English and Russian, switched with L.
-- Run: spark test <game> bench_accept --json
--
-- The language is read from the strings the game drew (test.texts()), so both the positive and the negative
-- are asserted: after pressing L the English word must be GONE, not just accompanied by the Russian one.

local RU = { "Здоровье", "ЗДОРОВЬЕ", "здоровье" }

local function drawn(fragment)
    for _, line in ipairs(test.texts()) do
        if string.find(tostring(line), fragment, 1, true) then return true end
    end
    return false
end

local function russian()
    for _, word in ipairs(RU) do
        if drawn(word) then return true end
    end
    return false
end

test.step("the screen shows 'Health' at start")
test.wait(0.3)
test.expect(drawn("Health"), "the screen does not show 'Health' at start; it shows: " .. table.concat(test.texts(), " | "))
test.expect(not russian(), "the Cyrillic word for Health is on screen before L is pressed: " .. table.concat(test.texts(), " | "))

test.step("pressing L switches the screen to the Russian word")
test.tap("l")
test.wait_until(russian, 2, "the Cyrillic word for Health after pressing L")
test.expect(not drawn("Health"), "after pressing L the English 'Health' is still on screen: " .. table.concat(test.texts(), " | "))

test.step("pressing L again switches back to 'Health'")
test.tap("l")
test.wait_until(function() return drawn("Health") end, 2, "'Health' again after pressing L a second time")
test.expect(not russian(), "after pressing L a second time the Cyrillic word is still on screen: " .. table.concat(test.texts(), " | "))
