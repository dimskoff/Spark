# Task 10 - volume slider, saved between runs  (PARTIAL ROW)

**Template: `app`** and why: the row is a settings screen; the app template already has UI widgets, layout and a
saved-data example in `main.luau`, so the work is the slider and the publishing, not a UI framework.

**This row cannot test the most important half of its own contract.** The prompt asks for a value that survives
closing the process. Nothing here can observe that:

1. `spark test` is headless, and headless runs keep `save` in memory only
   (`crates/spark-cli/src/main.rs`: `let save = if headless { None } else { default_save_path(&game_name) }`).
   Probe, run with a private APPDATA:
       write_probe: save.set("probe", 7); save.flush()   -> exit 0, save.path() == nil, no file written anywhere
       read_probe (a new process): save.get("probe", -1)  -> -1
2. `restart()` is not a substitute: called from a test it fails the run with
   `the game restarted (restart() or a reload) during the test`.

What the row *does* prove, in one process: the `volume` widget id, `save.set('volume', n)` in both directions
(drag right -> above 0.7, drag left -> below 0.4, so a constant cannot pass) and that the widget still holds the
dragged value afterwards. `task.json` carries this as `unsupported_reason`; the row must be reported as partial,
never as "passes means the value survives a restart".

Known weakness: the drag is a mouse gesture on the slider (`test.button` down, move, up). A slider that only reacts
to keyboard focus (`ui.navigation` + arrow keys) fails even though the contract does not say how it is changed.

What a cheating game could do to pass: `save.set("volume", n)` from the mouse x over the widget, with no real
startup restore at all. The row cannot tell, because a fresh process is unreachable.
