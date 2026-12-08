# Task 13 - footstep sounds published as save.get('sound')

Prepared task: `accept/setup/` is a `2d`-style game (player moved with WASD, drawn with `draw.*`) plus
`assets/sounds/footstep1.wav` and `assets/sounds/footstep2.wav` (small PCM waves the evaluator generated; the
engine never decodes them in a headless test, they only have to exist as files the game may play).

**The contract is self-reported, and that is a known weakness.** There is no audio surface in `spark test` and
none in `spark inspect --json`: `sound.enabled()` is false without an audio device, so the evaluator can only
read the value the game writes to `save.get('sound')`. A game that writes a plausible id while walking without
playing anything passes. What the acceptance does prove is the state machine: `'none'` every frame while
standing, a non-empty id while walking, `'none'` again after stopping, and a second walk that reuses an id of
the first - so a constant, a value set once, or a value that never changes cannot pass.

The baseline fails on the first assertion (the untouched game never writes `sound`, so the value is
`<missing>`). The reference plays `assets/sounds/footstep{1,2}.wav` alternately every 0.28 s while a WASD key is
down and publishes that id, or `'none'`.

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":34,...,"message":"while standing still save.get('sound') must be 'none', it was {<missing>}"}
    reference exit 0  same command, last step "walking a second time publishes the same footsteps again"

    wrong reference (one constant id every frame), reference mode: exit 1
      "while standing still save.get('sound') must be 'none', it was {footstep1}"
