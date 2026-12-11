-- Evaluator acceptance: the platformer jumps a second time in the air.
-- Run: spark test <game> bench_accept --json
local function the_player()
    local p = find("player")
    if p then return p end
    p = find("Runner")
    if p then return p end
    return player
end

test.step("the player rests on the floor")
test.wait(0.3)
local p = the_player()
test.expect(p ~= nil, "there is no player object in the scene")
local prev, still = p.position.y, 0
for i = 1, 300 do
    test.frames(1)
    if math.abs(p.position.y - prev) < 0.05 then still += 1 else still = 0 end
    prev = p.position.y
    if still >= 6 then break end
end
local ground = p.position.y

-- Jumps from the ground (jump_twice = a second press in the air) and returns the height it reached.
local function peak(jump_twice)
    local top = p.position.y
    test.tap("space")
    if jump_twice then
        for i = 1, 12 do
            test.frames(1)
            if p.position.y < top then top = p.position.y end
        end
        test.expect(p.position.y < ground - 10, string.format("the player must be in the air for the second jump: y %.1f, floor %.1f", p.position.y, ground))
        test.tap("space")
    end
    for i = 1, 400 do
        test.frames(1)
        if p.position.y < top then top = p.position.y end
        if i > 8 and p.position.y >= ground - 1 then break end
    end
    return ground - top
end

test.step("measure a single jump")
local single = peak(false)
test.expect(single > 40, string.format("a jump must lift the player off the floor: reached %.1f", single))

test.step("measure a jump with a second jump in the air")
test.wait_until(function() return p.position.y >= ground - 1 end, 3, "the player back on the floor")
test.frames(4)
local double = peak(true)
test.expect(double > single + 40, string.format("the second jump must reach clearly above the single-jump peak: single jump %.1f, jump with a second jump %.1f", single, double))
