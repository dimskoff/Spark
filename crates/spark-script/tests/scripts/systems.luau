-- Input actions, localization and scene snapshots (runs headless from a temp folder with locales/).

local function expect(cond, msg)
    if not cond then
        error("FAIL: " .. msg, 2)
    end
end

local function check_actions()
    expect(not pcall(input.action, "jump"), "unknown action is an error")
    input.bind({ jump = { "space", "pad:a" }, fire = "mouse:left" })
    input.bind("left", "a")
    expect(not input.action("jump") and input.strength("jump") == 0, "up")
    expect(input.axis("left", "jump") == 0, "axis")
    expect(input.bindings("jump")[2] == "pad:a", "bindings of one")
    expect(input.bindings().fire[1] == "mouse:left", "all bindings")
    input.bind(input.bindings())
    expect(not pcall(input.bind, "x", "spacebar"), "unknown key")
    local ok, err = pcall(input.action, "jmup")
    expect(not ok and string.find(tostring(err), "did you mean 'jump'", 1, true) ~= nil, "did you mean: " .. tostring(err))
    expect(input.captured() == nil, "nothing captured")
end

local function check_locale()
    locale.load("locales/texts.csv")
    locale.load("locales/de.json")
    expect(tr("play") == "Play", "default language")
    locale.language = "ru"
    expect(tr("play") == "Играть", "ru")
    expect(tr("coins", { count = 3 }) == "3 монеты", "plural")
    locale.language = "de"
    expect(tr("menu.quit") == "Ende" and tr("play") == "Play", "json and fallback")
    expect(tr("nothing") == "nothing" and not locale.has("nothing"), "missing key")
    expect(#locale.languages() == 3, "languages")
    expect(not pcall(locale.load, "locales/none.json"), "missing file")
    expect(not pcall(function() return (locale :: any).langauge end), "unknown member")
end

local function check_snapshot()
    local box = spawn(Mesh.cube(), "red", { name = "box", position = vec3(1, 2, 3), body = { type = "dynamic", gravity_scale = 0 } })
    local text = scene.snapshot()
    box.x = 9
    spawn(Mesh.cube(), "blue", { name = "other" })
    save.set("slot", { scene = text })
    scene.restore(save.get("slot").scene)
    expect(find("other") == nil, "what came later is gone")
    local back = find("box")
    expect(back ~= nil and back.x == 1 and back.body == "dynamic", "restored")
    expect(not pcall(scene.restore, "nonsense ["), "broken text is an error")
    expect(find("box") ~= nil, "and leaves the scene")
end

local function check_ui()
    local text, done = ui.text_field("name", 10, 10, 100, 20, "abc", { hint = "Name", max = 5 })
    expect(text == "abc" and not done, "text field returns its text")
    expect(not ui.focused(), "nothing focused")
    local top
    ui.scroll("list", 0, 0, 100, 50, 300, function(t)
        top = t
        ui.button("in", 0, t, 50, 20, "x")
    end)
    expect(top == 0, "scroll starts at the top")
    expect(not pcall(ui.scroll, "list", 0, 0, 100, 50, 300, function() error("boom") end), "errors come out")
    local cells = ui.split(0, 0, 100, 30, "row", { 20, "*", "3*" }, 0)
    expect(#cells == 3 and cells[2].x == 20 and cells[2].w == 20 and cells[3].w == 60, "split")
    expect(not pcall(ui.split, 0, 0, 1, 1, "row", { "x" }), "bad size")
    expect(ui.navigation() == false and ui.navigation(true) == true, "navigation")
    ui.navigation(false)
end

local function check_spawn_tables_and_free()
    local a = spawn(Mesh.cube(), { position = vec3(0, 7, 0), color = "red" })
    expect(a.y == 7 and tostring(a.color) == tostring(spawn(Mesh.cube(), "red").color), "props as the second argument")
    expect(spawn(Mesh.cube(), {}).color ~= nil and tostring(spawn(Mesh.cube(), {}).color) == "#ffffff", "empty table = white")
    expect(tostring(spawn(Mesh.cube(), { 1, 0, 0 }).color) == "#ff0000", "a color table")
    expect(tostring(spawn(Mesh.cube(), { r = 0, g = 1, b = 0 }).color) == "#00ff00", "a named color table")
    expect(not pcall(spawn, Mesh.cube(), { position = vec3(0, 0, 0) }, { name = "x" }), "two property tables")
    expect(not pcall(spawn, Mesh.cube(), { positoin = vec3(0, 0, 0) }), "misspelled property")
    expect(not pcall(background, { position = 1 }), "not a color")
    local m = Mesh.custom({ vec3(0, 0, 0), vec3(1, 0, 0), vec3(0, 1, 0) }, { 1, 2, 3 })
    local o = spawn(m, "red")
    m:free()
    o:destroy()
    expect(not pcall(function() Mesh.cube():free() end), "shared meshes are not freed")
    expect(tostring(Texture.solid("red")) == tostring(Texture.solid("red")), "the same texture once")
end

function start()
    check_spawn_tables_and_free()
    check_ui()
    check_actions()
    check_locale()
    check_snapshot()
    quit()
end
