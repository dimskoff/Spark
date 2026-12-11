-- Evaluator acceptance (owner: benchmark, not the game): the best-runs table in save.get('best').
-- Run: spark test <game> bench_accept --json
--
-- The game drives its own runs: seven runs are played and ended through the keys a score game would use
-- (space / e / enter), with a different amount of walking in each run so the scores are not all equal.
-- What is checked is the contract: save.get('best') is a list of at most five scores, highest first.

local function score_of(entry)
    if type(entry) == "number" then return entry end
    if type(entry) == "table" and type(entry.score) == "number" then return entry.score end
    return nil
end

local function describe(v)
    if type(v) == "table" then
        local parts = {}
        for i = 1, math.min(#v, 8) do parts[i] = tostring(score_of(v[i])) end
        return "{" .. table.concat(parts, ",") .. "}"
    end
    return tostring(v)
end

test.step("an empty save has no best-runs table")
save.clear()
test.frames(2)
local start_best = save.get("best")
test.expect(start_best == nil or (type(start_best) == "table" and #start_best == 0),
    "save.get('best') already holds a table before the first run: " .. describe(start_best))

local KEYS = { "space", "e", "enter" }

test.step("seven runs never leave more than five entries, and five after the seventh")
for run = 1, 7 do
    -- a different amount of play per run, so a table of identical scores is not what we test
    test.hold(run % 2 == 0 and "d" or "a", 0.10 * run)
    test.hold("w", 0.10 * run)
    -- end the run: the plausible keys of a score game, whichever one the game listens to
    for _, key in ipairs(KEYS) do
        test.tap(key)
        test.frames(1)
    end
    test.frames(2)
    local mid = save.get("best")
    if type(mid) == "table" then
        test.expect(#mid <= 5,
            string.format("save.get('best') holds %d entries after %d runs; the contract allows at most 5: %s",
                #mid, run, describe(mid)))
    end
end

test.step("after more than five runs the table holds the five highest scores, highest first")
local best = save.get("best")
test.expect(type(best) == "table", "save.get('best') is not a table after seven runs: " .. tostring(best))
test.eq(#best, 5, "save.get('best') must hold 5 entries after seven runs, got " .. tostring(#best) .. ": " .. describe(best))
local previous = nil
for i = 1, #best do
    local score = score_of(best[i])
    test.expect(score ~= nil, string.format("entry %d of save.get('best') is not a score: %s", i, tostring(best[i])))
    if previous ~= nil then
        test.expect(previous >= score,
            string.format("save.get('best') is not highest first: entry %d is %s, entry %d is %s (%s)",
                i - 1, tostring(previous), i, tostring(score), describe(best)))
    end
    previous = score
end

test.step("three more runs keep the table at five entries")
for run = 1, 3 do
    test.hold("d", 0.15 * run)
    for _, key in ipairs(KEYS) do
        test.tap(key)
        test.frames(1)
    end
    test.frames(2)
end
local after = save.get("best")
test.expect(type(after) == "table", "save.get('best') stopped being a table after ten runs: " .. tostring(after))
test.eq(#after, 5, "save.get('best') must still hold 5 entries after ten runs, got " .. tostring(#after) .. ": " .. describe(after))
