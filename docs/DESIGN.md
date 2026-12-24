# Ferrybox design

Ferrybox moves files between two sides. The interface is a harbour control board: two quays, a stretch of water between them, and a strip where every file on its way can be seen crossing. The people using it are web developers and agencies who keep it open all day, so everything except that strip stays quiet.

## Palette

Two worlds, tuned separately. Light is a foggy morning, dark is the harbour at night. Dark is a blue sea-ink, never black.

| Token | Fog (light) | Night (dark) | Used for |
| --- | --- | --- | --- |
| `quay` | `#dfe7e7` | `#0b222d` | Window, title bar, gaps |
| `deck` | `#f2f6f5` | `#102d3a` | Panes, toolbars |
| `sheet` | `#fcfdfc` | `#163846` | Fields, menus, dialogs |
| `line` | `#c3d0d1` | `#28505f` | Edges |
| `ink` | `#0e2a36` | `#e0eaea` | Text |
| `ink-soft` | `#4a626c` | `#9ab3bb` | Secondary text |
| `water` | `#1c5d75` | `#79c2d9` | Selection, focus, links, main buttons |
| `signal` | `#e2571e` | `#ff7f45` | Files on the move. Nothing else |
| `kelp` | `#24704f` | `#74c9a0` | Finished |
| `flag` | `#815c00` | `#ecc566` | Waiting for you |
| `buoy` | `#b0291f` | `#ff9384` | Failed, destructive |

Signal orange is rationed. If something is orange, bytes are moving. Main buttons use `water`, not orange.

## Type

One family in two widths: **Sofia Sans** for reading and **Sofia Sans Condensed** for anything that behaves like a shipping manifest: tabs, column heads, file rows, the strip, counts. Condensed letters let long file names breathe in narrow columns. Labels are written in sentence case. Figures are tabular everywhere.

| Step | Size / line | Weight | Used for |
| --- | --- | --- | --- |
| Title | 19 / 26 | 650 | Dialog and page titles |
| Heading | 15 / 20 | 620 | Groups |
| Body | 13.5 / 20 | 420 | Text, fields, buttons |
| Row | 14 / 26 condensed | 440 | File rows |
| Small | 12.5 / 16 condensed | 500 | Column heads, status, strip |

## Space and shape

- 4 px grid. Controls are 28 px high, dialog fields 32 px, file rows 26 px, title bar 36 px.
- Corners follow the job: containers in the strip 2 px, controls 5 px, dialogs 10 px, panes 0 px. Panes are quays; they meet the window edge.
- Depth comes from tone. Only things that float (menus, dialogs, the drag label) cast a shadow, tinted with sea-ink.

## Layout

```
+--------------------------------------------------------------+
| mark  New site  Compare  Routes  Logbook   Search  _  []  x  |
+---------------------------+--+-------------------------------+
| tabs                      |  | tabs                          |
| back up  C: / work        |->| back up  / srv / www          |
| name        size  changed |<-| name        size  changed     |
| ...                       |  | ...                           |
| 12 items                  |  | 40 items, 2 selected          |
+---------------------------+--+-------------------------------+
| this PC |~~~~~[ hero.jpg 62% ]~~~~~~~~~~~~~~~~~| shop       |
+--------------------------------------------------------------+
| manifest: every job, filterable (opens upwards)              |
+--------------------------------------------------------------+
```

Everything is left aligned. Sizes are right aligned so digits line up. Problems with a connection are solved inside the pane they belong to, not in a dialog on top of it.

## Signature: the crossing

The strip sits exactly under the two panes. Its left end is the left pane's place, its right end the right pane's. Each running transfer is a small container that starts at the quay it came from and sits where its progress is, so uploads and downloads visibly travel in opposite directions. A thin wake shows the part already covered. A paused or interrupted transfer keeps its place but loses the orange, and the lane above it says why it stopped. The strip never gets lower than two lanes, so the panes do not move. With nothing running the water is flat and the strip says what happened last.

## Motion

- Containers glide between progress updates (200 ms, linear). That is the only continuous motion.
- Menus and dialogs fade and settle in 140 ms; the manifest opens in 180 ms.
- Nothing moves on keyboard navigation, selection, filtering or changing folders.
- With `prefers-reduced-motion`, containers jump to their position and everything else appears at once.

## Words

Plain verbs, sentence case, no exclamation marks. A button keeps its name through the whole flow: "Delete" leads to "Deleted". Errors say what happened and what to do next.

## Deliveries

A delivery uses the crossing, not a new screen. While files load, the right quay counts them in small crates ("6 of 7
ready"), because nothing is live yet. When they go live, the water is flat again and one sentence says so. If the page broke,
that sentence turns `buoy` and the button next to it is the way back.

The Compare window starts with its rules. Once there is a result they fold into one sentence, so the list gets the room.
Warnings come before the list, and on a low window they open on demand.

## Keyboard

Tab goes to the other pane, as in other two-pane file managers, and lands on whatever is there: files or a question. F6 and
Shift+F6 move between title bar, panes and strip. In high contrast, chosen means filled and focused means outlined.
