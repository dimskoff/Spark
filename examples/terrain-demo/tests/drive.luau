test.step("the car lands on the terrain heightfield")
test.wait_until(function()
    return v.wheels[1].contact and v.wheels[2].contact
end, 5, "the front wheels touch the terrain")
local x, z = car.position.x, car.position.z
local surface = ground:height(x, z)
test.expect(car.position.y > surface - 0.2, "the car rests on the surface, not inside it")
test.expect(car.position.y < surface + 2.0, "the car rests on the surface, not on a floating collider")

test.step("sculpting raises the sampled surface")
local before = ground:height(6, 6)
ground:set_height(6, 6, 8, 3)
test.expect(ground:height(6, 6) > before + 1.5, "the sculpt raised the height in the middle of the brush")
