-- Reference solution (evaluator only): ten dynamic boxes named 'box1'..'box10' in a stack, and a heavy ball
-- named 'ball' that is pushed into the stack on SPACE, E, a click, or by itself after 1.5 s.

local BOXES, BOX_SIZE = 10, 0.9
local BALL_R, PUSH = 0.45, 120
local boxes, ball, launched

function start()
    background("#9cc8f0")
    sun(vec3(-0.5, -1, -0.3))
    ambient("#4a5068")
    spawn(Mesh.plane(30), "#5a8f4e", { body = "static" })
    boxes = {}
    for i = 1, BOXES do
        boxes[i] = spawn(Mesh.cube(BOX_SIZE), "#c8873a", {
            name = "box" .. i,
            position = vec3(0, BOX_SIZE / 2 + (i - 1) * BOX_SIZE, 0),
            body = { type = "dynamic", friction = 0.9 },
        })
    end
    ball = spawn(Mesh.sphere(BALL_R), "#e04848", {
        name = "ball",
        position = vec3(-3, BALL_R, 0),
        body = { type = "dynamic", shape = "sphere", radius = BALL_R, mass = 20, ccd = true },
    })
    launched = false
    camera.position = vec3(-3, 6, 12)
    camera:look_at(vec3(0, 2, 0))
end

function update()
    if not launched and (input.pressed("space") or input.pressed("e") or input.mouse_pressed("left") or time.elapsed > 1.5) then
        launched = true
        ball:impulse(vec3(PUSH, 0, 0))
    end
    camera.position = vec3(-3, 6, 12)
    camera:look_at(vec3(0, 2, 0))
end

function render()
    draw.text("SPACE / click - push the ball into the stack", 20, 20, { size = 20, color = "#ffffffaa" })
end
