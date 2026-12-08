# Task 15 - navigation around a wall

Template `3d`. The untouched template has no `enemy`, so the baseline fails on the first assertion.

The acceptance proves the *path*, not just the arrival:

* fixture self-check: the straight line from the enemy to the player must cross the bounds of `wall` (a wall
  placed beside the path would make the task meaningless and fails here), and they start at least 6 units apart;
* the enemy must get within 2.0 units of the player within 25 s of game time;
* its centre must never be inside `wall:bounds()` - a straight-line walk into the wall (what a game without
  navigation does) fails here with the number of frames it spent inside;
* it must never move more than 0.3 units in one frame. The wall is only 0.6 units thick, so a teleport from one
  side to the other is always a bigger single-frame step than 0.3; walking is ~0.05 units per frame. That is what
  separates "walked around" from "jumped through".

The target of the walk is the player object; the prompt names `enemy` and `wall` but not the player, so the
acceptance looks for `player`, `Player` or `hero` and fails with a message when none exists.

Reference: `reference/main.luau` - two corner waypoints at the side of the wall, then the player; the wall is a
0.6 x 2.4 x 6 box between the enemy (z -7) and the player (z +7).

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":12,...,"message":"there is no scene object named 'enemy'"}
    reference exit 0  last step "the enemy walks to the player without crossing the wall", 4.3 s of game time

    wrong reference (walks straight through the wall), reference mode: exit 1
      "'enemy' was inside the bounds of 'wall' for 120 frames - it crossed the wall: expected 0, got 120"
