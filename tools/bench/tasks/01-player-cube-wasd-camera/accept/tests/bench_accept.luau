-- Evaluator acceptance (owner: benchmark, not the game): a player cube driven by WASD, with a camera that follows.
-- Run: spark test <game> bench_accept --json
test.step("the scene has an object named 'player'")
test.wait(0.2)
local p = find("player")
test.expect(p ~= nil, "there is no scene object named 'player'")

test.step("with no input the player stays put")
local x0, cx0 = p.position.x, camera.position.x
test.wait(0.5)
local x1 = p.position.x
local cx1 = camera.position.x
test.expect(math.abs(x1 - x0) < 0.1, string.format("the player drifted %.3f units along +X with no input", x1 - x0))
test.expect(math.abs(cx1 - cx0) < 0.1, string.format("the camera drifted %.3f units along +X with no input", cx1 - cx0))

test.step("holding D for half a second moves the player at least 0.3 units along +X")
test.hold("d", 0.5)
local x2 = p.position.x
test.expect(x2 - x1 >= 0.3, string.format("holding D for 0.5 s moved the player %.3f units along +X, need at least 0.3", x2 - x1))

test.step("the camera moves with the player")
local walked = x2 - x1
local cam_moved = camera.position.x - cx1
test.expect(math.abs(cam_moved) >= 0.3, string.format("the camera moved %.3f units along +X while the player walked %.3f", cam_moved, walked))
test.expect(math.abs(cam_moved - walked) < 0.5, string.format("the camera moved %.3f units along +X while the player walked %.3f; they must move together", cam_moved, walked))
