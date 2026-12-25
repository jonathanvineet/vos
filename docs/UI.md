# VOS desktop: visual spec

`VISION.md` owns the identity; this turns it into numbers for a 1280x800
desktop. Coordinates are pixels from the top left, `x,y wxh`. It should feel like
an instrument from some years ahead, used by macOS's hands: black glass, thin lines of
light, calm, exact, and out of the way.

## Principles

1. **Black glass is the material, light is the signal.** The brightest thing on
   screen is the thing that needs the user. If two things are, one is wrong.
2. **Depth is real.** What floats has round corners, a hairline edge and a soft
   shadow. Nothing else does.
3. **Nothing jumps.** What appears, moves or goes shows where from and where to,
   at 60 frames a second.
4. **Lines, not boxes.** Icons are drawn in thin lines of light. A hairline and a lit
   upper edge make a surface; no bevels, no filled tiles, no toys.
5. **Nothing pretends.** No fake progress, no invented numbers. Unknown is `-`.

## Palette

A pixel is not a colour but two amounts: how light it is, and how much of the theme's
accent is in it. The theme turns that into a colour on the way to the display.

| Name | Light | Use |
|---|---|---|
| `VOID` | 050505 | input fields, dividers, text on light |
| `COAL` | 0E0E0E | window and panel body |
| `SLATE` | 171717 | focused title bar, sidebars, cards, the shelf |
| `IRON` | 262626 | buttons, hover, selection in an unfocused window |
| `STEEL` | 3A3A3A | selected row, pressed look; never text |
| `FOG` | 989898 | secondary text |
| `ICE` | E0E0E0 | primary text |
| `SIGNAL` | FFFFFF | titles in panels |
| `ACCENT` | C8C8C8, all accent | the button that Enter means, what is on, needs-you, carets |

No others in the UI. Text needs a contrast of 4.5: no `FOG` on `IRON` or
`STEEL` (use `ICE` or `SIGNAL`), and no `STEEL` text. Themes differ and
Noir has no colour at all, so **every state also has a shape or a word**.

**Themes** (`kernel/src/theme.rs`): Dark Knight, gunmetal and yellow, the one to begin
with. Detective, midnight blue and yellow. Batcave, deep water and cyan. Joker, purple
and acid green. Red Hood, charcoal and crimson. Noir, black and white. The half-lit disc
at the right of the menu bar, or Alt+T, lists them; up and down show one at once, Enter
keeps it. The colours cross over in 420 ms without anything being drawn again. The
choice is the setting `theme`.

Accent is a signal, never a surface: buttons, edges, lights and points, but no panel
or window is filled with it. Behind the emblem it is the light in the sky.

## Type

Inter for the interface, JetBrains Mono for whatever is exact: code, paths, the
terminal. Both are under the SIL Open Font License, in `tools/fonts`.
`tools/gen_art.py` draws every character ahead of time at four positions within a
pixel; `abi/src/advance.rs` has the widths, which programs need too.

| Style | Pixels | Weight | Capitals | Line | Use |
|---|---|---|---|---|---|
| Label | 11 | 470 | 8 | 16 | column heads, hints, badges |
| Body | 13 | 440 | 10 | 18 | everything by default |
| Strong | 13 | 620 | 10 | 18 | titles, the button that Enter means |
| Input | 16.5 | 420 | 12 | 24 | intent bar, search, dialog titles |
| Head | 22 | 600 | 16 | 28 | About, the stop screen |
| Figure | 27.5 | 380 | 20 | 34 | task manager numbers |
| Mono | 13.3 | 430 | 10 | 18 | cells of exactly 8 px |

Measure text with `ui::measure` and cut it with `ui::fitting`; never count
characters, except in Mono. **What the user is asked to allow is set in Mono**:
in Inter, capital I and small l look the same.

The faces cover printable ASCII. Anything else shows as one box. Labels are
sentence case. Never change the case of a file name, a path, a command or the
user's own words.

## Spacing

Grid of 4. Inner padding 12 for windows, 18 to 20 for panels and dialogs. Gap 8 to
10 between related controls, 16 between groups. List rows 24, plan rows 32, buttons
28 to 30. Corners: windows 10, panels 14, the shelf's pods 25, buttons 7, selected rows 6.

## Screen

| Region | Rect | Notes |
|---|---|---|
| Menu bar | 0,0 1280x28 | `VOID`, 50%, a line of light below |
| Work area | 0,28 1280x700 | windows live here |
| Shelf | 140,734 1000x58 | three pods of `VOID`, 74%, each 50 high |

**Ground.** Nearly black, with one soft light, a grid of fine points every 32 px, and
the emblem in black metal within an instrument ring. `art::ground` draws it once. The
splash shows the same picture, so the desktop simply appears on top of it.

**Motes.** Up to 56 points of light drift over the ground (`desktop/motes.rs`). They
give way to the pointer, and while the AI plans they stream to where it works. They
are in the ground's own picture, so only their few pixels are copied, never the
screen. They keep a budget of 1.5 ms a frame and become fewer above it. There are none
where the ground is covered, and none after 30 s without a key or the mouse: at rest
the desktop sleeps.

**Menu bar.** Left: the small emblem, then the focused app's name in Strong. Right:
the AI state, the clock, then the disc that opens the themes. The AI slot names the backend really answering:
"AI: Rules", "AI: <model>", "AI: Restarting". When there is a bridge, an 8 px
`ACCENT` square precedes it: text may leave the machine.

**Shelf.** 44 px icons, pitch 50, from its left edge: launcher, Files, Terminal,
Editor, Task manager, Settings, open windows. Then the intent bar, then notifications.
Nothing on it ever changes place. Apps, bar and bell are a pod each. A line of light
under an app means it has a window, a wider one that it is in front.
Pressing an app opens it, brings its window forward, goes through its windows, or
puts its only one away. Pointing lights the icon up and shows its name. Unread
notifications are counted on the bell.

## Windows

| | Focused | Unfocused |
|---|---|---|
| Title bar, 28 px | `SLATE` | `COAL` |
| Title, Strong, centred | `ICE` | `FOG` |
| Controls, rings | `ICE` with a dot, `FOG`, `FOG` | `STEEL` |
| Edge | hairline, lit along the top | fainter hairline |
| Shadow | 26 px soft, 8 px lower | the same, weaker |

Title: `App - document`; a leading `*` means unsaved. Minimum 320x200. New
windows open at 56,64 and step 32,32, wrapping inside the work area. At least 64
px of title bar must stay on screen.

**Controls** are 12 px rings at the left, pitch 20: close, minimise, maximise.
Pointing at any of them fills all three and shows their symbols. Closing with unsaved work
asks first.

**Moving and sizing.** Drag the title bar; resize within 6 px of an edge. The window
itself follows the pointer. Dragging to the top edge fills the work area, to a side
that half, and a light frame shows where before it is let go.

**Scrollbar.** 6 px round `FOG` thumb at least 24 px long, no arrows; hidden when
everything fits.

## Cursor

The usual arrow, black with a white edge, so that it holds on any grey. Also a text
beam and four double arrows for sizing. It is drawn while pixels are on their way to
the screen and is never in the back buffer.

## Controls

| State | Button | Field |
|---|---|---|
| Rest | `IRON`, `ICE` text | `VOID`, thin edge |
| Hover | `STEEL` | - |
| Focused: Enter means this | `ACCENT`, `VOID` text in Strong | lighter edge |
| Disabled | `SLATE`, `FOG` text, reason nearby | - |

Buttons are labelled with the verb and its object: "Delete 3 files", never "OK".

## Intent bar

The main way to use VOS, so it is always visible and never covered.

The middle pod of the shelf, 460,738 620x50. Placeholder "Tell VOS what you
want done" in Input, `FOG`. **Focused:** a bright edge that
glows, and a caret. While it plans or runs, a light goes along its lower edge. The
placeholder stays until the first character.

The mark at its left is the status light, and each state also has words:

| State | Mark | Text in the bar |
|---|---|---|
| Ready | the emblem | placeholder |
| Planning | ring, blinking 1 Hz | "Planning..." and "Esc to cancel" |
| Running | ring | "Step 2 of 4: Find notes older than 30 days" |
| Needs approval | dot | "Waiting for you: Delete 3 files" |
| AI unavailable | ring, struck through | "AI is restarting. Commands still work." |

**Plan panel.** Comes up from the shelf, 720 wide, 12 px above it, height to fit, at
most 480, then the step list scrolls.

- Header, 46 px: the user's words in Input. "Plan by <backend>" at the right, Label.
- Step rows: 32 px: mark, number, what happens, and at the right the permission it
  uses. What it touches is below, in Mono.
- Footer, 50 px, buttons at the right: "Run plan" and "Discard" before it starts,
  "Stop" while running, "Close" after.

| Step | Mark, 10 px | Text |
|---|---|---|
| Waiting | hollow circle | `ICE` |
| Running | half-filled circle | `SIGNAL` |
| Done | tick | `FOG` |
| Needs approval | dot | `SIGNAL`, row expands |
| Skipped | dash | `FOG`, "Skipped" |
| Failed | cross | `SIGNAL`, reason on a second line |

A plan of only read steps starts by itself. A plan with any sensitive step waits
for "Run plan", and each sensitive step still asks when it is reached.

**Approval, inside the plan.** The row grows to a `SLATE` card with a light edge,
about 150 px high:

1. what will happen, in one line: "Delete 3 files";
2. "Why:" and the reason;
3. exactly what is touched, in full. One step deletes at most 6 things; more
   become more steps, each asked about on its own. Where it does not all fit, the
   button is "Read on" until the end has been on the screen;
4. what cannot be undone, in `SIGNAL`, when true;
5. two buttons, **the safe one first and focused**: "Keep files", "Delete 3 files".

Rules that matter more than looks: line 1 and line 3 are written by the system
from the typed step, never from model text. Line 2 is the AI's words and is always
prefixed "Why:". Enter on a freshly shown approval does nothing for 500 ms, so
typing cannot approve by accident. There is no "always allow" in the pilot.

## Dialogs

For unsaved work and errors that need a decision. `COAL` panel, a 64 px icon at the
left, title in Input, buttons at the bottom right, the safe one first and focused.
Behind the desktop's own dialog the whole screen is darkened once. Esc always means
the safe choice.

| Dialog | Icon | Buttons, first one focused |
|---|---|---|
| Unsaved changes | editor | "Keep editing", "Discard changes", "Save" |
| Delete | warning | "Keep", "Delete" |
| App stopped working | warning | "Close", "Open again" |

## Launcher

Comes up from the shelf, 648 wide: a search field, focused on open, then the apps
five to a row, 64 px icons with the name below. The selected one is
lit from behind.
Show only apps that exist.

## Apps

**Terminal.** Default 660x412: 80x20 cells of 8x18, 10 px padding.
Output `ICE`; the prompt `SIGNAL`; errors start with `error:` in `SIGNAL`. Cursor:
8x14 solid `ICE`, hollow `FOG` when unfocused. Selection `VOID` on `ICE`. ANSI
colours collapse to three levels: dim `FOG`, normal `ICE`, bold or bright `SIGNAL`.

**Files.** Default 680x420. Sidebar 150 px `SLATE` with 24 px rows; the current
place is a round `STEEL` row. List columns: name x+168, size
right-aligned x+490, changed right-aligned x+666; heads in Label. Folders end in
`/`. Selected row `STEEL` with `SIGNAL` text; in an unfocused window, `IRON`.
Bottom line: "4 items, 1 selected". Empty folder: 96 px files icon, "This folder
is empty", button "New file".

**Editor.** Default 720x480. Line numbers in a 48 px gutter, `FOG`, the
current one `ICE`. Current line `SLATE`. Text `ICE`; comments `FOG`; headings and
keywords `SIGNAL`; nothing else is highlighted. Status line, 24 px: "Saved" or
"Not saved", then "Line 12, column 4".

**Task manager.** Default 760x500. Processes: groups for apps, background and system;
a press on a head sorts by it; typing filters; 'Slow down' gives a program a smaller
share and 'End task' asks first. The system itself can be neither. Performance: a card
each for processor, memory and disk, and the last 60 seconds of the chosen one.

**Settings.** Default 760x520. Sections and a search field at the left, 196 px. A row a
setting: name, what it does, and at the right a switch, a slider or a choice. It holds
at once; there is no Apply. Typing searches all sections. Every setting is one line in
`abi/src/setting.rs`, which the app, the terminal and the AI service all read.

**Calculator.** Default 520x440. A field for the whole sum, its answer while typing,
buttons, and earlier sums at the side. The sums are worked out by `rules/src/calc.rs`,
which the intent bar uses too.

**Clock.** Default 480x460. Time and calendar, stopwatch, timer. The timer notifies.

**System menu.** A press on the emblem, Alt+M or Ctrl+Alt+Delete. Restart and Shut down
ask first, with the safe answer focused. Then every window is asked to close, so unsaved
work is asked about, and one that does not listen is ended. Files are on the disk
before the machine is switched off.

## Notifications

360x72 panels at the top right, first at y=40, at most 3: 44 px icon, title in Strong,
one line. Each leaves after 6 s unless the pointer is on it. All are kept in the list
behind the bell. Never use one for something already visible on screen.

## When things break

**A program faults.** Its window closes and the "App stopped working" dialog says
"<App> stopped working. Your other windows are fine." with the fault in one Label
line below. Nothing else changes.

**The AI service dies.** No dialog. The status slot and the intent bar change as in
the tables above; a running plan is marked "Stopped: the AI restarted" and is never
resumed on its own.

**The kernel stops.** The emblem stays where it was with its light out, on black,
which is the message. Below it: "VOS has stopped" in Head, what that means and what
to do in Body, then the report: Reason, Address, Instruction, Process, Build. It
uses only what is in the kernel's image, with no allocation and no lock.

After a restart that followed a stop: a notification, "VOS restarted after a
problem", with "Show report".

## Motion

Everything that moves does so at 60 frames a second, in an emulator too. Whatever
moves is drawn once, apart, into `canvas::layer`; each frame then only copies that
picture (`desktop/motion.rs`). Time comes from the TSC, so a slow frame is skipped
and never stretches anything. Each motion logs how many frames it had.

| What | How | Time |
|---|---|---|
| Hover, press, focus | immediate | 0 ms |
| Window opens | from 94% of its size, out of nothing | 190 ms |
| Window closes | to 95%, into nothing | 130 ms |
| Window is put away | shrinks into its icon | 260 ms |
| Window fills the screen or goes back | its edges travel | 200 ms |
| Plan panel, launcher | rises 16 px, out of nothing | 170 ms |
| The emblem at the start | 420 points of light come together | 900 ms |
| Splash to desktop | cross-fade, only the rows that differ | 420 ms |

Ease out: `1 - (1 - t)^3`. Windows larger than 520,000 pixels only fade.

## Keyboard

Everything works without a mouse.

| Keys | Action |
|---|---|
| Super, or Ctrl+Space | focus the intent bar; again to go back |
| Ctrl+Esc | launcher |
| Alt+Tab, Alt+Shift+Tab | next, previous window |
| Alt+T | themes |
| Alt+F4 | close window |
| Alt+Up, Alt+Down | maximise or restore, minimise |
| Alt+Left, Alt+Right | fill that half |
| Alt+F7, Alt+F8, then arrows | move, resize; Enter accepts, Esc cancels |
| F6 | cycle: window, intent bar, dock, status bar |
| Tab, Shift+Tab | next, previous control |
| Arrows | inside lists, tiles and plan steps |
| Esc | close the topmost thing; the safe answer in a dialog |

Ctrl+Space exists because the host often keeps Super for itself under QEMU.
Dialogs trap Tab and return focus where it was. An approval never steals focus
while the user is typing: it shows, blinks and badges the dock, and F6 reaches it.

Stacking, back to front: ground, windows, dock and status bar, launcher or plan
panel, notifications, dialog, cursor.

## Pictures

`tools/gen_art.py` draws the type, the icons and the emblem into `kernel/art/`, and
leaves a sheet to look at in `build/art.png`. An icon is one symbol in thin glowing
lines, from 64 px on within a dark lens with a fine ring, at 20, 32, 44, 64, 96 and 128 px.

Batman names and emblems belong to DC. The emblem comes only from `tools/emblem.rs`,
so a public release can swap it and run the generator again.
