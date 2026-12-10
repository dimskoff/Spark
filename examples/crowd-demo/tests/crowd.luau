test.step("the crowd reaches its goals without jamming")
test.wait_until(function()
    for _, unit in agents do
        if not nav.arrived(unit) then
            return false
        end
    end
    return true
end, 40, "all thirty walkers reach their goals")
for i, unit in agents do
    test.expect(distance(unit.position, goals[i]) < 0.9, "agent " .. i .. " reached its goal")
end
test.expect(traversals > 0, "at least one walker used the runtime link")
