-- Regression: numbers must be finite and files must stay inside the game folder.
-- Every call below must fail with a clear error; none may be silently accepted.

local nan = 0 / 0
local inf = 1 / 0

local function fails(what, fn, expect)
    local ok, err = pcall(fn)
    assert(not ok, what .. " was accepted")
    if expect then
        assert(string.find(tostring(err), expect, 1, true), what .. ": error was '" .. tostring(err) .. "', expected it to mention '" .. expect .. "'")
    end
end

function start()
    -- NaN / infinity in numbers
    fails("every(NaN)", function() every(nan, function() end) end, "finite")
    fails("after(NaN)", function() after(nan, function() end) end, "finite")
    fails("after(inf)", function() after(inf, function() end) end, "finite")
    fails("Mesh.cube(NaN)", function() Mesh.cube(nan) end, "finite")
    fails("Mesh.sphere(inf)", function() Mesh.sphere(inf) end, "finite")
    fails("Mesh.box(NaN)", function() Mesh.box(1, nan, 1) end, "finite")
    fails("camera.fov = NaN", function() camera.fov = nan end, "finite")
    fails("camera.x = inf", function() camera.x = inf end, "finite")
    fails("vec3 position NaN", function() spawn(Mesh.cube(), "red", { position = vec3(nan, 0, 0) }) end, "finite")
    fails("scale inf", function() spawn(Mesh.cube(), "red", { scale = inf }) end, "finite")
    fails("Color.rgb(NaN)", function() Color.rgb(nan, 0, 0) end, "finite")
    fails("sun intensity NaN", function() sun(vec3(0, -1, 0), "white", nan) end, "finite")
    fails("fog NaN", function() fog("white", nan, 10) end, "finite")

    -- ranges
    fails("fov 0", function() camera.fov = 0 end, "between 1 and 179")
    fails("fov 200", function() camera.fov = 200 end, "between 1 and 179")
    fails("near 0", function() camera.near = 0 end, "greater than 0")
    fails("far below near", function() camera.far = camera.near / 2 end, "greater than camera.near")
    fails("Mesh.cube(-1)", function() Mesh.cube(-1) end, "greater than 0")
    fails("Mesh.sphere(0)", function() Mesh.sphere(0) end, "greater than 0")
    fails("Mesh.box width", function() Mesh.box(0, 1, 1) end, "greater than 0")
    fails("body mass 0", function() spawn(Mesh.cube(), "red", { body = { mass = 0 } }) end, "greater than 0")
    fails("body friction -1", function() spawn(Mesh.cube(), "red", { body = { friction = -1 } }) end, "0 or more")
    camera.fov = 60

    local cube = spawn(Mesh.cube(), "red", { body = "dynamic" })
    fails("mass NaN", function() cube.mass = nan end, "finite")
    fails("velocity NaN", function() cube.velocity = vec3(0, nan, 0) end, "finite")
    fails("rotate NaN", function() cube:rotate_y(nan) end, "finite")
    fails("position inf", function() cube.position = vec3(inf, 0, 0) end, "finite")
    fails("physics.gravity NaN", function() physics.gravity = vec3(0, nan, 0) end, "finite")

    -- the object is untouched by the rejected writes
    assert(cube.position.x == cube.position.x, "position became NaN")

    -- paths outside the game folder
    fails("Texture.load absolute", function() Texture.load("/etc/passwd") end, "inside the game folder")
    fails("Texture.load ..", function() Texture.load("../../../etc/passwd") end, "inside the game folder")
    fails("Texture.load drive", function() Texture.load("C:/Windows/win.ini") end, "inside the game folder")
    fails("Texture.load UNC", function() Texture.load("\\\\server\\share\\x.png") end, "inside the game folder")
    fails("Model.load ..", function() Model.load("../x.glb") end, "inside the game folder")
    fails("Font.load absolute", function() Font.load("/usr/share/fonts/x.ttf") end, "inside the game folder")
    fails("sound.play ..", function() sound.play("../x.wav") end, "inside the game folder")
    fails("Shader.load ..", function() Shader.load("../x.wgsl") end, "inside the game folder")
    fails("require drive", function() require("./C:/Windows/win") end)

    -- values that used to be quietly changed
    fails("sphere segments", function() Mesh.sphere(1, 2) end, "3 .. 256")
    fails("cylinder segments", function() Mesh.cylinder(1, 1, 1000) end, "3 .. 256")
    fails("checker size", function() Texture.checker("red", "blue", 8, 1) end, "2 .. 4096")
    fails("checker cells", function() Material.checker("red", "blue", 0) end, "greater than 0")
    fails("fog far <= near", function() fog("gray", 50, 10) end, "greater than near")
    fails("zero sun direction", function() sun(vec3(0, 0, 0)) end, "direction")
    fails("every times 0", function() every(1, function() end, 0) end, "whole number")
    fails("every times 2.5", function() every(1, function() end, { times = 2.5 }) end, "whole number")
    fails("fps without grid", function() draw.sprite(Texture.checker("red", "blue", 2, 8), 0, 0, { fps = 8 }) end, "grid")
    fails("0xAARRGGBB", function() spawn(Mesh.cube(), 0x80FF0000) end, "#rrggbbaa")
    -- angles: radians in code, degrees for camera.fov and a spot's angle; a mix-up is an error with the conversion
    local emitter = spawn(Mesh.cube(), "red")
    fails("spread in degrees", function() emitter:particles({ spread = 30 }) end, "math.rad(30)")
    emitter:particles({ spread = math.rad(30) })
    fails("spot angle", function() spawn(Mesh.cube(), "red", { light = { type = "spot", angle = 200 } }) end, "degrees")
    assert(off("no_such_event_here") == false, "off of an event nobody listens to is false")
    on("some_event", function() end)
    assert(off("some_event") == true)

    quit()
end
