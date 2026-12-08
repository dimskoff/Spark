-- Evaluator acceptance: a stack of ten boxes named 'box1'..'box10' that moves when the ball named 'ball' hits it.
-- Run: spark test <game> bench_accept --json
test.step("the ten boxes and the ball are in the scene")
test.wait(0.2)
local boxes = {}
for i = 1, 10 do
    boxes[i] = find("box" .. i)
    test.expect(boxes[i] ~= nil, "there is no scene object named 'box" .. i .. "'")
end
local ball = find("ball")
test.expect(ball ~= nil, "there is no scene object named 'ball'")
local start, ball_start = {}, ball.position
for i = 1, 10 do start[i] = boxes[i].position end

test.step("the stack stands still before the ball hits it")
test.wait(0.4)
for i = 1, 10 do
    local d = length(boxes[i].position - start[i])
    test.expect(d < 0.25, string.format("box%d must stand still before the ball hits it: it moved %.2f units", i, d))
end

test.step("the ball travels into the stack and the boxes move")
-- SPACE, E or a click: whichever way the game starts the ball
test.tap("space")
test.click()
test.tap("e")
test.wait_until(function()
    for i = 1, 10 do
        if length(boxes[i].position - start[i]) > 0.5 then return true end
    end
    return false
end, 10, "the stack to move after the ball hits it")
test.expect(length(ball.position - ball_start) > 1, string.format("the ball must travel into the stack: it moved %.2f units", length(ball.position - ball_start)))
