-- Higher-level widgets of `ui`, written in Luau on top of ui.button / ui.scroll / ui.split / ui.panel / ui.label.
-- They follow the immediate-mode rules: call them every frame, keep the value they return. Only what must outlive a frame
-- and is not a value of the game (is a dropdown open, which tree node is expanded) is kept here, by widget id.
-- Loaded by ui_api.rs with the `ui` table as its argument.
local ui = ...

local open_dropdowns = {}
local expanded = {}

local ACCENT = "#ffd35a"

-- A row of tab buttons; returns the number of the selected tab.
function ui.tabs(id, x, y, w, h, names, selected)
    local count = #names
    if count == 0 then return selected end
    local cells = ui.split(x, y, w, h, "row", table.create(count, "*"), 4)
    for i, name in names do
        local c = cells[i]
        if ui.button(tostring(id) .. ":" .. i, c.x, c.y, c.w, c.h, tostring(name)) then selected = i end
        if i == selected then ui.panel(c.x, c.y + c.h - 3, c.w, 3, ACCENT) end
    end
    return selected
end

-- A button that opens a list of options below it; returns the number of the selected option. Draw it after the
-- widgets it may cover: the list is drawn over what was drawn before, but clicks also reach widgets under it.
function ui.dropdown(id, x, y, w, h, options, selected)
    local key = tostring(id)
    local current = options[selected]
    local text = (if current ~= nil then tostring(current) else "Select...") .. (if open_dropdowns[key] then "   ^" else "   v")
    if ui.button(key, x, y, w, h, text) then open_dropdowns[key] = not open_dropdowns[key] or nil end
    if open_dropdowns[key] then
        for i, option in options do
            local label = (if i == selected then "> " else "") .. tostring(option)
            if ui.button(key .. ":" .. i, x, y + h * i, w, h, label) then
                selected = i
                open_dropdowns[key] = nil
            end
        end
        local mx, my = screen.mouse()
        local outside = mx < x or mx > x + w or my < y or my > y + h * (#options + 1)
        if (input.mouse_pressed("left") and outside) or input.pressed("escape") then open_dropdowns[key] = nil end
    end
    return selected
end

-- A dialog in the middle of the screen over a dimmed backdrop. `body(x, y, w, h)` draws the content; returns true on
-- the frame it is closed (Close button or Escape). Skip the widgets below while it is open: they still get clicks.
function ui.modal(id, w, h, title, body)
    local sw, sh = screen.width, screen.height
    ui.panel(0, 0, sw, sh, "#000000aa")
    local x, y = (sw - w) / 2, (sh - h) / 2
    ui.panel(x, y, w, h, "#20242fff", "#5a6075")
    ui.label(x + 16, y + 12, title, 22)
    body(x + 16, y + 52, w - 32, h - 52 - 56)
    local closed = ui.button(tostring(id) .. ":close", x + w - 116, y + h - 48, 100, 36, "Close")
    return closed or input.pressed("escape")
end

-- A scrolling list of `count` rows of the same height; only the visible rows are drawn: `row(index, y, width)` is called
-- for rows 1..count that touch the area, so a list of a million rows costs a screenful. Returns how many rows it drew.
function ui.list(id, x, y, w, h, count, row_height, row)
    local drawn = 0
    ui.scroll(id, x, y, w, h, count * row_height, function(top)
        local first = math.max(0, math.floor((y - top) / row_height))
        local last = math.min(count - 1, math.ceil((y + h - top) / row_height))
        for i = first, last do
            row(i + 1, top + i * row_height, w)
            drawn += 1
        end
    end)
    return drawn
end

-- A table with a header row and a virtual list of rows. columns = { { title = "Name", width = "*" }, ... } (width: pixels
-- or "*" / "2*"); `cell(row, column, x, y, w, h)` draws one cell. Returns how many rows it drew.
function ui.table(id, x, y, w, h, columns, count, row_height, cell)
    local sizes = {}
    for i, column in columns do sizes[i] = column.width or "*" end
    local header = ui.split(x, y, w, row_height, "row", sizes, 0)
    for i, column in columns do ui.label(header[i].x + 6, y + 4, column.title, 16, ACCENT) end
    return ui.list(id, x, y + row_height, w, h - row_height, count, row_height, function(index, ry, rw)
        local cells = ui.split(x, ry, rw, row_height, "row", sizes, 0)
        for ci = 1, #columns do
            local c = cells[ci]
            cell(index, ci, c.x, c.y, c.w, c.h)
        end
    end)
end

-- A tree of { label = "Name", id = "optional stable id", children = { ... } } nodes drawn from (x, y), one row per node;
-- "+" / "-" open and close a node. Returns the path ("/Root/Child") of the node clicked this frame (or nil) and the
-- height the tree used.
function ui.tree(id, x, y, w, row_height, nodes)
    local key = tostring(id)
    local clicked = nil
    local row = 0
    local function walk(list, depth, prefix)
        for _, node in list do
            local path = prefix .. "/" .. tostring(node.id or node.label)
            local ry = y + row * row_height
            row += 1
            local indent = depth * 20
            local has_children = node.children ~= nil and #node.children > 0
            local open = expanded[key .. path]
            if has_children then
                if ui.button(key .. ":t:" .. path, x + indent, ry, row_height, row_height, if open then "-" else "+") then
                    expanded[key .. path] = not open or nil
                end
            end
            local label_x = x + indent + row_height + 4
            if ui.button(key .. ":n:" .. path, label_x, ry, w - (label_x - x), row_height, tostring(node.label)) then clicked = path end
            if has_children and open then walk(node.children, depth + 1, path) end
        end
    end
    walk(nodes, 0, "")
    return clicked, row * row_height
end

-- A yes/no dialog built on ui.modal: returns "ok" or "cancel" (Close, Escape) on the frame it is answered, nil while it is open.
function ui.confirm(id, title, message, ok_text)
    local answer = nil
    local closed = ui.modal(id, 420, 190, title, function(x, y, w, h)
        ui.label(x, y, message, 18)
        if ui.button(tostring(id) .. ":ok", x, y + h - 36, 140, 36, ok_text or "OK") then answer = "ok" end
    end)
    if answer then return answer end
    if closed then return "cancel" end
    return nil
end
