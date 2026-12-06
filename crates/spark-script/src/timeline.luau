-- A timeline advances with game time. Equal-time cues keep their input order.
function timeline(cues)
    if type(cues) ~= "table" then error("timeline: expected a list of cues", 2) end
    if #cues > 4096 then error("timeline: at most 4096 cues", 2) end
    local entries, finish = {}, 0
    local count = 0
    for key in cues do
        if type(key) ~= "number" or key % 1 ~= 0 or key < 1 or key > #cues then
            error("timeline: cues must be a consecutive list", 2)
        end
        count += 1
    end
    if count ~= #cues then error("timeline: cues must be a consecutive list", 2) end
    for i, cue in cues do
        if type(cue) ~= "table" then error("timeline: cue " .. i .. " must be a table", 2) end
        for key in cue do
            if key ~= "at" and key ~= "action" and key ~= "target" and key ~= "to" and key ~= "duration" then
                error("timeline: unknown cue field '" .. tostring(key) .. "'", 2)
            end
        end
        local at, duration = cue.at or 0, cue.duration or 0
        if type(at) ~= "number" or at ~= at or at < 0 or at == math.huge then
            error("timeline: cue time must be finite and non-negative", 2)
        end
        if type(duration) ~= "number" or duration ~= duration or duration < 0 or duration == math.huge then
            error("timeline: duration must be finite and non-negative", 2)
        end
        local action = cue.action
        local target, goals = cue.target, cue.to
        if action ~= nil then
            if type(action) ~= "function" or target ~= nil or goals ~= nil or cue.duration ~= nil then
                error("timeline: an action cue only accepts at and action", 2)
            end
        elseif (type(target) ~= "table" and type(target) ~= "userdata") or type(goals) ~= "table" then
            error("timeline: a property cue needs target and to", 2)
        end
        local end_time = at + duration
        if end_time == math.huge then error("timeline: cue end time is too large", 2) end
        local copy = nil
        if goals then
            copy = {}
            for name, value in goals do
                if type(name) ~= "string" then error("timeline: property names must be strings", 2) end
                copy[name] = value
            end
        end
        entries[i] = { at = at, duration = duration, action = action, target = target, goals = copy, index = i }
        finish = math.max(finish, end_time)
    end
    table.sort(entries, function(a, b) return a.at < b.at or (a.at == b.at and a.index < b.index) end)
    local handle = { active = true, finished = false, paused = false, time = 0, duration = finish }
    function handle:pause() if self.active then self.paused = true end end
    function handle:resume() if self.active then self.paused = false end end
    function handle:cancel()
        if not self.active then return false end
        self.active = false
        return true
    end
    local function step()
        for _, cue in entries do
            if not handle.active then return end
            if handle.time >= cue.at and not cue.done then
                if cue.action then
                    cue.done = true
                    cue.action()
                else
                    if not cue.from then
                        cue.from = {}
                        for name in cue.goals do cue.from[name] = cue.target[name] end
                    end
                    local alpha = if cue.duration == 0 then 1 else math.clamp((handle.time - cue.at) / cue.duration, 0, 1)
                    for name, goal in cue.goals do cue.target[name] = lerp(cue.from[name], goal, alpha) end
                    cue.done = alpha >= 1
                end
            end
        end
    end
    task(function()
        while handle.active do
            if not handle.paused then
                local ok, err = pcall(step)
                if not ok then handle.active = false error(err) end
                if handle.active and handle.time >= finish then
                    handle.active, handle.finished = false, true
                    break
                end
            end
            wait_frames(1)
            if not handle.paused then handle.time = math.min(finish, handle.time + time.dt) end
        end
    end)
    return handle
end
