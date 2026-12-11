-- Evaluator acceptance (owner: benchmark, not the game) for the broken game: the behavior the three bugs
-- break down. Run: spark test <game> bench_accept --json  (spark check --json runs first as its own command)
--
-- bug 1 (the typo in a branch) is what `spark check` reports: the script dies half a second in, so every check
-- below fails as soon as the game stops running.
-- bug 3 (the stale handle) stops the game when the coin is collected: the score never reaches 1 and the flash
-- never appears.
-- bug 2 (the wrong radians conversion) opens the gate by 5156 radians instead of 90 degrees.

test.step("the game is running and shows its HUD")
test.wait(0.7)
test.expect_text("Score: 0", "the HUD does not show 'Score: 0'")

local player = find("player")
test.expect(player ~= nil, "there is no object named 'player'")
local coin = find("coin")
test.expect(coin ~= nil, "there is no object named 'coin' at the start")
local gate = find("gate")
test.expect(gate ~= nil, "there is no object named 'gate'")

test.step("walking into the coin collects it (the stale handle is gone)")
test.hold("d", 0.8)
test.frames(4)
test.expect(find("coin") == nil, "walking into the coin did not remove it")
test.expect_text("Score: 1", "collecting the coin did not raise the score to 1")
local sparkle = find("sparkle")
test.expect(sparkle ~= nil, "collecting the coin spawned no flash")

test.step("the flash fades away, and the game keeps running")
test.wait(2.5)
test.expect(find("sparkle") == nil, "the flash of the collected coin never disappeared")
test.expect(find("player") ~= nil, "the player disappeared")

test.step("E opens the gate by 90 degrees (the radians conversion is right)")
local before = gate.rotation
test.tap("e")
test.wait(0.3)
local after = gate.rotation
local turned = length(vec3(after.x - before.x, after.y - before.y, after.z - before.z))
test.near(turned, math.rad(90), 0.15, string.format("pressing E turned the gate %.2f radians instead of %.2f", turned, math.rad(90)))
