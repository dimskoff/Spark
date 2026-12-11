-- Reference solution (evaluator only): the platformer plus a moving platform named 'platform'. A player
-- standing on the deck keeps its place on it while the deck moves sideways.
local JUMP, SPEED = 660, 320
local PLATFORM_HOME, PLATFORM_SWING, PLATFORM_RATE = 230, 60, 0.9
local PLATFORM_Y, PLATFORM_HALF_W, PLATFORM_HALF_H = 560, 70, 12
local spots = { vec3(195, 615, 0), vec3(500, 478, 0), vec3(890, 615, 0) }
local map, atlas, coins, platform
local vy, face_left = 0, false
local riding, ride_offset = false, 0
local motion = { snap = 2 }

function start()
    input.bind({ left = { "a", "left" }, right = { "d", "right" }, jump = { "space", "w", "up" } })
    physics2d.gravity = vec3(0, 1400, 0) -- world units are virtual pixels in this game
    map = Tilemap.load("assets/terrain/valley.tmj")
    atlas = Texture.load("assets/terrain/valley.png")
    local ground = group({ name = "Cliffside terrain" })
    map:collide2d(ground, { collision_layer = "terrain" })

    player = group({ name = "Runner", position = vec3(80, 500, 0), body2d = {
        type = "kinematic", size = vec3(28, 40, 0), layer = "player",
    } })
    collected, grounded = 0, false
    riding, ride_offset = false, 0
    coins = {}
    for i, p in spots do
        local coin = group({ name = "Coin " .. i, position = p, body2d = {
            type = "static", shape = "circle", radius = 12, layer = "pickup", sensor = true,
        } })
        coins[i] = coin
        coin:on("collision2d", function(other, info)
            if other == player and info.sensor and coin:exists() then
                collected += 1
                coin:destroy()
            end
        end)
    end

    platform = group({ name = "platform", position = vec3(PLATFORM_HOME, PLATFORM_Y, 0), body2d = {
        type = "kinematic", size = vec3(PLATFORM_HALF_W * 2, PLATFORM_HALF_H * 2, 0), layer = "terrain",
    } })
end

function fixed_update(dt)
    local dir = input.axis("left", "right")
    if dir ~= 0 then face_left = dir < 0 end

    -- 1. the platform moves along its track
    local nx = PLATFORM_HOME + math.sin(time.elapsed * PLATFORM_RATE) * PLATFORM_SWING
    platform.position = vec3(nx, PLATFORM_Y, 0)
    local deck = PLATFORM_Y - PLATFORM_HALF_H

    -- 2. the player moves under its own power and gravity
    if input.action_pressed("jump") and grounded then vy = -JUMP end
    vy += physics2d.gravity.y * dt
    local dy = vy * dt
    local moved, landed = player:move2d(vec3(dir * SPEED * dt, dy, 0), motion)
    grounded = landed
    if grounded or (dy < 0 and moved.y > dy + 0.2) then vy = 0 end

    -- 3. the deck is solid: a rider keeps its place on it while the deck slides underneath
    local feet = player.y + 20
    local over = math.abs(player.x - platform.x) < PLATFORM_HALF_W + 4
    if over and vy >= 0 and math.abs(feet - deck) < 10 then
        if not riding then
            riding = true
            ride_offset = player.x - platform.x
        end
        if dir ~= 0 then ride_offset += dir * SPEED * dt end
        ride_offset = math.clamp(ride_offset, -(PLATFORM_HALF_W - 6), PLATFORM_HALF_W - 6)
        player.position = vec3(platform.x + ride_offset, deck - 20, 0)
        vy, grounded = 0, true
    else
        riding = false
    end
end

function render()
    draw.layer("scene")
    draw.rect(0, 0, screen.width, screen.height, "#101d37")
    local half = screen.width / 2
    local cx = math.clamp(player.x, half, math.max(half, map.width - half))
    draw.push()
    draw.pixel_camera(cx, 360)
    draw.circle(1060, 190, 75, "#325782")
    draw.circle(1060, 190, 58, "#6ba1bc")
    draw.polygon({ 0, 650, 260, 410, 490, 650 }, "#1e3554")
    draw.polygon({ 180, 650, 580, 330, 900, 650 }, "#223e5b")
    draw.polygon({ 630, 650, 990, 390, 1280, 630, 1280, 680 }, "#1e3554")
    draw.tilemap(map, 0, 0)
    draw.rect(platform.x - PLATFORM_HALF_W, platform.y - PLATFORM_HALF_H, PLATFORM_HALF_W * 2, PLATFORM_HALF_H * 2, "#c8873a")
    for _, coin in coins do
        if coin:exists() then
            draw.circle(coin.x, coin.y, 12, "#df9f46")
            draw.circle(coin.x - 1, coin.y - 2, 8, "#ffdf84")
        end
    end
    draw.sprite(atlas, player.x, player.y, { region = {64, 0, 32, 32}, w = 44, h = 50, flip_x = face_left })
    draw.pop()
    draw.layer("ui")
    draw.rect(40, 32, 208, 58, "#1e3554")
    draw.text("Coins: " .. collected .. "/" .. #spots, 60, 43, { size = 30 })
    draw.text("A/D  Run      SPACE  Jump      ride the moving platform", 40, 106, { size = 20, color = "#9fbfdd" })
end
