# Task 2 - coin collector

**Template: `2d`** and why: the benchmark row for task 2 says 2d, and the 2d template is literally a coin counter
demo (one coin that moves to a random spot, "Coins: n" HUD, a player square) - so the task is "turn that demo into
ten coin objects named `coin` with a `Score: n` HUD", not "build a 3D game". (Earlier this fixture used `3d`;
the lead moved it back to 2d.)

The acceptance moves the `player` object onto nine of the ten `coin` positions and reads the drawn HUD: `Score: 9`
and not `Score: 10` after nine, `Score: 10` after the tenth. Every assertion uses the long string
`Score: <n>`, never a bare number (`test.sees` is an unanchored substring search).

Known weakness (a): the collection is driven by teleporting the player object onto each coin, so the row only
passes a game that collects on overlap (a per-frame distance check, a sensor body or a contact) - not one that
needs a button press. The prompt says "collecting", not "pressing E", so this is the natural reading.
Known weakness (b): the nine-coins step assumes the HUD shows the running count. A game that only draws the score
when it reaches 10 fails; the prompt says "a score on screen", so a counting HUD is expected.

What a cheating game could do to pass: draw the text `Score: 0` and switch it to `Score: 9` / `Score: 10` from a
frame counter, keeping ten objects named `coin` somewhere. The row does not check that the coins vanish or that
the player actually walks (it teleports), so a "coins exist + HUD counts the teleports" fake passes. Making the
player walk to the coins instead would close most of that hole but would need to know the game's layout.
