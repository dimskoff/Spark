# Task 7 - ammo counter and reload

**Template: `fps`** and why: the row is "add an ammo counter and reload to the FPS starter"; the shooter, the
raycast and the HUD already exist there, so the work is the magazine state and its HUD.

The acceptance walks the whole state machine through the drawn HUD: `Ammo: 30` at rest, `Ammo: 29` and
`Ammo: 28` after one and two shots (and *not* the previous count each time), `Ammo: 30` after `R`, then
`Ammo: 29` again after one more shot. A hardcoded or never-reloading HUD cannot pass all five states.

Known weakness (a): it never shoots the magazine empty, so a game that keeps firing at 0 rounds (going to -1) or
shows "Ammo: 0" and then fires anyway is not distinguished. Thirty clicks through a raycast is slow, and the
contract stops at "pressing R shows 'Ammo: 30' again".
Known weakness (b): `R` is sent as `test.tap("r")`; a game that binds reload to another key fails.

What a cheating game could do to pass: draw a number that counts clicks down from 30 and resets on `R` without ever
calling the shot code - the row only reads the HUD, it cannot see whether a bullet left.
