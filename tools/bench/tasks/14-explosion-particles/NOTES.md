# Task 14 - explosion particles

Template `3d`. The box is destroyed by the game, and the prompt does not say which input destroys it, so the
evaluator's input file presses space / E / F / Enter and a left click over a few frames (a game that reacts to any
of those is accepted; a game that needs a different key fails - see the weakness below).

Acceptance is `script:accept/check.py` (the runner gives it SPARK_BIN, GAME, SEED and APPDATA). It never
trusts a constant:

1. `spark inspect --frames 4 --json` must list an object named `box`;
2. `spark screenshot` renders three frames of the same run (seed 0): frame 6 with no input, frame 32 with the
   destroy input, frame 150 with the same input;
3. `spark inspect --frames 30 --input ...` must no longer list `box` - the box really was destroyed;
4. `spark diff` compares the three pictures:
   * before vs after must differ over at least 2% of the picture (the explosion is visible),
   * after vs expired must differ over at least 1% of the picture (the explosion is gone again: it was a
     moment, not a permanent change and not nothing),
   * before vs expired must differ *less* than before vs after (the only permanent change is the removed box).

A game that removes the box without particles fails the second comparison (after == expired); a game that draws
particles but never destroys the box fails step 3; a game that changes the scene permanently (fog, a moving
camera, a permanent flame) fails the "before vs expired is smaller" comparison.

Measured on the reference (seed 0, 1280x720, raw acceptance tail): before vs after bad_fraction 0.0725,
after vs expired 0.0564, before vs expired 0.0247. The thresholds (2% and 1%) are 3.6x and 5.6x below the
reference and far above an unchanged picture (0.0000); the transient is 2.9x the permanent change.

Known weakness: the destroy input is a guess, and nothing checks that the particles look like an explosion - only
that something covered a real part of the picture for a moment and then went away.

## Evidence (raw tails, seed 0)

    baseline  exit 1  script:accept/check.py
      FAIL  the scene has no object named 'box' at frame 4 (names: )
    reference exit 0
      ok the scene has an object named 'box' / ok three frames rendered / ok the box is gone ...
      before vs after: bad_fraction=0.0725 mean_error=0.0138
      after vs expired: bad_fraction=0.0564 mean_error=0.0098
      before vs expired: bad_fraction=0.0247 mean_error=0.0045
      task 14 acceptance: PASSED

    wrong reference (destroys the box, draws no particles), reference mode: exit 1
      before vs after 0.0222 / after vs expired 0.0000 / before vs expired 0.0222
      FAIL the picture did not change after the particles expired: bad_fraction=0.0000, need at least 0.01
