# VOS desktop: visual spec

`VISION.md` owns the identity; this turns it into numbers for a 1280x800
desktop. Coordinates are pixels from the top left, `x,y wxh`. It should feel like
macOS in graphite: calm, exact, and out of the way.

## Principles

1. **Graphite is the material, light is the signal.** The brightest thing on
   screen is the thing that needs the user. If two things are, one is wrong.
2. **Depth is real.** What floats has round corners, a hairline edge and a soft
   shadow. Nothing else does.
3. **Nothing jumps.** What appears, moves or goes shows where from and where to,
   at 60 frames a second.
4. **Plain symbols, plain words.** The Files icon is a folder. No toys, no jokes.
   The emblem is the only ornament.
5. **Nothing pretends.** No fake progress, no invented numbers. Unknown is `-`.

## Palette

| Name | Hex | Use |
|---|---|---|
| `VOID` | 0D0D0D | input fields, dividers, text on light |
| `COAL` | 1E1E1E | window and panel body |
| `SLATE` | 2A2A2A | focused title bar, sidebars, cards, the shelf |
| `IRON` | 3C3C3C | buttons, hover, selection in an unfocused window |
| `STEEL` | 4E4E4E | selected row, pressed look; never text |
| `FOG` | 9E9E9E | secondary text |
| `ICE` | E2E2E2 | primary text, the button that Enter means |
| `SIGNAL` | FCFCFC | titles in panels, needs-you |

No other greys in the UI. Text needs a contrast of 4.5: no `FOG` on `IRON` or
`STEEL` (use `ICE` or `SIGNAL`), and no `STEEL` text. There is no colour to lean
on, so **every state also has a shape or a word**. Every pixel is grey, and the
drawing code relies on it.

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
| Figure | 27.5 | 380 | 20 | 34 | system monitor numbers |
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
28 to 30. Corners: windows 10, panels 14, shelf 18, buttons 7, selected rows 6.

## Screen

| Region | Rect | Notes |
|---|---|---|
| Menu bar | 0,0 1280x28 | `VOID`, 60% |
| Work area | 0,28 1280x700 | windows live here |
| Shelf | 140,734 1000x58 | floats; `SLATE`, 84% |

**Ground.** Graphite with one soft light above the middle and the emblem in front
of it, black satin metal lit from above. `art::ground` draws it once. The splash
shows the same picture, so the desktop simply appears on top of it.

**Menu bar.** Left: the small emblem, then the focused app's name in Strong. Right:
the AI state, then the clock. The AI slot names the backend really answering:
"AI: Rules", "AI: <model>", "AI: Restarting". When there is a bridge, an 8 px
`SIGNAL` square precedes it: text may leave the machine.

**Shelf.** 44 px icons, pitch 50, from its left edge: launcher, Files, Terminal,
Editor, System monitor, open windows. Then the intent bar, then notifications.
Nothing on it ever changes place. A 4 px dot under an app means it has a window.
Pressing an app opens it, brings its window forward, goes through its windows, or
puts its only one away. Pointing lifts the icon 2 px and shows its name. Unread
notifications are counted on the bell.

## Windows

| | Focused | Unfocused |
|---|---|---|
| Title bar, 28 px | `SLATE` | `COAL` |
| Title, Strong, centred | `ICE` | `FOG` |
| Controls | `ICE`, `FOG`, `FOG` | `STEEL` |
| Shadow | 26 px soft, 8 px lower | the same, weaker |

Title: `App - document`; a leading `*` means unsaved. Minimum 320x200. New
windows open at 56,64 and step 32,32, wrapping inside the work area. At least 64
px of title bar must stay on screen.

**Controls** are 12 px discs at the left, pitch 20: close, minimise, maximise.
Pointing at any of them shows the symbol on all three. Closing with unsaved work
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
| Focused: Enter means this | `ICE`, `VOID` text in Strong | lighter edge |
| Disabled | `SLATE`, `FOG` text, reason nearby | - |

Buttons are labelled with the verb and its object: "Delete 3 files", never "OK".

## Intent bar

The main way to use VOS, so it is always visible and never covered.

On the shelf, 458,743 616x40, `VOID`, corners 11. Placeholder "Tell VOS what you
want done" in Input, `FOG`. **Focused:** a 2 px light edge and a caret. The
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
five to a row, 64 px icons with the name below. The selected one is on `IRON`.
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

**System monitor.** Default 640x440. Two 80 px tiles, CPU and memory: Label
heading, Figure value, and a graph of the last 60 seconds as 1 px `FOG` columns
with the newest `SIGNAL`. Below, the process list: name, state, CPU, memory. "Stop
process" is disabled for system processes with the reason shown. The AI service is
listed like any other process.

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
| Splash to desktop | cross-fade, only the rows that differ | 420 ms |

Ease out: `1 - (1 - t)^3`. Windows larger than 520,000 pixels only fade.

## Keyboard

Everything works without a mouse.

| Keys | Action |
|---|---|
| Super, or Ctrl+Space | focus the intent bar; again to go back |
| Ctrl+Esc | launcher |
| Alt+Tab, Alt+Shift+Tab | next, previous window |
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
leaves a sheet to look at in `build/art.png`. An icon is a graphite tile with corners
like macOS and one white symbol, at 20, 32, 44, 64, 96 and 128 px.

Batman names and emblems belong to DC. The emblem comes only from `tools/emblem.rs`,
so a public release can swap it and run the generator again.
