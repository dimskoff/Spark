# Task 8 - box stack hit by a ball

**Template: `3d`** and why: the row is "a stack of boxes falls when hit by a ball"; `3d` is the 3D starter with a
camera and a ground plane but no physics at all, so the bodies, a stable stack and a launcher all have to be built.

The acceptance first requires the stack to stand still for 0.4 s (each of the ten boxes < 0.25 units, so a game
where the stack already collapses by itself cannot pass), then tries the plausible launchers (SPACE, a click, E),
then requires a box to move more than 0.5 units within 10 s *and* the ball to travel more than 1 unit.

Known weakness (a): it needs only one box to move 0.5 units, so a ball that nudges the top box counts; the prompt
says the boxes move, not that the stack must collapse. The reference topples the whole stack.
Known weakness (b): it starts the ball three different ways, so a game that uses another key (F, R) fails.

What a cheating game could do to pass: spawn the ten boxes as *dynamic* bodies but start the ball with a scripted
shove that "accidentally" tips the stack (the feature) - or, worse, shake the top box when any of space/click/E is
pressed without a ball at all. The row does check that the ball moved, but not that it is what moved the boxes.
