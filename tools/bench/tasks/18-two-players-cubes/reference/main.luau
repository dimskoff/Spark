-- Reference solution (evaluator only, never given to the agent): two cubes named 'player1' and 'player2' on one
-- network. Each instance moves only its own cube and sends the new x to the other side.

local PORT = 7781
local SPEED = 3
local cubes = {}

local function my_name()
    return "player" .. tostring(net.id or 1)
end

function start()
    background("#101820")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(24), "#5a8f4e")
    cubes.player1 = spawn(Mesh.cube(), "#e04848", { name = "player1", position = vec3(-2, 0.5, 0) })
    cubes.player2 = spawn(Mesh.cube(), "#4867e0", { name = "player2", position = vec3(2, 0.5, 0) })
    camera.position = vec3(0, 9, 12)
    camera:look_at(vec3(0, 0, 0))
    net.on("pos", function(peer, data)
        local remote = cubes["player" .. tostring(peer)]
        if remote and type(data) == "table" and type(data.x) == "number" then
            remote.position = vec3(data.x, 0.5, 0)
        end
    end)
end

function update(dt)
    -- a key to start or join, so the game is playable without the evaluator
    if input.pressed("h") and not net.is_host and not net.connected then
        net.host({ port = PORT })
    end
    if input.pressed("j") and not net.is_host and not net.connected then
        net.join("127.0.0.1:" .. PORT)
    end

    if not net.connected then return end
    local me = cubes[my_name()]
    if not me then return end
    local move = 0
    if input.down("d") then move += 1 end
    if input.down("a") then move -= 1 end
    if move ~= 0 then
        me.position = me.position + vec3(move * SPEED * dt, 0, 0)
        net.send("all", "pos", { x = me.position.x })
    end
end

function render()
    draw.text("peer " .. tostring(net.id or "-") .. " - WASD moves your own cube, H hosts, J joins", 20, 20, { size = 20, shadow = true })
end