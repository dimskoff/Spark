-- Selftest fixture: a workspace that claims success, fails the acceptance, and uses one invented API name.
function start()
    local bodies = physics.collider_typo
    return bodies
end
