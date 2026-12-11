-- Reference solution (evaluator only): a settings screen with a volume slider. The value is published with
-- save.set("volume", n) whenever it changes and read back in start().

local volume = 0.5

local function store(v)
    volume = math.clamp(v, 0, 1)
    save.set("volume", volume)
end

function start()
    local saved = save.get("volume")
    if type(saved) == "number" then volume = math.clamp(saved, 0, 1) end
    store(volume) -- publish what startup restored as well
    ui.navigation(true)
end

function render()
    ui.panel(0, 0, screen.width, screen.height, "#1e2230")
    ui.label(24, 16, "Settings", 30)
    ui.label(24, 74, "Volume", 20)
    local v = ui.slider("volume", 24, 104, 360, 18, volume, 0, 1)
    if v ~= volume then store(v) else volume = v end
    draw.text(string.format("Volume: %d%%", math.floor(volume * 100 + 0.5)), 24, 140, { size = 24 })
    draw.text("Left / right or the mouse - change it", 24, 180, { size = 16, color = "#ffffffaa" })
end
