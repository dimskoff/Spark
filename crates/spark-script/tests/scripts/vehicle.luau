-- Vehicle contract: attach a raycast-wheel car to a dynamic body, drive it and read its state back.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

function start()
    spawn(Mesh.plane(60, 60), "gray", { body = "static" })
    local car = spawn(Mesh.box(1.8, 0.5, 4), "red", {
        position = vec3(0, 0.9, 0),
        body = { type = "dynamic", mass = 1200 },
    })
    local v = vehicle.attach(car, {
        wheels = {
            { position = vec3(-0.8, 0, -1.4), steer = true, drive = true },
            { position = vec3(0.8, 0, -1.4), steer = true, drive = true },
            { position = vec3(-0.8, 0, 1.4), brake = true },
            { position = vec3(0.8, 0, 1.4), brake = true },
        },
    })
    wait(2)
    expect(#v.wheels == 4, "one state per wheel, got " .. #v.wheels)
    for _, wheel in ipairs(v.wheels) do
        expect(wheel.contact, "every wheel touches the ground")
        expect(wheel.compression >= 0 and wheel.compression <= 1, "compression is 0..1, got " .. wheel.compression)
    end

    -- Inputs are clamped on write.
    v.throttle = 5
    expect(v.throttle == 1, "throttle clamps to 1, got " .. v.throttle)
    v.brake = -2
    expect(v.brake == 0, "brake clamps to 0, got " .. v.brake)

    v.throttle = 1
    wait(1.5)
    expect(v.speed > 1, "throttle drives forward, speed = " .. v.speed)
    v.throttle = 0
    v.brake = 1
    wait(2)
    expect(math.abs(v.speed) < 0.5, "brake stops the car, speed = " .. v.speed)

    v:detach()
    expect(not pcall(function()
        return v.speed
    end), "a detached handle raises an error")

    expect(not pcall(function()
        return vehicle.attach(spawn(Mesh.cube()), { wheels = {} })
    end), "an empty wheel list errors")
    local plain = spawn(Mesh.cube())
    expect(not pcall(function()
        return vehicle.attach(plain, { wheels = { { position = vec3(0, 0, 0) } } })
    end), "an object without a dynamic body errors")

    print("vehicle contract ok")
    quit()
end
