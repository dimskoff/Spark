-- Evaluator acceptance: a main menu whose 'start' widget leaves the menu and shows 'Playing'.
-- Run: spark test <game> bench_accept --json
local function has(id)
    for _, w in ipairs(test.widgets()) do
        if w.id == id then return true end
    end
    return false
end

local function ids()
    local out = {}
    for _, w in ipairs(test.widgets()) do out[#out + 1] = tostring(w.id) end
    return #out > 0 and table.concat(out, ", ") or "none"
end

test.step("the menu has the widgets 'start', 'options' and 'quit' and does not show 'Playing'")
test.wait(0.3)
test.expect(has("start") and has("options") and has("quit"), "the menu buttons must be widgets with the ids 'start', 'options' and 'quit' (on screen: " .. ids() .. ")")
test.expect(not test.sees("Playing"), "the screen must not show 'Playing' while the menu is open (drawn: " .. table.concat(test.texts(), " | ") .. ")")

test.step("clicking 'start' leaves the menu and the screen shows 'Playing'")
test.click_widget("start")
test.frames(3) -- PLT-01: the frame that draws the result comes after the click
test.expect(not has("start"), "the menu must be gone after clicking 'start' (on screen: " .. ids() .. ")")
test.expect_text("Playing")
