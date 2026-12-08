# Task 5 - enemy drops a healing pickup

**Template: `topdown`** and why: the row is the top-down shooter; that template draws with `draw.*` only and has
no scene objects at all, so the enemy object and the `save.set('hp', n)` publishing really have to be added.

Contract-only assertions (an earlier version of this fixture also demanded that the enemy *damage* the player,
which the prompt never asks for - that produced a false FAIL and was removed):
1. there is an object named `enemy`;
2. killing it alone does not change the published HP (the *pickup* is the thing that heals);
3. after the kill and the pickup `save.get('hp')` is a number *higher* than the value the game had published
   before the kill;
4. if the game spawns a second enemy, the same cycle must raise it again (so a single hardcoded write cannot pass).

The pickup is collected by waiting (a homing pickup) and, if nothing happens, by walking a little in all four
directions - so both "the drop drifts to the player" and "the player must walk over it" work. The reference drops
it at the enemy's position and lets it home in.

Known weakness (a): no `save.clear()`. The baseline for "higher than before" has to be a value the game itself
published, and clearing would erase it for a game that publishes only when the HP changes. Headless saves live in
memory only, so a stale file from an earlier run cannot leak in - the reason the lead's clear-rule exists does not
apply here.
Known weakness (b): a game that never publishes the HP at startup makes `before` nil; then only "the value after
the pickup is a number" is checked, which is weaker.

What a cheating game could do to pass: publish a counter that goes up by one when the `enemy` object disappears,
without any pickup. Since the prompt does not name the pickup, the row cannot find it; the only defence is the
"kill alone does not change the HP" step, which such a fake would fail unless it delays the write.
