-- Evaluator acceptance: a settings screen whose 'volume' slider publishes save.set('volume', n).
-- Run: spark test <game> bench_accept --json
-- The cross-process half of the contract is NOT observable here: see unsupported_reason in task.json.
save.clear()

local function drag(w, from, to)
    local y = w.y + w.h / 2
    test.mouse(w.x + w.w * from, y)
    test.button("left", true)
    test.frames(2)
    test.mouse(w.x + w.w * to, y)
    test.frames(3)
    test.button("left", false)
    test.frames(3)
end

test.step("the settings screen has a slider widget with id 'volume'")
test.wait(0.3)
local w = test.widget("volume")

test.step("dragging the slider right publishes a higher volume")
local before = save.get("volume")
drag(w, 0.1, 0.9)
local high = save.get("volume")
test.expect(type(high) == "number" and high > 0.7, string.format("after dragging the slider to the right save.get('volume') must be above 0.7, it is %s", tostring(high)))
test.expect(type(before) ~= "number" or high > before, string.format("dragging right must raise save.get('volume'): %s -> %s", tostring(before), tostring(high)))

test.step("dragging it back left lowers it again")
local w2 = test.widget("volume")
drag(w2, 0.9, 0.15)
local low = save.get("volume")
test.expect(type(low) == "number" and low < 0.4, string.format("after dragging the slider back left save.get('volume') must be below 0.4, it is %s", tostring(low)))
test.expect(low < high, string.format("dragging left must lower save.get('volume'): %s -> %s", tostring(high), tostring(low)))

test.step("the widget keeps the value it was dragged to")
local w3 = test.widget("volume")
test.expect(w3 ~= nil, "the settings screen must still have the 'volume' slider")
test.expect(math.abs(save.get("volume") - low) < 0.03, string.format("the slider must still hold the dragged value %.2f, save.get('volume') is %s", low, tostring(save.get("volume"))))
