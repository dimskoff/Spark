-- Reference solution (evaluator only, never given to the agent): the HUD text in English and Russian,
-- switched with L through the locale API.

local language = "en"

function start()
    locale.load("locales/texts.csv")
    locale.language = "en"
end

function update(dt)
    if input.pressed("l") then
        language = if language == "en" then "ru" else "en"
        locale.language = language
    end
end

function render()
    draw.text(tr("health") .. ": 100", 40, 40, { size = 40, shadow = true })
    draw.text("L - language", 40, 100, { size = 18, color = "#ffffffaa" })
end
