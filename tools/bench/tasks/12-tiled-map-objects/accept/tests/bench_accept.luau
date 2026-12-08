-- Evaluator acceptance (owner: benchmark, not the game): assets/level.tmj loaded as one object per tile.
-- Run: spark test <game> bench_accept --json
--
-- The map is the evaluator's own 4x4 Tiled JSON (9 filled cells over 4 columns and 3 rows). The test loads the
-- same file to know how many tiles there are, so the count is not a constant the game could hardcode.

test.step("assets/level.tmj loads as a Tiled map")
local ok, map = pcall(function() return Tilemap.load("assets/level.tmj") end)
test.expect(ok, "Tilemap.load('assets/level.tmj') failed: " .. tostring(map))

local filled = 0
for row = 1, map.rows do
    for column = 1, map.columns do
        if map:get(column, row) ~= 0 then filled += 1 end
    end
end
test.eq(filled, 9, "the provided map must have 9 filled cells (fixture self-check)")

test.step("the scene has one object named 'tile' per tile of the map")
test.wait(0.3)
local tiles = find_all("tile")
test.eq(#tiles, filled, string.format("the map has %d tiles, the scene has %d objects named 'tile'", filled, #tiles))

test.step("the tiles are laid out as the map's grid, not all in one place")
local function distinct(axis)
    local seen, count = {}, 0
    for _, tile in ipairs(tiles) do
        local value = string.format("%.2f", axis(tile))
        if not seen[value] then
            seen[value] = true
            count += 1
        end
    end
    return count
end
local counts = {
    distinct(function(tile) return tile:world_position().x end),
    distinct(function(tile) return tile:world_position().y end),
    distinct(function(tile) return tile:world_position().z end),
}
table.sort(counts, function(a, b) return a > b end)
test.eq(counts[1], 4, string.format("the 4 map columns should give 4 distinct tile positions on one axis, got %d (%s)", counts[1], table.concat(counts, ", ")))
test.eq(counts[2], 3, string.format("the 3 filled map rows should give 3 distinct tile positions on another axis, got %d (%s)", counts[2], table.concat(counts, ", ")))

test.step("no two tiles overlap")
local pairs_seen, overlapping = {}, 0
for _, tile in ipairs(tiles) do
    local p = tile:world_position()
    local key = string.format("%.2f/%.2f/%.2f", p.x, p.y, p.z)
    if pairs_seen[key] then overlapping += 1 end
    pairs_seen[key] = true
end
test.eq(overlapping, 0, "two or more tiles were placed at the same position")