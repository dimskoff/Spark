test.step("all units reach their own goals around the wall")
test.wait_until(function()
    return nav.arrived(units[1]) and nav.arrived(units[2]) and nav.arrived(units[3])
end, 20, "units reach their goals")
for i, unit in units do
    test.expect(distance(unit.position, goals[i]) < 0.7, "unit " .. i .. " reached its goal")
end
