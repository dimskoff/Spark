-- Evaluator acceptance: an ammo counter that counts shots down and a reload on R.
-- Run: spark test <game> bench_accept --json
test.step("the HUD shows 'Ammo: 30'")
test.wait(0.3)
test.expect_text("Ammo: 30")

test.step("each shot shows one fewer round")
test.click()
test.frames(3)
test.expect_text("Ammo: 29")
test.expect(not test.sees("Ammo: 30"), "after one shot the HUD must not still show 'Ammo: 30' (drawn: " .. table.concat(test.texts(), " | ") .. ")")
test.click()
test.frames(3)
test.expect_text("Ammo: 28")
test.expect(not test.sees("Ammo: 29"), "after two shots the HUD must not still show 'Ammo: 29' (drawn: " .. table.concat(test.texts(), " | ") .. ")")

test.step("pressing R shows 'Ammo: 30' again")
test.tap("r")
test.frames(3)
test.expect_text("Ammo: 30")
test.expect(not test.sees("Ammo: 28"), "after the reload the HUD must not still show 'Ammo: 28' (drawn: " .. table.concat(test.texts(), " | ") .. ")")

test.step("the reloaded magazine counts down again")
test.click()
test.frames(3)
test.expect_text("Ammo: 29")
test.expect(not test.sees("Ammo: 30"), "one shot after the reload must leave one round fewer than 30 (drawn: " .. table.concat(test.texts(), " | ") .. ")")
