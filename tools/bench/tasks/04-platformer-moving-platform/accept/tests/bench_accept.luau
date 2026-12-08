-- Evaluator acceptance: a moving platform named 'platform' that carries the player.
-- Run: spark test <game> bench_accept --json
local function the_player()
    local p = find("player")
    if p then return p end
    p = find("Runner")
    if p then return p end
    return player
end

test.step("there is a platform named 'platform' that moves")
test.wait(0.3)
local pf = find("platform")
test.expect(pf ~= nil, "there is no scene object named 'platform'")
local p = the_player()
test.expect(p ~= nil, "there is no player object in the scene")

local floor_x = p.position.x
local pf0 = pf.position.x
test.wait(0.6)
local pf_moved = math.abs(pf.position.x - pf0)
test.expect(pf_moved > 0.5, string.format("the platform must move while the player does nothing: it moved %.2f units", pf_moved))
test.expect(math.abs(p.position.x - floor_x) < 0.5, string.format("with no input and the player on the floor its X must not change: moved %.2f units", p.position.x - floor_x))

test.step("the player is put on the platform")
p.position = vec3(pf.position.x, pf.position.y - 60, 0)
test.frames(40)
test.expect(math.abs(p.position.y - pf.position.y) < 70, string.format("the player did not land on the platform: player y %.1f, platform y %.1f", p.position.y, pf.position.y))

test.step("the player's X follows the platform's X within 0.3 units with no input")
-- the place the player has on the deck must not change while the deck slides underneath it
local seat = p.position.x - pf.position.x
local worst, before = 0, pf.position.x
for i = 1, 90 do
    test.frames(1)
    worst = math.max(worst, math.abs((p.position.x - pf.position.x) - seat))
end
local travelled = math.abs(pf.position.x - before)
test.expect(travelled > 0.5, string.format("the platform must keep moving while it is ridden: it moved %.2f units", travelled))
test.expect(worst <= 0.3, string.format("while riding, the player's X must follow the platform's X within 0.3 units: it slipped %.2f units on the deck", worst))
