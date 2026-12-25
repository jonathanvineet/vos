# VOS desktop: visual spec

`VISION.md` owns the identity; this turns it into numbers for a 1280x800
desktop. Coordinates are pixels from the top left, `x,y wxh`. "Border" is always
drawn inside the stated size. `build/models/ui_mock.png` is a one-off host-side
drawing of these numbers, not a kernel screenshot; where they differ, the text
wins.

## Principles

1. **Black is the material, light is the signal.** The brightest thing on screen
   is the thing that needs the user. If two things are `SIGNAL`, one is wrong.
2. **One light.** It sits behind the desktop's centre. Nothing casts a shadow,
   glows on its own, or has a gradient. Depth comes from borders and overlap.
3. **Square and stepped.** No rounded corners. Emphasis steps like a deco
   setback: 1 px border, then a 2 px top edge, then a full `SIGNAL` frame.
4. **Theme in form, plain words in labels.** The Files icon is a belt capsule;
   its label is "Files". Never "Batcomputer", never a joke in an error.
5. **Nothing pretends.** No fake progress, no invented numbers. Unknown is `-`.

## Palette

| Name | Hex | Use |
|---|---|---|
| `VOID` | 000000 | bars, input fields, sidebars, text on light |
| `COAL` | 0E0E0E | window and panel body |
| `SLATE` | 181818 | focused title bar, raised card, hover on `COAL` |
| `IRON` | 2A2A2A | hover on buttons, selected row in an unfocused pane |
| `STEEL` | 4A4A4A | rules, unfocused borders; never text |
| `FOG` | 8C8C8C | secondary text, control outlines |
| `ICE` | D2D2D2 | primary text, selected row fill |
| `SIGNAL` | F4F4F4 | focus, titles in focus, needs-you |

No other
greys in the UI; the 3D models have their own table in `models.rs`.

Contrast ratios (WCAG; 4.5 is the floor for text, 3.0 for controls and focus):

| | VOID | COAL | SLATE | IRON | ICE | SIGNAL |
|---|---|---|---|---|---|---|
| `SIGNAL` | 19.1 | 17.6 | 16.1 | 13.1 | - | - |
| `ICE` | 13.9 | 12.8 | 11.7 | 9.5 | - | - |
| `FOG` | 6.3 | 5.7 | 5.3 | **4.3** | - | - |
| `STEEL` | **2.4** | **2.2** | **2.0** | **1.6** | - | - |
| `VOID` | - | - | - | - | 13.9 | 19.1 |

So: no `FOG` text on `IRON` (use `ICE`), no `STEEL` text anywhere, and no
control whose only boundary is `STEEL`. Selected rows are `VOID` on `ICE`.
There is no colour to lean on, so **every state also has a shape or a word**.

## Type

One face, monospaced. Sizes are cap heights, as `Face::bake` takes them.

| Style | Cap | Pen | Track | Cell | Line | Use |
|---|---|---|---|---|---|---|
| Label | 9 | 1.15 | 1 | 7 | 16 | column heads, hints, badges |
| Body | 10 | 1.2 | 1 | 8 | 18 | everything by default, terminal, editor |
| Input | 12 | 1.3 | 1 | 9 | 21 | intent bar, dialog titles |
| Head | 15 | 1.7 | 1 | 11 | 25 | launcher and crash headings |
| Figure | 20 | 2.2 | 2 | 16 | 33 | system monitor numbers |

Text is placed by its cap line: `y = top + (height - cap) / 2`, for capitals and
lowercase alike, so mixed labels share a baseline. Truncate with
`...` at the end, except paths, which lose their middle.

Bake these with `Face::bake_text`, which fits strokes to the pixel grid; `bake`
is for the splash. Keep the pen widths: 1.3 at Input is crisp and 1.4 is not.
`Face::line` is the line height above, and `Face::descent` is the room to leave
below the baseline (3, 4, 4, 5 and 7 px in table order). A box that clips text
must include it, or g, j, p, q and y lose their tails.

The face covers printable ASCII, 0x20 to 0x7E, in mixed case. Anything else shows
as one tall empty box per character. Labels are sentence case. Never set a file
name, a path, a command or the user's own words in capitals: case is part of
them. Zero is dotted, `1` and `I` have feet, and `l` has a tail.

`build/font/`, from `tools/preview_font.py`, shows every style at actual size.

## Spacing

Grid of 4. Inner padding 12 for windows, 16 for panels and dialogs. Gap 8
between related controls, 16 between groups. List rows 24, plan rows 32, buttons
28, fields 28. Smallest pointer target 28x28.

## Screen

| Region | Rect | Notes |
|---|---|---|
| Status bar | 0,0 1280x28 | `VOID`, 1 px `STEEL` rule along the bottom |
| Work area | 0,28 1280x700 | windows live here |
| Dock band | 0,728 1280x72 | no fill; the ground shows through |

**Ground.** The boot background with its halo at 30% strength and moved down to
y=330, behind the emblem, same grain, plus
the `emblem` model front-on, 500 px wide, centred at 640,410, at 80% brightness.
Bake once into `bg()`. Nothing on it moves. No desktop icons, no wallpaper
setting in the pilot.

**Status bar.** Left: `emblem` 24 px at 13,2; "VOS" at x=46 `SIGNAL`; focused
app's name at x=92 `ICE`. Right, in fixed slots so numbers never shift: AI state
right-aligned to x=960, CPU at 992, memory at 1072, clock right-aligned to 1264
in `SIGNAL`. The AI slot names the backend really answering: "AI: Rules (built
in)", "AI: Bridge to <name>", "AI: Restarting", "AI: Off". When the bridge is on,
an 8 px `SIGNAL` square precedes it: text is leaving the machine.

**Dock.** 44x44 tiles at y=736. Launcher at x=16; open windows from x=68, pitch
52, up to 4, then a "+N" tile that opens the window switcher; notifications at
x=1220. Tile: `COAL`, 1 px `STEEL` border, 36 px model centred. A 16x2 bar at the
bottom edge marks an open window: `FOG`, or `SIGNAL` if focused. Focused window's
tile is `IRON` with a `FOG` border. Hover: `SLATE`, and the app's name in Label
type in a 24 px `VOID` box 8 px above. Count badge: 17x17 `SIGNAL`, `VOID` text,
at the tile's top right corner, overhanging 4 px.

## Windows

| | Focused | Unfocused |
|---|---|---|
| Border | 1 px `FOG`, plus a 2 px `SIGNAL` top edge | 1 px `STEEL` |
| Title bar, 28 px | `SLATE`, 1 px `STEEL` rule below | `COAL`, 1 px `SLATE` rule |
| Title, Body at x+12 | `SIGNAL` | `FOG` |
| Controls | `ICE` | `FOG` |
| Body | `COAL` | `COAL`, contents not dimmed |

Title: `App - document`; a leading `*` means unsaved. Minimum 320x200. New
windows open at 56,64 and step 32,32, wrapping inside the work area. At least 64
px of title bar must stay on screen.

**Controls** are 28x28 cells flush right in the order minimise, maximise, close.
Glyphs are 9 px, 1.3 px pen: bar, square, cross. Restore is two offset squares.
Hover `IRON`; pressed `ICE` with a `VOID` glyph; close hovers `ICE` with a `VOID`
cross. Closing with unsaved work asks first (see Dialogs).

**Moving and sizing.** Drag the title bar; resize within 6 px of an edge. While
dragging draw only a 2 px `SIGNAL` outline and move the window on release: a full
repaint per pointer event is too slow under emulation. Dragging to the top edge
maximises; to a side edge fills that half.

**Scrollbar.** 8 px lane, `FOG` thumb at least 24 px long, no arrows; hidden when
everything fits.

## Cursor

Arrow, 12x19, hot spot 0,0: straight left edge, one notch cut into the lower
right like a wing scallop. `SIGNAL` fill with a 1 px `VOID` outline so it holds on
any grey. Also: text beam 7x17, hot spot 3,8; resize double arrows 17x17; busy, a
12 px hollow diamond beside the arrow. Save and restore the pixels beneath it; do
not recomposite.

## Controls

| State | Button | Field |
|---|---|---|
| Rest | `COAL`, 1 px `FOG`, `ICE` text | `VOID`, 1 px `FOG`, `ICE` text |
| Hover | `IRON` | border `ICE` |
| Pressed | `ICE` fill, `VOID` text | - |
| Primary | border and text `SIGNAL` | - |
| Disabled | no border, `FOG` text, reason in the hint line | same |
| Keyboard focus | 2 px `SIGNAL` ring, 2 px outside the border | 2 px `SIGNAL` border |

Buttons are 28 high, 16 px side padding, at least 88 wide, and labelled with the
verb and its object: "Delete 3 files", never "OK". Checkbox: 14 px square, `FOG`
border, `SIGNAL` tick. The ring appears only when focus moved by keyboard.

## Intent bar

The main way to use VOS, so it is always visible and never covered.

**At rest.** 280,736 720x44, `VOID`, 1 px `FOG`. A 14 px solid diamond at x+15 in
`SIGNAL`. Placeholder "Tell VOS what you want done" at x+44, Input type, `FOG`.
"Enter" hint right-aligned to x+704, Label. **Focused:** 2 px `SIGNAL` border, 2x16
caret. The placeholder stays until the first character.

The diamond is the status light, and each state also has words:

| State | Diamond | Text in the bar |
|---|---|---|
| Ready | solid | placeholder |
| Planning | hollow, blinking 1 Hz | "Planning..." and "Esc to cancel" |
| Running | hollow | "Step 2 of 4: Find notes older than 30 days" |
| Needs approval | solid, 2 px frame round it | "Waiting for you: Delete 3 files" |
| AI unavailable | hollow, struck through level | "AI is restarting. Commands still work." |

**Plan panel.** Opens upward from the bar and shares its edges: x=280, w=720,
bottom at 736, height to fit, at most 480, then the step list scrolls. `COAL`, 1 px
`FOG`, 2 px `SIGNAL` top edge.

- Header, 42 px: the user's words at x+16, Input, `SIGNAL`. "Plan by <backend>"
  right-aligned, Label, `FOG`. `STEEL` rule below, inset 16.
- Step rows: 32 px, pitch 36. Mark centred at x+30, number x+48, what happens
  x+68 in Body, the permission it uses right-aligned to x+696 in Label.
- Footer, 44 px, buttons right-aligned: "Run plan" (primary) and "Discard"
  before it starts, "Stop" while running, "Close" after.

| Step | Mark, 10 px | Text |
|---|---|---|
| Waiting | hollow circle | `ICE` |
| Running | half-filled circle | `SIGNAL` |
| Done | tick | `FOG` |
| Needs approval | solid diamond | `SIGNAL`, row expands |
| Skipped | dash | `FOG`, "Skipped" |
| Failed | cross | `SIGNAL`, reason on a second line |

A plan of only read steps starts by itself. A plan with any sensitive step waits
for "Run plan", and each sensitive step still asks when it is reached.

**Approval, inside the plan.** The row grows to a `SLATE` card with a 1 px `SIGNAL`
border and a 4 px `SIGNAL` left edge, about 150 px high:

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

For requests made with no plan panel open, unsaved work, and errors that need a
decision. 480 wide, height to fit, centred in the work area at y=200; `COAL`,
2 px `SIGNAL` border, 16 px padding, 64 px model at the top left, text from x+96.
Behind it, halve the brightness of the whole work area once (a single integer
pass), not per frame. Title Input `SIGNAL`, text Body `ICE`, buttons bottom right.

| Dialog | Model | Buttons, first one focused |
|---|---|---|
| Permission request | `cowl` | "Do not allow", "Allow once" |
| Unsaved changes | `batarang` | "Keep editing", "Discard changes", "Save" |
| App stopped working | `gargoyle` | "Close", "Open again" |

A permission dialog follows the same five-line order as the inline card and names
the requesting program. Esc always means the safe choice.

## Launcher

Opened by the launcher tile. Panel at 16,212 648x508, `COAL`, `FOG` border, 2 px
`SIGNAL` top. Search field across the top, 616x28, focused on open. Tiles 144x144,
4 per row, 12 px gap: a 96 px model, then the name in Body, centred. Selected:
`IRON` fill, `SIGNAL` border, and only then the model turns.

| App | Model | Subtitle in search |
|---|---|---|
| Terminal | `console` | Type commands |
| Files | `capsule` | Browse and organise |
| Editor | `batarang` | Write and edit text |
| System monitor | `gargoyle` | Watch what is running |
| Activity log | `signal` | Everything the AI did |
| Permissions | `cowl` | What each program may do |
| Network | `tower` | Connections |
| Settings | `grapple` | Change how VOS behaves |

Show only apps that exist. `car` is spare: use it for "About VOS" or a demo.

## Apps

**Terminal.** Default 660x412: 80x20 cells of 8x18, 10 px padding.
Output `ICE`; the prompt `SIGNAL`; errors start with `error:` in `SIGNAL`. Cursor:
8x14 solid `ICE`, hollow `FOG` when unfocused. Selection `VOID` on `ICE`. ANSI
colours collapse to three levels: dim `FOG`, normal `ICE`, bold or bright `SIGNAL`.

**Files.** Default 680x420. Sidebar 150 px `VOID` with 24 px rows; current place
is `IRON` with a 3 px `SIGNAL` left edge. List columns: name x+168, size
right-aligned x+490, changed right-aligned x+666; heads in Label. Folders end in
`/`. Selected row `ICE` with `VOID` text; in an unfocused pane, `IRON` with `ICE`.
Bottom line: "4 items, 1 selected". Empty folder: 160 px `capsule`, "This folder
is empty", button "New file".

**Editor.** Default 720x480. Line numbers in a 48 px `VOID` gutter, `FOG`, the
current one `ICE`. Current line `SLATE`. Text `ICE`; comments `FOG`; headings and
keywords `SIGNAL`; nothing else is highlighted. Status line, 24 px: "Saved" or
"Not saved", then "Line 12, column 4".

**System monitor.** Default 640x440. Two 80 px tiles, CPU and memory: Label
heading, Figure value, and a graph of the last 60 seconds as 1 px `FOG` columns
with the newest `SIGNAL`. Below, the process list: name, state, CPU, memory. "Stop
process" is disabled for system processes with the reason shown. The AI service is
listed like any other process.

## Notifications

360x72, `COAL`, `FOG` border, at the top right: x=904, first at y=40, stacked
downward with an 8 px gap, at most 3. 48 px model, title `SIGNAL`, one line `ICE`.
Leaves after 6 s unless the pointer is on it or it needs an answer; those get a
4 px `SIGNAL` left edge and stay. All are kept in the list behind the dock's
`signal` tile. Never use one for something already visible on screen.

## When things break

**A program faults.** Its window closes and the "App stopped working" dialog says
"<App> stopped working. Your other windows are fine." with the fault in one Label
line below. Nothing else changes.

**The AI service dies.** No dialog. The status slot and the intent bar change as in
the tables above; a running plan is marked "Stopped: the AI restarted" and is never
resumed on its own.

**The kernel stops.** Full screen, `VOID`, no halo: the light is out, which is the
message. It must draw from static memory, with no allocation, no lock and no 3D:

- the emblem mask, 240 px wide, centred at 640,200, in `STEEL`;
- "VOS has stopped" at y=320, Head, `SIGNAL`, centred;
- "Something went wrong in the system itself. Unsaved work may be lost." at 356,
  Body, `ICE`;
- "Hold the power button to turn off, then start again." at 380, Body, `ICE`; if a
  reset path works, "Press R to restart" instead;
- `STEEL` rule 256..1024 at y=432, then the report from y=452 in two columns like
  the boot log: Reason, Address, Instruction, Process, Build. Labels `FOG` at
  x=256, values `ICE` right-aligned to 1024.

After a restart that followed a stop: a notification, "VOS restarted after a
problem", with "Show report".

## Motion

Motion shows where something came from. Everything is one step below what feels
flashy, and all of it must survive 20 fps.

| What | How | Time |
|---|---|---|
| Hover, press, focus | immediate | 0 ms |
| Window open | outline grows from the dock tile, then contents appear | 120 ms |
| Window close, minimise | outline shrinks to the tile | 90 ms |
| Plan panel, launcher | height wipes up from the bar | 140 ms |
| Notification | slides 24 px in from the right | 140 ms |
| Needs approval | card border blinks twice, then holds | 2 x 180 ms |
| Launcher model turn | 24 pre-rendered frames, only the selected tile | 2.4 s loop |

Ease out: `1 - (1 - t)^2`. Time comes from the TSC, so slow frames skip and never
stretch. No full-screen fades, blur or parallax after boot. "Reduce motion" in
Settings sets every time to 0 and stops the model turn and blinking.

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

## Drawing the 3D models

Data is `models.rs`, from `tools/gen_models.py`; `tools/preview_models.py` is the
reference renderer and its output is the target.

Bake sprites at first use as 8-bit grey plus 8-bit alpha, at the sizes used above:
24 (emblem only), 36, 64, 96 and 160. Only the selected launcher tile turns, from 24
frames of 96x96 (432 KB) in a buffer reused between models. Do not rasterise models
inside the frame loop.

1. Rotate positions by a Q14 matrix. Inputs are within 16384, so a row sum fits
   in `i32`. Rotate the face normals by the same matrix.
2. Project with the camera at 4.2 units: `w = 1 / (4.2 - z)`, `x * w`, `y * w`.
3. Drop back faces. Front faces wind counter-clockwise with y up, so once y points
   down the screen their signed area is negative.
4. Fill with a z-buffer holding `w`, which is linear on screen. Its range is only
   0.19 to 0.32, so map that to the full width of the buffer; 16 bits is then
   enough on paper (the thinnest inlay is tens of steps deep) but only 32 has been
   tried. Sorting faces instead will not work: the solids pass through one another.
5. One grey per face. `n` is the camera-space normal, `v` points at the camera,
   `d(l) = max(0, n . l)`:

       back  = max(d(-0.62, 0.50, -0.60), d(0.66, 0.34, -0.67))
       top   = d(0, 0.94, -0.34)
       lit   = 0.14 + 0.80 d(-0.45, 0.35, 0.82) + 0.38 d(0.80, 0.10, 0.59)
                    + 1.05 top + 1.6 back
       rim   = 120 * max(back, 0.6 top) * (1 - max(0, n . v))^2
       grey  = material * lit + rim;  above 150, 150 + (grey - 150) / 2, max 240

   Normalise the light vectors first. Emissive materials skip all of it.
6. Render at 3x and average down for both grey and alpha. Edges are the look.

Batman names and emblems belong to DC. Keep them in `emblem.rs`, `models.rs` and
the asset tables, so a public release can swap them without touching layout.
