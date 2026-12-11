-- players: 2
-- Evaluator acceptance (owner: benchmark, not the game): two cubes, each player moves their own, and the host
-- sees the client's cube move.
-- Run: spark test <game> bench_accept --json   (the "-- players: 2" marker runs two instances on one in-process
-- network; the test connects them the way docs/api/tooling.md documents it, unless the game already connected)
--
-- The two cubes are checked after the session is up, not before: the shipped multiplayer template creates its
-- cubes when it hosts or when a peer joins, and the task text does not say the game must spawn them sooner.

local PORT = 7781

local function cube(n)
    return find("player" .. tostring(n))
end

local function describe(label, object, before)
    return string.format("%s.x %.2f -> %.2f", label, before, object.position.x)
end

test.step("the two players connect")
if test.player == 1 then
    if not net.is_host and not net.connected then
        local hosted, err = pcall(function() net.host({ port = PORT }) end)
        test.expect(hosted, "net.host failed: " .. tostring(err))
    end
    test.wait_until(function() return net.is_host or net.connected end, 8, "player 1 hosting")
end
test.sync("hosting", 15)
if test.player == 2 then
    if not net.connected then
        local joined, err = pcall(function() net.join("127.0.0.1:" .. PORT) end)
        if not joined then test.tap("j") end
    end
    test.wait_until(function() return net.connected end, 12, "player 2 connected to the host")
end
test.sync("connected", 20)

test.step("both cubes are in the scene")
test.wait_until(function() return cube(1) ~= nil and cube(2) ~= nil end, 10,
    "the cubes 'player1' and 'player2' in the scene after the session is up")
local mine = cube(test.player)
local other = cube(3 - test.player)
test.expect(mine ~= nil, "there is no object named " .. string.format("'player%d'", test.player))
test.expect(other ~= nil, "there is no object named " .. string.format("'player%d'", 3 - test.player))

test.step("one player's input must not move the other player's cube")
if test.player == 1 then
    local own0, other0 = mine.position.x, other.position.x
    test.hold("d", 0.5)
    test.frames(6)
    test.expect(mine.position.x - own0 >= 0.3,
        string.format("holding D moved player1 %.3f units along +X", mine.position.x - own0))
    test.expect(math.abs(other.position.x - other0) < 0.05,
        "player 2's cube moved from player 1's own input (" .. describe("player2", other, other0) .. "): each player must move only their own cube")
else
    test.frames(36)
end
test.sync("own", 20)

test.step("the host sees the client's cube move")
local own0, other0 = mine.position.x, other.position.x
if test.player == 1 then
    test.hold("d", 0.6)
else
    test.hold("a", 0.6)
end
test.frames(10)
local own_delta = mine.position.x - own0
local other_delta = other.position.x - other0
if test.player == 1 then
    test.expect(own_delta >= 0.3,
        string.format("player 1 moved its own cube %.3f units along +X", own_delta))
    test.expect(other_delta <= -0.2,
        "the host did not see the client's cube move: " .. describe("player2", other, other0) ..
        " while player 2 held A - the moves of player 2 never reached the host")
else
    test.expect(own_delta <= -0.3,
        string.format("player 2 moved its own cube %.3f units along +X", own_delta))
    test.expect(other_delta >= 0.2,
        "the client did not see the host's cube move: " .. describe("player1", other, other0) ..
        " while player 1 held D - the moves of player 1 never reached the client")
end
test.sync("moved", 20)
