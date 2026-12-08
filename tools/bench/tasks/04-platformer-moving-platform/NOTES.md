# Task 4 - rideable moving platform

**Template: `platformer`** and why: the row is "add a moving platform to the platformer"; the terrain, the XY
solver and the controller must stay, and the platform has to work inside that solver.

The acceptance is a two-way test: standing on the floor with no input the player's X must not change (< 0.5 units)
while the platform moves (> 0.5 units), and standing on the platform the same no-input window must keep the place
the player has on the deck (its X offset to the platform) within 0.3 units for 1.5 s while the platform keeps
moving. A game that unconditionally glues the player to the platform fails the first half; a game that never carries
the rider fails the second.

Known weakness (a): it puts the player on the platform by setting `player.position` 60 units above the platform
centre and waiting 40 frames - a platform whose body is more than ~120 units thick would swallow that drop.
Known weakness (b): it measures the *offset it keeps on the deck*, not "player.x == platform.x", so a platform that
is ridden at its edge is fine - but a game that snaps the rider to the centre also passes.
Known weakness (c): the 0.3-unit budget is tight; a game that relies on the physics solver to drag the rider (instead
of carrying it exactly) measurably slips more than that (measured: about 0.9 units) and fails.

What a cheating game could do to pass: set `player.position.x = platform.x + offset` every frame while standing on
the deck - which is the feature. The cheatable part is the mount: a game could consider the player "on the platform"
by a huge radius, which the "does not follow when on the floor" half partly guards.
