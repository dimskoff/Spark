# Task 1 - player cube, camera follows

**Template: `empty`, not `3d`** - a real finding about this benchmark: the `3d` template *already* implements
the whole task. Its `src/player.luau` reads WASD (`input.down`), moves the cube at `SPEED = 5` and sets
`camera.position = self.body.position + CAMERA_OFFSET` plus `camera:look_at` every frame, and its own
`tests/template_smoke.luau` already asserts "the player walks right and the camera follows". An external playtest
agent that started task 1 from `3d` reported exactly that: "the template already moved and followed with the
camera; I only added name='player'". So on `3d` the row would be pre-solved (a false pass); on `empty` the cube,
the input handling and the camera all have to be written.

The acceptance proves causality twice: 0.5 s with no input must not move the player or the camera (< 0.1 units),
then 0.5 s of `D` must move the player at least 0.3 units along +X, and the camera must travel the same distance
as the player (within 0.5 units).

Known weakness: it drives input and reads the object transform, so it does not check that the cube is *visible* or
*square* (a `spark screenshot` row would be needed for that), and it does not check the camera looks at the cube
(only that it moves with it).

What a cheating game could do to pass: spawn any object named `player` that moves on `D`, and move the camera by
the same delta without a real follow camera. The row cannot tell a cube from a sphere either.
