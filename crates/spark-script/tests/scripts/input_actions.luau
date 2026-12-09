-- Scenario for the WASD action map: keys pressed through `test` drive `input.vector` (see tests/input_actions.rs).
input.bind({
    left = { "a", "pad:left_x-" }, right = { "d", "pad:left_x+" },
    down = { "s", "pad:left_y-" }, up = { "w", "pad:left_y+" },
    restart = { "enter", "r" },
})
local ok, err = pcall(input.pressed, "restart")
assert(not ok and string.find(tostring(err), "input.action_pressed", 1, true),
    "a key function names the action function for a bound action: " .. tostring(err))
local diagonal = math.sqrt(0.5)
test.step("WASD drives the movement vector")

test.press("d")
test.frames(2)
test.near(movement, vec3(1, 0, 0), 1e-3, "D moves +x")

test.press("w")
test.frames(2)
test.near(movement, vec3(diagonal, diagonal, 0), 1e-3, "W+D is a diagonal of length 1, not 1.41")

test.release("d")
test.frames(2)
test.near(movement, vec3(0, 1, 0), 1e-3, "releasing D leaves W")

test.press("a")
test.press("s")
test.release("w")
test.frames(2)
test.near(movement, vec3(-diagonal, -diagonal, 0), 1e-3, "A+S normalises the vector too")
