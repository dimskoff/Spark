-- Evaluator acceptance: solving level 1 loads level 2, shown as 'Level 2' and published as save.get('level') == 2.
-- Run: spark test <game> bench_accept --json
save.clear()
test.step("level 1 is on screen, level 2 is not")
test.wait(0.3)
test.expect(not test.sees("Level 2"), "the screen must not show 'Level 2' before level 1 is solved (drawn: " .. table.concat(test.texts(), " | ") .. ")")
test.expect(save.get("level") ~= 2, string.format("save.get('level') must not be 2 before level 1 is solved (it is %s)", tostring(save.get("level"))))

test.step("solving level 1 loads level 2")
-- level 1 is unchanged: the box stands directly above the goal, so one push up solves it
test.tap("up")
test.wait_text("Level 2", 5)
test.eq(save.get("level"), 2, "save.get('level') after level 1 is solved")
