local target = { x = 0 }
local calls = {}
local sequence

function start()
    assert(not pcall(function() timeline({ { at = -1, action = function() end } }) end))
    assert(not pcall(function() timeline({ { duration = math.huge, target = target, to = { x = 1 } } }) end))
    sequence = timeline({
        { at = 0.1, action = function() table.insert(calls, "first") end },
        { at = 0.1, action = function() table.insert(calls, "second") end },
        { at = 0, target = target, to = { x = 10 }, duration = 0.5 },
    })
    wait(0.25)
    assert(sequence.active and target.x > 3 and target.x < 7)
    sequence:pause()
    local saved = target.x
    wait(0.2)
    assert(target.x == saved and sequence.paused)
    sequence:resume()
    wait(0.5)
    assert(sequence.finished and not sequence.active and target.x == 10)
    assert(calls[1] == "first" and calls[2] == "second")
    local cancelled = timeline({ { at = 0.2, action = function() error("cancelled cue ran") end } })
    assert(cancelled:cancel() and not cancelled:cancel())
    wait(0.3)
    assert(not cancelled.finished)
    quit()
end
