# Task 9 - main menu

**Template: `app`** and why: the row is a menu on the desktop-app starter; that template has the widget toolkit,
layout and a "screen" pattern, so the work is the menu state and the buttons.

The acceptance is two-sided: the three widget ids must be on screen and 'Playing' must *not* be before the click;
after `test.click_widget("start")` and 3 frames (PLT-01: a widget click does not wait for the frame that draws the
result) the 'start' widget must be gone and 'Playing' must be drawn. A game that always shows 'Playing', or that
never removes the menu, fails.

Known weakness (a): gamepad focus is part of the prompt ("with gamepad focus") but the test DSL cannot see which
widget has focus, so a menu without `ui.navigation(true)` passes. This is the one requirement of this row that is
not checked.
Known weakness (b): only 'start' is clicked; 'options' and 'quit' only have to exist as widgets with those ids.

What a cheating game could do to pass: draw three widgets with the ids 'start'/'options'/'quit' and switch a flag
that hides them and draws 'Playing' when 'start' is clicked - which is the feature. A game could also keep the menu
alive but stop drawing 'start', which passes the row though the menu is still there.
