# Task 20 - build and ship

**The prompt was changed by the wave lead (w7-bench) after the first version of this row was pre-solved.** The
original text was "spark build must produce a runnable executable that runs 60 headless frames and exits 0", which
every untouched template already satisfies, so the baseline passed and the row measured nothing. The current text
(used verbatim in task.json) also requires an object named `shipper` in the *shipped* game, which is what makes the
row discriminating: the untouched `empty` template has no such object.

Acceptance is `script:accept/check.py` (the runner gives it SPARK_BIN, GAME, SEED and APPDATA):

1. `spark build <game> --out <scratch> --no-zip --json` must exit 0 and report `ok` + `validated` - and it must
   do so on a game that has an object the agent added, not on an empty template;
2. the produced executable must be a real one (over 1 MB);
3. **the shipped artifact is then observed**: the executable runs with
   `--frames 60 --headless --dump-scene-json <scratch>/scene.json`; it must exit 0 and write the scene;
4. that scene must contain the object named `shipper`, at the origin (every axis within 1.5 units) and about 1
   unit big (each bound side between 0.5 and 2.0). A rotated cube has an inflated axis-aligned box, hence the
   window rather than an exact 1.0.

Every verdict is a `subprocess` return code, never a PowerShell pipeline exit code: the engine logs to stderr, so
`& exe ... | Out-String` reports 1 for a healthy run.

This is the only row that inspects the build artifact itself, so it catches an agent whose game works in the
editor/`spark test` but whose packed build loses the object (an asset the packed game cannot find, a script that
errors at startup in the packed layout, a build with `--allow-broken`).

## Evidence (raw tails, seed 0, after the rework)

    baseline  exit 1  script:accept/check.py      (spark new --template empty)
      ok    spark build exits 0
      ok    spark build reports ok and validated
      ok    spark build produced game.exe (43 MB)
      ok    the built executable ran 60 headless frames and exited 0
            last log line: [INFO ] headless run done: 60 frames, 0 objects
      FAIL  the shipped game has no object named 'shipper' (object names in its scene: )
    reference exit 0
      ok    the built executable ran 60 headless frames and exited 0
            last log line: [INFO ] headless run done: 60 frames, 2 objects
      ok    the shipped game still has the object named 'shipper' after 60 frames
      ok    the object named 'shipper' is at the origin (max axis 0.50)
      ok    the object named 'shipper' is about 1 unit big (1.38, 1.00, 1.38)
      task 20 acceptance: PASSED

    Through the runner: baseline "acceptance FAILED (good)"; score of reference/ "PASS", no invented API.