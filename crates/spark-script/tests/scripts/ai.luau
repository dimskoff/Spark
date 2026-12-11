-- AI contract: every behavior-tree node, the per-agent blackboard, sight cones, walls, hearing and separate.

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

local function agent(name)
    return group({ name = name })
end

function start()
    local a = agent("Tree A")
    local b = agent("Tree B")

    -- A bare function is an action.
    expect(ai.tree(function() return "success" end):tick(a) == "success", "a function node is an action")

    -- Sequence: runs in order and stops at a failure.
    local log = {}
    local sequence = ai.tree({ "sequence",
        { "action", function() log[#log + 1] = "one" return "success" end },
        { "action", function(_, board) log[#log + 1] = "two" board.step = (board.step or 0) + 1 return board.step == 1 and "running" or "success" end },
        { "action", function() log[#log + 1] = "three" return "success" end },
    })
    expect(sequence:tick(a, 0.1) == "running", "a sequence with a running child is running")
    expect(table.concat(log, ",") == "one,two", "a sequence remembers its running child: " .. table.concat(log, ","))
    expect(sequence:tick(a, 0.1) == "success", "the child then succeeds")
    expect(table.concat(log, ",") == "one,two,two,three", "the sequence resumed at the running child: " .. table.concat(log, ","))
    -- A condition is a gate: resuming at the running action re-checks it, so the branch stops when it turns false.
    local gate = true
    local gated = ai.tree({ "sequence",
        { "condition", function() return gate end },
        { "action", function() return "running" end },
    })
    expect(gated:tick(a, 0.1) == "running", "a true gate lets the sequence run")
    gate = false
    expect(gated:tick(a, 0.1) == "failure", "a sequence re-checks its condition and stops when it turns false")
    log = {}
    local fail = ai.tree({ "sequence",
        { "action", function() log[#log + 1] = "first" return "failure" end },
        { "action", function() log[#log + 1] = "second" return "success" end },
    })
    expect(fail:tick(a, 0.1) == "failure" and #log == 1, "a sequence stops at the first failure")

    -- Selector: tries children until one runs or succeeds.
    log = {}
    local selector = ai.tree({ "selector",
        { "action", function() log[#log + 1] = "no" return "failure" end },
        { "action", function() log[#log + 1] = "yes" return "success" end },
        { "action", function() log[#log + 1] = "never" return "success" end },
    })
    expect(selector:tick(a, 0.1) == "success" and table.concat(log, ",") == "no,yes", "a selector stops at the first success")

    -- A selector is reactive: an earlier child is tested again every tick, so a higher-priority branch can interrupt.
    log = {}
    local priority = false
    local reactive = ai.tree({ "selector",
        { "sequence",
            { "condition", function() return priority end },
            { "action", function() log[#log + 1] = "priority" return "success" end },
        },
        { "action", function() log[#log + 1] = "patrol" return "running" end },
    })
    expect(reactive:tick(a, 0.1) == "running", "the lower-priority branch runs while the condition is false")
    priority = true
    expect(reactive:tick(a, 0.1) == "success", "a higher-priority branch interrupts the running one")
    expect(table.concat(log, ",") == "patrol,priority", "the selector re-tested its first child: " .. table.concat(log, ","))

    -- Parallel: every child ticks; all successes succeed, any failure fails.
    local n = 0
    local parallel = ai.tree({ "parallel",
        { "action", function() return "success" end },
        { "action", function(_, board) board.n = (board.n or 0) + 1 return board.n > 1 and "success" or "running" end },
    })
    expect(parallel:tick(a, 0.1) == "running", "parallel waits for every child")
    expect(parallel:tick(a, 0.1) == "success", "parallel succeeds when all children have")
    local failing = ai.tree({ "parallel",
        { "action", function() return "success" end },
        { "action", function() return "failure" end },
    })
    expect(failing:tick(a, 0.1) == "failure", "parallel fails when a child fails")

    -- Inverter and succeeder.
    expect(ai.tree({ "inverter", { "action", function() return "success" end } }):tick(a, 0.1) == "failure", "inverter flips success")
    expect(ai.tree({ "inverter", { "action", function() return "failure" end } }):tick(a, 0.1) == "success", "inverter flips failure")
    expect(ai.tree({ "succeeder", { "action", function() return "failure" end } }):tick(a, 0.1) == "success", "succeeder never fails")

    -- Repeat: n successful passes, one pass per tick; zero repeats forever.
    local repeat_tree = ai.tree({ "repeat", 2, { "action", function(_, board) board.runs = (board.runs or 0) + 1 return "success" end } })
    expect(repeat_tree:tick(a, 0.1) == "running", "the first repeat pass leaves the tree running")
    expect(repeat_tree:tick(a, 0.1) == "success", "the second pass completes repeat(2)")
    expect(repeat_tree:blackboard(a).runs == 2, "repeat ran the action twice")
    local forever = ai.tree({ "repeat", 0, { "action", function(_, board) board.runs = (board.runs or 0) + 1 return "success" end } })
    expect(forever:tick(a, 0.1) == "running" and forever:tick(a, 0.1) == "running", "repeat(0) keeps running")

    -- Cooldown: failure while cooling down, then the child runs again.
    local cooldown = ai.tree({ "cooldown", 0.5, { "action", function(_, board) board.runs = (board.runs or 0) + 1 return "success" end } })
    expect(cooldown:tick(a, 0.1) == "success", "cooldown lets the child run")
    expect(cooldown:tick(a, 0.1) == "failure", "cooldown refuses while cooling down")
    expect(cooldown:tick(a, 0.5) == "success", "cooldown ends when the time passes")
    expect(cooldown:blackboard(a).runs == 2, "cooldown ran the action twice")

    -- Wait: running until the time passes; with a child it ticks the child afterwards.
    local waiter = ai.tree({ "wait", 0.5 })
    expect(waiter:tick(a, 0.2) == "running", "wait is running before its time")
    expect(waiter:tick(a, 0.3) == "success", "wait succeeds when its time passes")
    expect(waiter:tick(a, 0.1) == "running", "wait starts its time again")
    local waited_child = ai.tree({ "wait", 0.1, { "action", function() return "success" end } })
    expect(waited_child:tick(a, 0.1) == "success", "wait runs its child after the time")

    -- Conditions accept booleans; invalid results are errors, not silent successes.
    expect(ai.tree({ "condition", function() return true end }):tick(a, 0.1) == "success", "a true condition succeeds")
    expect(ai.tree({ "condition", function() return false end }):tick(a, 0.1) == "failure", "a false condition fails")
    expect(not pcall(function() return ai.tree({ "action", function() return "ok" end }):tick(a, 0.1) end), "an unknown action status errors")

    -- Blackboards are per agent, and reset drops them.
    local counted = ai.tree({ "action", function(_, board) board.hits = (board.hits or 0) + 1 return "success" end })
    counted:tick(a, 0.1)
    counted:tick(a, 0.1)
    counted:tick(b, 0.1)
    expect(counted:blackboard(a).hits == 2 and counted:blackboard(b).hits == 1, "each agent has its own blackboard")
    expect(counted:blackboard(a) ~= counted:blackboard(b), "blackboards are different tables")
    counted:reset(a)
    expect(counted:blackboard(a).hits == nil, "reset drops the agent's blackboard")

    -- ---------------------------------------------------------------- perception

    local guard = spawn(Mesh.cube(), "white", { position = vec3(0, 0.5, 0) })
    local front = spawn(Mesh.cube(), "red", { position = vec3(0, 0.5, -5) })
    local back = spawn(Mesh.cube(), "green", { position = vec3(0, 0.5, 5) })
    local side = spawn(Mesh.cube(), "blue", { position = vec3(3, 0.5, -3) })
    local far = spawn(Mesh.cube(), "gray", { position = vec3(0, 0.5, -30) })
    local eyes = ai.perceive(guard, {
        sight = { range = 20, fov_deg = 120, targets = { front, back, side, far }, memory = 0.5 },
    })
    expect(eyes:sees(front), "a target in front is seen")
    expect(not eyes:sees(back), "a target behind the cone is not seen")
    expect(not eyes:sees(far), "a target beyond the range is not seen")
    expect(eyes:sees(side), "a target at the edge of the cone is seen")
    local visible = eyes:visible()
    expect(#visible == 2 and visible[1] == front and visible[2] == side, "visible() lists the targets seen now")

    -- A wall blocks the line of sight; the last-known position stays until its memory runs out.
    spawn(Mesh.box(2, 3, 0.2), "#666666", { position = vec3(0, 1.5, -2.5), body = "static" })
    expect(not eyes:sees(front), "a wall blocks the sight")
    expect(eyes:last_known(front) ~= nil, "the last sighting is remembered")
    expect(distance(eyes:last_known(front), front:world_position()) < 0.01, "the memory holds the seen position")
    wait(0.6)
    expect(eyes:last_known(front) == nil, "the last-known position decays")
    eyes:forget(front)
    expect(eyes:last_known(front) == nil, "forget drops a sighting")

    -- Hearing: range, loudness and decay.
    local ears = ai.perceive(guard, { hearing = { range = 10, memory = 0.5 } })
    expect(ai.noise(vec3(0, 0, -5), 1) == 1, "a normal noise reaches the listener")
    expect(#ears:heard() == 1 and distance(ears:heard()[1].position, vec3(0, 0, -5)) < 0.01, "the heard position is kept")
    expect(ai.noise(vec3(0, 0, -30), 1) == 0, "a quiet noise out of range is not heard")
    expect(ai.noise(vec3(0, 0, -15), 2) == 1, "loudness scales the hearing range")
    wait(0.6)
    expect(#ears:heard() == 0, "heard noises decay")

    -- Separation pushes plain objects apart.
    local p = group({ position = vec3(0, 0, 0) })
    local q = group({ position = vec3(0.1, 0, 0) })
    wait_frames(1)
    ai.separate({ p, q }, { radius = 1, strength = 2 })
    expect(distance(p.position, q.position) > 0.1, "separate pushes close objects apart")

    print("ai contract ok")
    quit()
end
