test.step("the torch lights the room and the skeleton poses")
test.wait_until(function() return torch ~= nil and torch.count > 0 end, 3, "torch particles appear")
test.expect(hero.bones.spine ~= nil, "the hero has a spine bone")
test.expect(hero.bones.spine.tip_y < hero.bones.spine.y, "the spine points up from the hips")
test.expect(hero.bones.head.tip_y < hero.bones.spine.tip_y, "the head sits above the spine")
test.expect(torch.emitting, "the torch keeps burning")

test.step("stopping the emitter lets the live flames finish")
torch.emitting = false
test.wait_until(function() return torch.count == 0 end, 3, "flames burn out")
