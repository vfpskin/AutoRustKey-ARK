# Manual for the `arkui-designer` visual designer

`arkui-designer` is a standalone executable that lets you **create and edit
`.arkui` documents** without writing the syntax by hand. It does not replace the
runtime GUI and does not modify `.ark` scripts: it only produces the structure
file that `#ArkUI` consumes afterwards.

- Integration manual for the three formats: [`MANUAL_ARK_ARKUI_ARKSKIN.md`](MANUAL_ARK_ARKUI_ARKSKIN.md).
- Format reference: [`ARKUI.md`](ARKUI.md).

---

## 1. How to open it

```powershell
cargo run --bin arkui-designer -- examples\arkui_demo.arkui
```

You can also use the installed executable (it is next to `ark.exe`):

```powershell
arkui-designer.exe examples\demos\3_manual.arkui
```

Ways to start:

| Invocation | Result |
|---|---|
| `arkui-designer path.arkui` | Opens and validates that document. |
| `arkui-designer` | Reopens **the last edited file**; if there is no history, it creates a new document (`new.arkui`). |

The designer starts **maximized** on the monitor where it runs. It remembers the
last file; clicking `New` forgets that history.

The title of the main window is **`AutoRustKey UI Designer`**; if the document
has a title, it becomes **`<title> — AutoRustKey UI Designer`**.

### Default new document

| Value | Default |
|---|---|
| Title | `AutoRustKey UI` |
| Size | 640 × 420 |
| Minimums | undefined |
| Theme | `dark` |
| Grid step | 10 px |
| Root | `grid root` of 1×1 with a `stack vertical content` |

> The **designer interface** has a light theme; the `dark` theme is the one of
> the document being edited and the one shown in the preview.

---

## 2. Interface map

The designer window is divided into **three columns**: the palette and the tree
on the left, the canvas in the center and the properties on the right. The columns
go flush to the edges, separated by 1 px lines; they rearrange when you resize
the window and the canvas is never cut off (it has its own scrolling).

It is designed for **1366×768 screens and up**: maximized at 1366×768 the
columns measure 248 / ~800 / 300 px. If the selected item's properties do not fit
in height (e.g., a `Sidebar`), the list scrolls with the **mouse wheel** and
`Apply properties` stays fixed at the bottom.

```
+------------------------------------------------------------------------+
| New Open Save | icon palette    | .arkui path    | Export .ark Preview | Controls Layout Properties |
+----------------+-----------------------------------+-------------------+
| CONTROLS       | − 100% + Reset view ← → ↑ ↓ status| PROPERTIES        |
| (palette)      +-----------------------------------+                   |
+----------------+              canvas               |                   |
| LAYOUT TREE    |   (scrolls with the               |                   |
| (tree)         |    arrows or by dragging)         | [Apply properties]|
+----------------+-----------------------------------+-------------------+
| status: Ready / Saved … / errors                                       |
+------------------------------------------------------------------------+
```

### 2.1 Main window

| Element | Label | Function |
|---|---|---|
| Button | `New` | New blank document (`new.arkui`). |
| Button | `Open` | Opens an existing `.arkui`. |
| Button | `Save` | Saves to the path in the file field. |
| Icon buttons | (icons) | Quick palette: Text, Edit, Button, ComboBox, ListView, CheckBox, ProgressBar, Slider, Toggle, Sidebar. Hovering shows the name; clicking adds it to the selected container. |
| File field | (path) | Document path, in the center of the bar; used when saving. |
| Button | `Export .ark` | Copies a ready-to-run **`.ark` skeleton**: `#ArkUI`, control/panel handles and empty handlers. |
| Blue button | `Preview` | Window preview; if you edit a panel, the panel preview. |
| Buttons | `Controls` / `Layout` / `Properties` | Show the corresponding column if it was hidden. |
| `×` button of each column | — | Hides that column; reopen it with `Controls`, `Layout` or `Properties`. |
| Buttons | `−` / `+` | Decrease or increase zoom in 25% steps (25%–200%). |
| Label | `100%` | Current zoom (between `−` and `+`). |
| Button | `Reset view` | Returns to the origin (scroll 0,0). |
| Buttons | `←` `→` `↑` `↓` | Scroll the canvas 90 px in each direction. |
| Label | `canvas_status` | `<surface> · <selected id> · W × H · scroll X, Y`. |
| Status bar | `status` | `Ready`, `Saved …`, errors, etc. |

### 2.2 Menus

**File**

| Option | Action |
|---|---|
| `New` | New blank document (`new.arkui`, 640×420). |
| `Open...` | Native dialog, `*.arkui` filter. |
| `Save` | Saves to the current path. |
| `Save as...` | Dialog to choose another path. |
| `Load skin...` | Dialog, `*.arkskin` filter. |
| `Exit` | Closes the designer. |

**Window**

| Option | Action |
|---|---|
| `Show controls` | Shows the palette column. |
| `Show layout tree` | Shows the layout tree. |
| `Show properties` | Shows the properties panel. |

The three areas are docked (without their own title bar): each one has a
`×` button to hide it and is recovered from **Window** or from the button
bar. The only global key is `Delete` (deletes the selection).

### 2.3 `Controls` column (palette)

- `ADD CONTROL` dropdown: choose the control type.
- Insertion dropdown: `At end`, `Before selected` or `After selected`.
  - `At end` keeps the classic behavior: adds to the end of the
    selected container.
  - `Before selected` / `After selected` insert the control **before or after
    the selected control**, as its sibling. If the selection is a
    container, it is added inside it.
  - In a `stack`, the tree order is the visual order: the control appears
    exactly in that position.
  - In a `grid` with automatic cells, the order decides the flow. If the grid
    is already numbered row by row, the following cells are renumbered. In a
    grid with custom positions the nearest free cell is used and the rest is
    not moved.
  - The chosen mode applies both to `Add` and to the quick palette buttons on the top bar.
- `Add` (blue button): adds the control according to the insertion mode.
- `CONTAINERS`: `Vertical` (vertical stack), `Horizontal` (horizontal stack),
  `Grid`.
- `Floating panel`: creates a `panel` block with an automatic id (`panel1`,
  `panel2`, …) and selects it.
- `Delete selected` (red text): deletes the selected node (or the selected
  panel).

Available types in the palette (23, all supported by the program):

```
Button, Text, ListView, CheckBox, Toggle, Sidebar, ComboBox, DateTime,
DropDownList, Edit, GroupBox, HtmlView, ListBox, MonthCal, Picture, ProgressBar,
ProgressRing, RadioButton, Slider, Splitter, StatusBar, Tab, TreeView
```

There is no separate `Card` control: for that appearance use a `stack` or `grid`
with its `Class` property.

### 2.4 `Layout tree` column

A `TreeView` with the full tree. There is a `Grid root` root for the window and
a `Panel <id>` root for each declared panel. Clicking a node selects
that container/control, updates the properties panel and draws the selection
rectangle on the canvas. When you select a panel or any control inside it,
**the canvas switches to that panel and shows only its content** (without the
background window); selecting something from the window returns to the main canvas.
If the selected node is out of view, the canvas **scrolls to it**. It is the most
reliable way to select nested containers and controls.

### 2.5 `Properties` column

Fields with a label and an **`Apply properties`** button. The visible
fields depend on the selection.

| Selection | Enabled fields |
|---|---|
| Control | `ID` (editable), `Type` (read-only), `Text` (text shown by the control), `Class`, `Width`, `Height`, `Margin`, `Align` (placement in the parent), `Text align` (alignment inside the control), `Corner radius` (empty = skin value), the **events of its type** and the fields of its type: `Button` adds `Icon` (path; empty = no icon), `Icon size` (px; empty = default), `Icon align` and `Browse icon...`; `Picture` adds `Browse picture...`; `Sidebar` adds `Edit Sidebar items...`, `Sidebar items`, `Expanded width`, `Expand on hover`, `Always expanded`, `Float`, `Anchor`, `Offset X`, `Offset Y`, `Animation ms`, `Header`, `Footer`, `Header fixed`, `Footer fixed` and `On link` |
| Container | `ID` (editable), `Type`, `Class`, `Width`, `Height`, `Align`, `Spacing`, `Padding`, `Margin`, `Grid rows`, `Grid columns` (the last two only in grids) |
| Root | `ID` (editable), `Type` (read-only), `Align`, `Spacing`, `Padding`, `Grid rows`, `Grid columns`, `Window title`, `Window width`, `Window height`, `Minimum width`, `Minimum height`, `Theme`, `Grid step`, `Window frame` (`Title bar` / `No title bar`), `Window on close` and `Window on resize` |
| Panel | `ID` (editable), `Type` (read-only), `Class`, `Width`, `Height`, `Panel position` (`center`/`top-left`), `Offset X`, `Offset Y`, `Radius`, `Dismiss`, `Visible at start`, `Follow window`, `On close` |

**Renaming**: the `ID` field is editable in panels, containers, controls and the root grid.
When you click `Apply properties` the identifier is changed and the
tree, canvas and selection itself are updated. The id must be a unique ASCII
identifier in the whole document; if it is repeated or empty, validation rejects it
and nothing is applied (the error appears in `status`). Note: if the `.ark` uses
`ArkUI["<id>"]` or `ArkUI.Panels["<id>"]`, you must update those references by
hand; the designer does not rewrite scripts.

`Type` is never edited: to change the type, delete the control and add it again.
Controls you add while a panel is selected go into that panel's layout, not into
the window.

---

## 3. Values accepted in properties

| Property | Values |
|---|---|
| `Width` / `Height` | `Auto`, `Hug`, `Fill`, positive integer (px) or percentage `1%`…`100%` |
| `Align` | `Inherit`, `Start`, `Center`, `End`, `Stretch` |
| `Class` | Space-separated ASCII class names (each starts with a letter or `_` and may contain digits, `_` and `-`), linked to `.class` in the skin |
| `On click` / `On change` / `On submit` / `On focus` / `On lost focus` / `On double click` / `On column click` / `On item select` / `On right click` / `Mouse over` / `Mouse leave` / `On link` | ASCII identifier: handler name in the `.ark`. An empty field clears `on.<event>`. |
| `Window on close` / `Window on resize` | ASCII identifier: handler name for the window's `close` / `size` event. An empty field removes it. |
| `Window frame` | `Title bar` or `No title bar` |
| `Spacing` | Integer ≥ 0 (spacing between children) |
| `Padding` / `Margin` | Integer ≥ 0 (all four sides), `vertical horizontal` or `top right bottom left` |
| `Grid rows` / `Grid columns` | 1…64 |
| `Theme` | `dark`, `light`, `blue`, `red`, `green`, `nord`, `sunset` |
| `Grid step` | Integer; 0 turns off the visual grid |
| `Icon` | Path relative to the `.ark`/`.arkui` of a `.png` or `.ico`; `Button` only |
| `Icon size` | Positive integer 1…16384 (px); empty = default; `Button` only |
| `Icon align` | `Inherit`, `Left`, `Center` or `Right`: `Center` centers the icon and `Right` puts it on the right; `Inherit` and `Left` keep the default left placement; `Button` only |
| `Browse icon...` / `Browse picture...` | Opens an image file dialog (`*.png; *.ico; *.jpg; *.jpeg; *.bmp`); `Browse icon...` (`Button`) puts the chosen path into `Icon`, `Browse picture...` (`Picture`) puts it into `Text`, and `Apply properties` saves it |
| `Corner radius` | Integer 0…16384 or empty to use the skin's value; controls only |
| `Text align` | `Inherit`, `Left`, `Center` or `Right`: text alignment inside the control (independent from `Align`, which places the control in its parent). In `ListView` it applies to headers and cells; `ModifyCol(..., "Right")` takes precedence |
| `Sidebar items` | Sidebar items text; the **Edit Sidebar items...** button edits them. In text form entries are separated by `|`: `icon>Label#badge@link!handler^height`, `~Section` and `-` (divider) |
| `Expanded width` | Sidebar width when expanded: integer 0…16384 (px); empty = default |
| `Expand on hover` | `true` or `false`: expands the sidebar when the mouse hovers over it |
| `Always expanded` | `true` or `false`: starts expanded and stays expanded |
| `Float` | `true` or `false`: positions the sidebar as a floating overlay against a window edge |
| `Anchor` | `left` or `right`: window edge used by a floating sidebar |
| `Offset X` / `Offset Y` (Sidebar) | Integer 0…16384 (px): offset X from the anchored side and offset Y from the top of a floating sidebar |
| `Animation ms` | Integer 0…16384: expand/collapse duration in milliseconds; 0 = instant |
| `Header` / `Footer` | Sidebar header / footer text |
| `Header fixed` / `Footer fixed` | `true` or `false`: keeps the header / footer pinned while the items scroll |

**Events available by type** (the Designer shows only those of the selected
control; the `.arkui` also accepts any you add by hand):

| Type | Events |
|---|---|
| `Button` | `click`, `focus`, `lostfocus` |
| `Edit` | `change`, `submit`, `focus`, `lostfocus` |
| `DropDownList`, `ComboBox` | `change`, `focus`, `lostfocus` |
| `CheckBox`, `RadioButton`, `Toggle` | `click`, `change` |
| `Picture` | `click`, `doubleclick`, `mouseover`, `mouseleave` |
| `Sidebar` | `click`, `change`, `link` |
| `Tab` | `click`, `change` |

`Sidebar` also shows `Sidebar items`, `Expanded width`, `Expand on hover`,
`Always expanded`, `Float`, `Anchor`, `Offset X`, `Offset Y`, `Animation ms`,
`Header`, `Footer`, `Header fixed`, `Footer fixed` and `Corner radius`.
The **Edit Sidebar items...** button opens a `Sidebar items` window with a list,
the buttons `Add`, `Delete`, `Up`, `Down`, `Apply` and `Close`, and these fields:
`Text` (label of the item), `Icon / image` (optional icon or image path; `Browse...`
picks a file), `Badge` (optional badge text), `Link` (optional link target),
`On click handler` (optional click handler name), `On change handler` (optional
change handler name), `Height (px)` (optional height in pixels, 0…16384; empty =
default) and `Kind` (`Item`, `Section` or `Divider`). The canvas shows it open
to edit the items.
| `ListBox` | `change`, `doubleclick`, `contextmenu` |
| `ListView` | `doubleclick`, `colclick`, `itemselect`, `contextmenu`, `change` |
| `Slider`, `ProgressBar` | `change` |
| Window | `close`, `size` |
| Panel | `close` |
| `Panel position` | `center` (centers when opened) or `top-left` (uses the offsets as coordinates) |
| `Offset X` / `Offset Y` | Integer −16384…16384; offset from the panel anchor |
| `Radius` | Integer 0…64 or empty to use the skin's |
| `Dismiss` / `Visible at start` / `Follow window` | `true` or `false` |
| `On close` | ASCII identifier of the `.ark` handler |

`Inherit` is used in controls to return to the parent stack's alignment.
Containers do not accept `Inherit`: they always have their own alignment.

**`Hug` = fit the children.** If you have a `stack vertical` with two or three
buttons and you want the stack to measure exactly what they occupy (the widest
button and the sum of heights plus the `Spacing`), set `Width: Hug` and `Height: Hug`.
`Auto` also calculates the intrinsic size, but **stretches** when the parent
is `Stretch`; `Hug` ignores that stretching.

The format's dimensional limits are 1…16384 px.

---

## 4. Step-by-step workflow

### 4.1 Create a layout from scratch

1. Open `arkui-designer` with no arguments (or click `New` at any time):
   you get `grid root` → `stack vertical content`.
2. Select `content` in the **Layout tree** (it is the parent container).
3. In **Controls**, choose `Text` and click `Add`. It is created with an automatic ID.
4. Change the `Text` in **Properties** and click `Apply properties`.
5. Add a `Button`, set `Class: primary` and `On click: Guardar`.
6. Save with `Save as…` as `mi_app.arkui`.

### 4.2 Nest containers

1. Select in the tree the container inside which you want to work.
2. Click `Vertical`, `Horizontal` or `Grid` (section `CONTAINERS`).
3. The new container becomes a child of the selected one.
4. Select the new container and add controls inside it.

In a grid, children are placed automatically in the first free cell. The
designer offers no fields for `row`, `column`, `row-span` or `column-span`,
although the `.arkui` format accepts them if written by hand.

### 4.3 Delete and select

- **Select**: click on the control on the canvas or click the node in the
  tree. The `canvas_status` label shows the surface, the selected id, its size
  and the scroll (for example `Window · root · 640 × 420 · scroll 0, 0`).
- **Delete**: select and click `Delete selected` **or the `Delete` key**. `Removed the selected layout item`
  appears. The root cannot be deleted: `The root grid cannot be removed`. The key
  does not delete while focus is in a text field of `Properties`.

There is no drag to reorder or command to change a node's parent:
delete and add again if you need another structure.

### 4.4 Edit the window

1. Select `root` in the tree.
2. Fill in `Window title`, sizes, minimums and `Theme`.
3. Adjust `Grid step` only if you want another visual grid.
4. Click `Apply properties`.

`Grid step` **does not affect the layout**: it is an editing guide. The window is
configured to start maximized from the `.ark` with `ArkUI.Show("Maximize")`,
not from the designer.

### 4.5 Load a skin

1. **File → Load skin…** and choose, for example,
   `examples/demos/showcase-light.arkskin`.
2. If the file has no rules, `No skin rules found in …` appears.
3. The skin is applied to the canvas and to already open preview windows.
4. For the change to be permanent, the `.ark` script must load the same skin
   with `ArkUI.LoadSkin(...)`: the designer **does not embed skins in the `.arkui`**.

### 4.6 Preview

- Click `Preview` to open a window with the document's title, size, minimums, theme and
  skin. You can open several.
- **If you are editing a panel** (you selected the panel or a control of it), the
  preview shows **the panel alone**, with its size: that way you see how it turns out
  without opening the parent window. The preview title is
  `Panel <id>`.
- Use ARK's title bar maximize button to test reflow.
- On resize, you can check that percentages and `Fill` adapt to the new size.
- There is no own "maximize preview" command: the window button is used.

### 4.7 Work with floating panels

1. Click `Floating panel` in the palette. `Panel panel1` appears in the tree
   and the canvas switches to showing its layout (it starts with a `grid body`).
2. Add controls and containers as in the window; they enter the selected panel.
   The grid and the canvas clipping use the panel size.
3. Select `Panel panel1` in the tree and adjust `Width`, `Height`,
   `Panel position`, `Offset X/Y`, `Radius`, `Dismiss`, `Visible at start`,
   `Follow window` and `On close` in properties.
4. Click `Grid root` to return to the window canvas.
5. Save: the document is written with header `arkui 3`. In the `.ark`, the panel
   is available as `ArkUI.Panels["panel1"]` and its controls as
   `ArkUI["<id>"]`.

### 4.8 Export a basic `.ark` that already shows the GUI

1. Click `Export .ark` on the button bar. A **complete `.ark` skeleton**
   is copied to the clipboard, not just the list of ids:
   ```ahk
   ; Skeleton generated by arkui-designer — interface only.
   ; Save this text as .ark next to mi_app.arkui.
   #ArkUI "mi_app.arkui"

   ; Window handles
   nombre := ArkUI["nombre"]
   guardar := ArkUI["guardar"]  ; On click: Guardar

   ; Panel alta_libro  (On close: OnCerrarAlta)
   alta_libro := ArkUI.Panels["alta_libro"]
   campo_titulo := ArkUI["campo_titulo"]

   ; Empty handlers: the .arkui references them; fill in the logic.
   Guardar(ctrl, event) {
       ; TODO
   }
   ```
2. Paste the text into a plain file, save it as `mi_app.ark` **in the same
   folder as the `.arkui`** and run it with `ark.exe`. The design window
   appears as it was in the Designer; you do not need to write anything else.
3. The handlers already come declared empty (with their signature `(ctrl, event)`) so
   clicks do not remain without a function. Complete each one with your logic.
4. Inside a handler, aliases are not visible by themselves: AHK v2 assumes local
   variables. Add `global nombre, guardar, alta_libro` in that handler,
   or use `ArkUI["id"]` / `ArkUI.Panels["id"]` directly.
5. If the `.arkui` does not exist yet with that name, the skeleton includes a warning:
   save it from the Designer before running the `.ark`.

---

## 5. The canvas

- The canvas is its own **child window** in the center: it clips the design to its
  area and does not invade the side columns.
- The `canvas_status` label in the canvas toolbar names the active surface
  (`Window` or `Panel <id>`), the selected id, the surface size and the current
  scroll.
- **Scrolling**: the canvas has **visible scrollbars** on
  the right and bottom edges when the design does not fit. Drag the thumb,
  click the track to move one page, or use the buttons
  `←` `→` `↑` `↓`, the wheel (vertical), `Shift`+wheel (horizontal) and
  **left-button dragging from the background** of the canvas. A click without
  drag on the background selects the root container. Scrolling is
  clipped to the design size. Also, when you select a node in the
  **Layout tree** the canvas **scrolls on its own** until it is visible: it is the
  way to edit a control that is out of view.
- **Zoom**: the `-` and `+` buttons (25% steps, from 25% to 200%), or
  `Ctrl`+wheel. Zoom keeps the center of the view fixed and the label
  `100%` shows the current value; the bars and scrolling are recalculated
  with the scaled size.
- **Design mode**: the canvas controls are painted as they are at runtime
  but are **inert**: a click selects them (and opens their properties), but
  it does not press them, does not open dropdowns, does not write into `Edit`,
  does not move focus and does not trigger any handler. To change their value use `Properties` or
  the `.ark` itself.
- The grid is drawn every `Grid step` pixels when the value is greater than 0.
- The selection rectangle is a 2 px border in accent color with a
  decorative handle at the bottom right: it **does not resize**.
- Some controls show sample data (`Item 1…3`, columns
  `Name|Value`, tab, progress at 65%, slider at 35%) so the real look
  is visible.
- No `x`/`y` coordinate is saved: the rectangles are ephemeral.

---

## 6. Saving, opening and migrating

- `Save` uses the file field; if it has no extension, it adds `.arkui`.
- `Save as…` opens a dialog with `*.arkui` filter.
- On save the document is validated. A new document is written with header
  `arkui 3`; an opened document keeps its header version (`arkui 2` or `arkui 3`)
  unless you add a panel, which switches it to `arkui 3`.
- Opening an `arkui 1` document migrates it in memory to `grid root` (1×1) +
  `stack vertical content`, preserving title, size, theme and events; it is then
  written as `arkui 2`. Fixed `x`/`y` positions and v1 minimum sizes **are not preserved**.
- If you click `Apply properties` with invalid values, the document remains
  untouched and the error appears in `status`.

If there are unsaved changes, **New**, **Open**, **File → Exit** and closing the
main window ask for confirmation with a native prompt ("Save changes to ...?"
with Yes / No / Cancel): Yes saves before continuing (if the document was never
opened or saved, it opens **Save As**), No discards the changes and Cancel
leaves the editor as it was. Reverting a property to its original value does not
count as an unsaved change.

Typical errors on opening: `empty .arkui document`, `expected 'arkui 2' or
'arkui 3' as the first line`, `panel blocks require the arkui 3 header`,
`missing 'window { ... }' block`, `missing root 'grid ...' block`,
`duplicate layout id`, `unknown theme`, `grid ... has no free cells`.

---

## 7. Limitations and scope

1. You cannot drag or resize a control with the mouse. Dragging
   on the canvas background **scrolls the view**, it does not move controls.
2. There is no drag reordering or parent change. To place a
   new control before/after another, select that other one and use the
   `Before selected` / `After selected` dropdown of `Controls`; you do not need to delete the
   existing ones.
3. There are no UI fields for `row`, `column`, `row-span` or `column-span`.
4. The palette is limited to the 23 types the program already supports.
5. Skins are applied in memory, they are not saved inside the `.arkui` or
   embedded in a compiled `.exe`.
6. There are no keyboard shortcuts.
7. Events are saved as handler names; the designer does not execute them.
   The logic always lives in the `.ark`. Events the Designer does not show
   for that control type (for example `on.close` on a control) are preserved
   on save: only visible fields are modified.
8. The three columns are recovered from **Window** or the button bar.
9. The `Grid step` is visual only: the runtime ignores it.
10. The **title bar** is not declared from `.arkui`: its buttons are
    built in the `.ark` with `MenuBar`/`ArkUI.MenuBar`. The
    Designer does not yet have a section to declare them.
11. The preview shows the main window. Panels are edited on the
    canvas (by selecting them in the tree, which changes the active surface) and
    checked by running the `.ark` with a runtime that supports `arkui 3`.
12. When a panel is created it is selected and the canvas switches to its surface at
    the origin (scroll 0,0); its real position is decided by `Panel position` when
    the script runs.
13. The Designer does not check that the handler exists in the `.ark`; it only validates
    that the name is an ASCII identifier. If it does not exist, the runtime
    executes nothing when the event occurs.

---

## 8. Recommended tours

| Document | What to practice |
|---|---|
| `examples/demos/1_showcase.arkui` | Showcase window with a sidebar and pages for home, form, data, agenda, report, effects and notices (panels, dialogs, menus and skin effects). |
| `examples/demos/2_desktop.arkui` | A desktop inside one window: wallpaper, floating widgets, top bar, dock and movable panels (files, browser, mail, messages, calendar, photos, music, notes, calculator, settings and about). |
| `examples/demos/3_manual.arkui` | The manuals, live: one panel per subject (controls, text and buttons, gradients, effects, motion, lists, list colors, database, panels and menus, dialogs, keys and mouse, the language and windows), plus search and mover examples; a strip shows the last line and its result. |

The example skins are in `examples/demos/*.arkskin`.

---

## 9. Troubleshooting

| Symptom | Solution |
|---|---|
| The properties panel does not appear | **Window → Show properties** menu. |
| `could not create the designer menu` appears | Fixed in 0.1.32. The menu is optional: the app is still usable and `New` is also on the button bar. |
| Clicking the canvas does not select | Select in the **Layout tree**; it is more precise with nested containers. |
| The canvas does not scroll with the arrows | The design fits entirely in the view: there is nothing to scroll. |
| The scrollbars do not appear | They are only shown when the design (at the current zoom) does not fit; try `+` or check the window size. |
| Dragging selects instead of scrolling | Drag from the **background** of the canvas (area without a control); over a control, the click selects it. |
| `Apply properties` changes nothing | Check the message in `status`: validation failed and the changes were discarded. |
| The preview does not change skin | Reload the skin or open a new preview. |
| The layout moves on maximizing | It is the expected reflow; check `Fill`/percentages and `Follow window` in panels. |
| The canvas shows the wrong layout | Select `Grid root` for the window or the `Panel <id>` node for that panel. |
| Another extension appears when saving | Write the full path ending in `.arkui`. |
| The `.ark` does not find the handler | The name in `On click` must match the script function exactly. |
