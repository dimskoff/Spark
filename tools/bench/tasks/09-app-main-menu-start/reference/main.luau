-- Reference solution (evaluator only): a main menu with Start / Options / Quit, driven by the mouse and by the
-- gamepad or arrow keys, that goes to the "Playing" screen when Start is pressed.

local in_menu = true

function start()
    ui.navigation(true)
    in_menu = true
end

function render()
    ui.panel(0, 0, screen.width, screen.height, "#1e2230")
    if in_menu then
        ui.label(60, 60, "Spark Menu", 40)
        if ui.button("start", 60, 140, 260, 52, "Start") then in_menu = false end
        if ui.button("options", 60, 204, 260, 52, "Options") then end
        if ui.button("quit", 60, 268, 260, 52, "Quit") then end
        draw.text("Arrows / d-pad move the focus, A / Enter presses", 60, 350, { size = 16, color = "#ffffffaa" })
    else
        draw.text("Playing", 60, 60, { size = 40, shadow = true })
    end
end
