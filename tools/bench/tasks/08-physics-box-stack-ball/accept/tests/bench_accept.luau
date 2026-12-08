-- Evaluator acceptance: a stack of ten boxes named 'box1'..'box10' that moves when the ball named 'ball' hits it.
-- Run: spark test <game> bench_accept --json
--
-- The task text says the boxes move after the ball hits them, and says nothing about how or when the ball is
-- started (the game may fire it at frame 0, or wait for space / E / a click). So the stack must hold still until
-- the ball reaches it, whatever the trigger, and then a box must move. The check watches the ball instead of
-- assuming a fixed delay.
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

test.step("the stack stands still until the ball reaches it")
-- start the ball the way the game wants it: nothing, space, E, enter or a click
test.tap("space")
test.click()
test.tap("e")
test.tap("enter")
local before_contact = 0
local frames_waited = 0
while frames_waited < 300 do
    test.frames(1)
    frames_waited = frames_waited + 1
    local near = false
    for i = 1, 10 do
        if length(ball.position - boxes[i].position) < 1.2 then
            near = true
            break
        end
    end
    if near then break end
    for i = 1, 10 do
        before_contact = math.max(before_contact, length(boxes[i].position - start[i]))
    end
end
test.expect(before_contact < 0.25,
    string.format("the stack must stand still until the ball reaches it: a box had already moved %.2f units", before_contact))

test.step("the ball travels into the stack and the boxes move")
test.expect(length(ball.position - ball_start) > 1,
    string.format("the ball must travel into the stack: it moved %.2f units", length(ball.position - ball_start)))
test.wait_until(function()
    for i = 1, 10 do
        if length(boxes[i].position - start[i]) > 0.5 then return true end
    end
    return false
end, 10, "the stack to move after the ball hits it")
