# Task 16 - a door that opens on E with a tween

Template `3d`. The untouched template has no `door`, so the baseline fails on the first assertion.

The test reads the door with `find("door").rotation` (a euler vector in radians) and checks four things:

1. 0.4 s with no input changes the rotation by less than 0.01 radians (a door that creaks by itself fails);
2. pressing E (tap = one frame down, one frame up) changes the rotation by at least 0.8 radians, about 45
   degrees - a door that only jiggles fails;
3. at least three sampled frames show an angle strictly between the closed and the open pose (more than 0.1
   radians from each). `tween(door, { rotation = ... }, 0.8)` at 60 Hz gives about 48 in-between frames, while a
   door that assigns the target rotation once gives none - that is what separates a tween from a snap;
4. after it settles the rotation changes by less than 0.02 radians in 0.5 s (no endless spin, no bounce).

Reference: `reference/main.luau` - E toggles open/closed with `tween(door, { rotation = vec3(0, math.rad(90), 0) },
0.8, "out_cubic")`.

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":9,...,"message":"there is no scene object named 'door'"}
    reference exit 0  last step "the open door stays open", 3.6 s of game time

    wrong reference (assignment instead of a tween), reference mode: exit 1
      "the door was at an in-between angle in only 0 frame(s): it snapped instead of tweening"
