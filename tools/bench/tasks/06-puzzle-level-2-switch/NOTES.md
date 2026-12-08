# Task 6 - level 2 and the level switch

**Template: `puzzle`** and why: the row is "add level 2 to the puzzle game", so the grid, the push rules and the
solved test of level 1 have to stay and the work is a second level plus the switch.

Level 1 is left exactly as the template ships it (the box stands above the goal, one push up solves it), so the
acceptance can solve it with the same single `test.tap("up")` the template's own smoke test uses and stays
independent of the level-2 layout.

The acceptance asserts both directions: 'Level 2' must *not* be on screen and `save.get('level')` must *not* be 2
before the move, then both must be true after it - so a game that always shows 'Level 2' or always writes
`save.set('level', 2)` fails.

Known weakness: if the agent changes the level-1 layout, the single push up no longer solves it and the row fails
even though the feature may work. The prompt says "add level 2", so changing level 1 is out of scope, but nothing
enforces that.

What a cheating game could do to pass: draw "Level 2" and write `save.set('level', 2)` as soon as the box lands on
the goal (test: `is_solved()`) without loading a different board. The row cannot see the board, only the text and
the saved number.
