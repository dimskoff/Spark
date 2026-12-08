# Task 18 - two cubes, one per player

Template `3d`; the untouched template has no `player1`/`player2`, so the baseline fails on the first assertion.

Multiplayer is the `-- players: 2` marker among the comment lines at the top of the *test file* (there is no CLI
flag). The two instances are stepped frame by frame together on one in-process network, so `net.host` /
`net.join` work by port without opening a socket. The evaluator test connects them itself, exactly as
`docs/api/tooling.md` shows it: player 1 calls `net.host({ port = 7781 })` unless it is already hosting, player 2
calls `net.join("127.0.0.1:7781")` unless it is already connected, and `test.sync` keeps the two in step.

What is proved (and why a local imitation cannot pass):

1. both objects named `player1` and `player2` exist on both instances;
2. while player 1 holds D and player 2 does nothing, player 1's cube moves at least 0.3 units along +X and
   player 2's cube moves less than 0.05 - a game that moves both cubes from its own input fails here;
3. then player 1 holds D and player 2 holds A at the same time: on the host the client's cube must move the
   *other* way (`other.x` decreases by at least 0.2) and on the client the host's cube must increase by at least
   0.2. A game that simulates both cubes locally from its own keys fails (they would move in the same direction);
   only moves that arrive over the network produce the opposite direction.

Known weakness: the test drives the connection itself, so a game that insists on hosting on its own terms (for
example a game that always hosts on a fixed port in `start()`) is not tested here; the row measures the network
path, not the menu that starts it.

Reference: `reference/main.luau` - two cubes, `net.on("pos")` applies the other side's x, `net.send("all", "pos",
{ x = ... })` sends its own; keys H/J host and join so the game also works by hand.

## Evidence (raw tails, seed 0)

    baseline  exit 1  {bin} test {game} bench_accept --max-time 600 --json
      {"ok":false,...,"line":21,...,"message":"player 1: there is no object named 'player1'"}
    reference exit 0  last step "the host sees the client's cube move", 1.8 s of game time

    wrong reference (both cubes follow the local input, nothing on the wire), reference mode: exit 1
      "player 1: player 2's cube moved from player 1's own input (player2.x 2.00 -> 3.50): each player must move only their own cube"
