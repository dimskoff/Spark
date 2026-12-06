local map = Tilemap.load("a0042")
assert(map.columns == 5 and map.rows == 2)
assert(table.concat(map.layers, ",") == "world/ground,hidden/rules,foreground")
assert(map:get(-1, 0, "world/ground") == 1)
assert(map:get(0, 0, "world/ground") == 9)
assert(map:get(-2, 0, "world/ground") == 0)
local col, row = map:cell(-9, -1)
assert(col == -1 and row == 0)
assert(map:solid(-1, 0))

local x, y, hit = map:move(-16, -4, 2, 2, 10, 0)
assert(x == -13 and y == -4 and hit.right and not hit.left)
x, y, hit = map:move(-16, -8, 2, 2, 10, 0)
assert(math.abs(x + 6) < 0.0001 and y == -8 and not hit.right)

local layer = "hidden/rules"
local ok, err = pcall(function()
    map:autotile(1, 1, {1}, {[2] = 2}, layer)
end)
assert(not ok and string.find(tostring(err), "mask 8", 1, true), tostring(err))
assert(map:get(1, 1, layer) == 1 and map:get(2, 1, layer) == 1, "failed autotile left a partial edit")
assert(map:autotile(1, 1, {1}, {[2] = 2, [8] = 3}, layer) == 2)
assert(map:get(1, 1, layer) == 2 and map:get(2, 1, layer) == 3)

local function rejects(path, reason)
    local loaded, message = pcall(Tilemap.load, path)
    assert(not loaded and string.find(tostring(message), reason, 1, true), tostring(message))
end
rejects("maps/chapter one/bad atlas.tmj", "do not fit the atlas")
rejects("maps/chapter one/absolute.tmj", "expected a path relative to")

local terrain = group({position = vec3(14, 15, 7)})
local bake = {layer = "world/ground", collision_layer = "terrain", scale = 2}
assert(map:collide2d(terrain, bake) == 1)
local function ray(y)
    return physics2d.raycast(vec3(-18, y, 0), vec3(1, 0, 0), 40)
end
local hit = ray(10)
assert(hit.object == terrain and hit.distance == 10 and hit.point.x == -8)
assert(ray(3) == nil, "colliders ignore flips, parallax and tileset artwork offsets")
assert(not pcall(function() map:collide2d(terrain, {scale = 0}) end) and ray(10).object == terrain)
map:set(-1, 0, 0, "world/ground")
assert(map:collide2d(terrain, bake) == 0 and terrain.body2d == nil and ray(10) == nil)
map:set(-1, 0, 1, "world/ground")
-- Restore the original map (including artwork flip flags) for the draw assertions below.
map = Tilemap.load("a0042")
assert(map:autotile(1, 1, {1}, {[2] = 2, [8] = 3}, layer) == 2)
assert(map:collide2d(terrain, bake) == 1 and ray(10).object == terrain)

local small = Texture.load("art/small.png")
function render()
    draw.filter("linear")
    draw.push()
    draw.camera(80, 60)
    draw.tilemap(map, 14, 15)
    draw.pop()

    draw.layer("scene")
    draw.push()
    draw.translate(0.49, 0.65)
    draw.pixel_camera(76.5, 56)
    draw.sprite(small, 0, 0, {align = "topleft"})
    draw.pop()
end
