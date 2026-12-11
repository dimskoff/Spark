# Task 3 - platformer double jump

**Template: `platformer`** and why: the row is "add a double jump to the platformer", so the existing jump, gravity
and ground test have to stay - the task is one mechanic on a working controller.

The acceptance measures both peaks in the same run (single jump first, then a jump with a second press while
airborne) and needs the second at least 40 px above the first, so a fixed constant cannot pass and the comparison is
against the game's own single jump. The template's jump lifts the player about 155 px (measured: 150.1), so 40 px is
a clear margin. Between the two jumps it also proves the player really was in the air before the second press.

Known weakness: a "hold jump to glide" or "hold jump for a higher jump" implementation that reaches this height
passes; the prompt only asks for a second jump, and any second impulse that reaches clearly higher satisfies it. The
row also assumes the game keeps the template's `space`/jump binding.

What a cheating game could do to pass: make `test.tap("space")` produce a higher jump when pressed again in the air
without any jump counter (which is exactly the feature) - not much room to cheat here; the real cheat is a jump that
always goes 190 px, and the single-jump measurement at the start of the same run catches that.
