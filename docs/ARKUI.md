# `.arkui`: declarative UI and visual designer

An `.ark` script can explicitly enable an `.arkui` interface:

```ahk
#ArkUI "app.arkui"
```

The path is resolved from the folder of the `.ark` file. Without the directive,
the traditional AutoRustKey GUI stays unchanged. The `.arkui` file describes the
window and a tree of containers and controls; events and logic stay in the
`.ark` script.

## Layout without coordinates

Versions 2 and 3 of the format do not store `x`/`y` positions. The root element
is a `grid`; a cell can contain another `grid` or a `stack`, and a `stack`
arranges its children vertically or horizontally. The engine computes temporary
rectangles when showing or resizing the window. Version 3 adds `panel` blocks
for internal floating windows. The designer's grid size is a visual editing aid:
it does not affect runtime layout.

```text
arkui 2

designer {
  grid-step: 10
}

window {
  title: "My app"
  width: 480
  height: 300
  caption: false        ; optional: no title bar or min/max/close
  maximized: true       ; optional: starts maximized (default false)
  visible: false        ; optional: the script starts without showing it (tray app; opened with ArkUI.Show())
  theme: dark
  on.close: OnClose
}

grid root {
  rows: 1
  columns: 1
  gap: 0
  padding: 0

  stack vertical content {
    spacing: 12
    padding: 16
    align: stretch
    class: form

    control button save {
      width: 120
      height: 32
      align: center
      text: "Save"
      class: primary
      on.click: Save
    }
  }
}
```

**Sidebar:** `control sidebar <id>` is a side bar that starts narrow and expands
on mouse hover:

```text
control sidebar nav {
  width: 64
  expanded-width: 250
  expand-on-hover: true
  expanded: false       ; true = always expanded
  float: true
  anchor: left          ; left | right
  offset-x: 14
  offset-y: 14
  animation-ms: 180     ; expansion duration
  radius: 14            ; bar radius
  height: 40%           ; bar height (does not change on hover)
  header-fixed: true    ; false = scrolls with the items
  footer-fixed: true

  header {
    height: 58
    stack horizontal brand {
      width: fill
      height: fill
      control text name {
        text: "NORTHWIND"
        width: fill
        height: fill
      }
      control picture logo {
        text: "logo.png"
        width: 32
        height: 32
      }
    }
  }

  footer {
    height: 46
    stack horizontal support {
      width: fill
      height: fill
      control text label {
        text: "Support"
        width: fill
        height: fill
      }
    }
  }

  sidebar.item1 {
    Text: "Home"
    Icon: "home.png"
    Height: 44
    Onclick: OnItem
  }
  sidebar.item2 {
    Text: "Project"
    Icon: "project.png"
    Link: "https://slack.com"
    Onclick: OnItem
  }
  sidebar.section3 {
    Text: "Service"
    Section: true
  }
  sidebar.item4 {
    Text: "New task"
    Icon: "plus.png"
    Badge: "1"
    Onchange: OnItemChanged
  }
}
```

Each item is a `sidebar.itemN { ... }` block (or `sidebar.sectionN` /
`sidebar.dividerN`). Fields: `Text`, `Icon`, `Badge`, `Link`, `Height`, `Onclick`,
`Onchange`, `Section`, `Divider`, and `Kind`. Keys are case-insensitive.
`Height` sets the height of that item in pixels; without it, an item is 36 px, a
section 26 px, and a divider 9 px.
`Onclick: project@https://...` is also accepted and takes the right part as the
link. The earlier compact format (`items: "icon>Text#badge@link"`) is still
valid for old documents, but the writer generates blocks.

`Value` is the 1-based index of the selected item. Per-item handlers receive
`(ctrl, event)`; if present, they replace the sidebar's global events for that
item. If the sidebar height is not enough for all items, the item area clips and
scrolls (mouse wheel, overlay bar, and automatic scroll to the active item);
items are no longer drawn outside the control.
With `float: true`, the expanded bar is painted as an overlay and does not change
the layout; `anchor` + `offset-x`/`offset-y` detach it from the edges and reserve
no width. With `float: false`, it is docked to three edges: top,
left/right according to `anchor`, and bottom (full height); **it still expands
on hover**. `float` only decides floating vs docked.
`expanded: true` starts expanded and keeps it always expanded, regardless of
`expand-on-hover`.
`animation-ms` controls the speed (0 = instant); `radius` defines the radius.
`header { ... }` and `footer { ... }` are **ARKUI containers** (they accept
stacks, grids, texts, pictures, buttons, and other containers). Text
`header:`/`footer:` still exist for compatibility. With
`header-fixed`/`footer-fixed` set to `true`, they stay fixed at the top/bottom;
when `false`, they scroll with the list. Content is clipped to the Sidebar and
fits the expanded width.

With the Sidebar collapsed, Header/Footer show **only their first image**
(icon/picture); texts, buttons, and other children are hidden. If the container
has no image, it shows nothing while collapsed. When expanded, it shows all its
children again.
Skin: `sidebar { background, color, accent-color, border-color, radius }`.
At runtime: `sidebar.Add("icon>Text#badge@link")` and `sidebar.Clear()`.
`sidebar.SetBadge(n, "13")` changes the counter of item `n` (1-based).

**Vertical tabs:** a narrow `sidebar` (`width` = `expanded-width`,
`expand-on-hover: false`, `float: false`) with `selection-style: tab` in the skin
draws the selected item as a tab attached to the content: it reaches the right
edge, takes `selection-background` (the body color), and leaves with two concave
curves of `tab-radius`. `selection-bar` is the color mark on the left;
`icon-tint: true` tints PNG icons with a color using `color`, `hover-color`, or
`selection-color`; `tooltip-background` shows a balloon on mouse hover with the
item's `Text` and `Badge` (`badge-background`).

**Toggle / switch:** `control toggle <id> { text: "..." }` is an on/off switch
with `Value` (`0`/`1`), `click`/`change` events, and its own `toggle` skin:
`background` (off track), `accent-color` (on track), `color` (label), `radius`,
and `disabled-background`/`disabled-accent-color`/`disabled-color` for the
disabled state.

**Buttons with an icon:** a `control button` accepts `icon: "path.png"` or
`icon: "ruta.ico"` (relative to the `.ark` file). GDI+ draws the icon centered,
without stretching it, next to the text; if `text` is empty, it becomes an
icon-only button and you should set a square `width`/`height`. At runtime:
`ArkUI["button"].SetImage(path)` or `ArkUI["button"].Icon := path`. With
`icon-align: right`, the icon is drawn after the text; `icon-align: center`
centers it, and `icon-size: 32` sets its side in pixels (without `icon-size`, it
fits the button height, capped at 24). The path is resolved against the `.ark`
file; on Windows, double the backslashes (`"D:\\imgs\\logo.png"`).

**`edit` extras:** `placeholder: "Member number or name"`,
`prefix: "$"`, `suffix: "auto"`, and `hint: "F2"` (key on the right). An
`edit` also accepts `icon: "search.png"` (icon on the left) and
`clearable: true`: while it has text, it shows a × (in place of the
`hint`) that clears the field and fires `on.change`. On a
`button`, `hint: "Enter ↵"` draws the key next to the text, and
`icon-align: center` **with text** puts the icon above and the text below
(buttons of a vertical navigation bar). If the text does not fit the
width, it breaks by itself into two lines at the most even space (`"Change /
checkbook"`).

**Progress ring (`progressring`, alias `ring`):** ARK's own control, a circle
that fills clockwise from 12 o'clock.

```text
control progressring timer {
  text: "14:04"          ; large number in the center (empty = percentage)
  subtitle: "CUSTOM 30M" ; small line below
  value: 531             ; between min and max
  min: 0
  max: 1000              ; default 0-100
  thickness: 12          ; ring thickness (default 6% of the side)
  countdown: true        ; starts full and empties (see below)
  subtitle-size: 11      ; subtitle size (default 30% of font-size)
  width: fill
  height: 236
}
```

With `countdown: true`, the ring draws **what is missing**: when `value` is at
`min` it is full and becomes empty when `value` reaches `max`; the gap moves
clockwise from 12 o'clock. Without `text`, the percentage is also what is
missing. `value`, `min`, and `max` also work on `progress` and `slider`
(`min`/`max` are equivalent to the `Range0-1000` option of `Gui.Add`). Colors go
in the skin (`progressring { accent-color; track-color; color; muted-color;
font-* }`, see `SKINS.md`). From the `.ark` file: `ArkUI["timer"].Value := n`,
`ArkUI["timer"].Text := "13:59"`, and `ArkUI["timer"].Subtitle := "FOCUS 25M"`.
Without `.arkui`: `g.Add("ProgressRing", "w200 h200 Range0-1800", "30:00")`.

**Divider (`splitter`, 0.2.20):** a line between two siblings in a `stack` that
you drag with the mouse to share the space between them. In a horizontal stack
it changes widths; in a vertical one, heights.

```
stack horizontal main {
  spacing: 0
  stack vertical left { width: 690 }
  control splitter divider {
    width: 10            ; draggable strip; the line runs down the middle
    min-before: 560      ; minimum pixels for the previous panel (default 100)
    min-after: 420       ; and for the next one
    on.change: SaveDivider
  }
  stack vertical right { width: fill }
}
```

Without `value`, the declared sizes of the panels apply. `value` (and
`ArkUI["divider"].Value` in the script) is the first panel's share, in
thousandths: `500` is half. Being a proportion, it works the same on another
screen or when the window is resized. `change` arrives only once, on release; to
remember it:

```ahk
width := IniRead(INI, "Window", "Division", "")
if RegExMatch(width, "^\d+$")
    ArkUI["divider"].Value := width

SaveDivider(ctrl, *) {
    IniWrite(ctrl.Value, INI, "Window", "Division")
}
```

One per stack (for more, nest another stack); it does not work inside a `panel`
or a `grid`. Skin: `splitter` selector, with `border-color` for the line and
`accent-color` for the line on mouse hover.

**HTML view (`htmlview`, alias `html`):** shows an HTML document inside the
window, drawn by ARK with GDI+ (no browser). Useful for viewing a report while
you build it:

```text
control htmlview view {
  text: ""
  width: fill
  height: fill
}
```

```ahk
ArkUI["view"].Text := html            ; replaces what is shown, keeping the position
ArkUI["view"].ScrollTo("row40")       ; scrolls down to the element with id="row40"
HtmlToPdf(html, A_ScriptDir . "\report.pdf")   ; the same HTML on A4
```

Without `.arkui`: `g.Add("HtmlView", "w600 h500", html)`.

It understands what a report uses: headings, paragraphs, lists, tables
(`colspan`, `border-collapse`, `<thead>`), `<b>`, `<i>`, `<u>`, `<br>`, `<hr>`,
disk or network images, `<style>` and `style=""` with tag selectors, `.class`,
`#id`, descendant, `>`, `:first-child`, `:last-child`, and
`:nth-child(even|odd)`; `margin`, `padding`, `border`, `width`, colors,
alignment, `display: flex`, and `@media`. It does not do JavaScript, `position`,
`float`, `rowspan`, rounded corners, or `http:` images. An image can go inside
the HTML, with no separate file:
`<img src="data:image/png;base64,...">` (PNG, JPG, GIF, or BMP). Fonts are Arial,
Times, or Courier. Variable text is escaped (`&amp;`, `&lt;`, `&gt;`).

`HtmlToPdf(Html, File)` uses the `@media print` rules, an A4 sheet with a 1 cm
margin, repeats `<thead>` on each page, and does not split rows. It replaces the
file if it exists; it errors if it cannot write it.

`HtmlPrint(Html)` opens the Windows "Print" dialog and prints the same as the
PDF, fitted to the selected printer's paper (A4, Letter, landscape). It returns
1 if it printed and 0 if it was canceled; it errors if there is no printer.

**Text alignment:** `text-align: left|center|right` applies to the control's
content and is independent of layout `align` (which places the control inside
its parent). It is available on Text, Edit, Button, CheckBox, Radio, ListBox,
ListView, and other controls that draw text; the Designer shows it as
`Text align` and saves it in the `.arkui`. In `ListView`, it affects headers and
cells of columns that have no explicit alignment; `ModifyCol(n,
"Right"/"Center")` still takes precedence over the global value.

**Events:** in addition to `on.click`, the `.arkui` accepts `on.change`,
`on.submit`, `on.focus`, `on.lostfocus`, `on.doubleclick`, `on.colclick`, and
`on.itemselect` on the controls that emit them; the window accepts
`on.close`/`on.size`, and panels accept `on.close`.

**Right click (`on.contextmenu` / `OnEvent("ContextMenu", H)`):** in a list it
selects the row underneath and calls `H(Ctrl, Item, IsRightClick, X, Y)`, with
`Item` = row (1-based, `0` outside the rows) and `X`/`Y` inside the window. Any
control emits it; the keyboard Menu key does not.

**`ListView.ClickedCol`** returns the 1-based column of the **cell** of the last
click (also on `doubleclick`), not only of the header. It returns `0` for the
header, empty area, scrollbar, or when there has been no click yet. It uses the
effective column widths, so it works with `Stretch` and on resize. `on.colclick`
is still the header event.

Size values accept `Auto`, `Hug`, `Fill`, a percentage from `1%` to `100%`, or a
positive fixed dimension. `Hug` fits the container to the size of its children
**even if the parent is in `Stretch`**: a `stack vertical` with `width: hug` and
`height: hug` measures exactly what its buttons occupy (the widest one and the
sum of heights plus `spacing`). `Auto` stretches with a `Stretch` parent; use
`Hug` when you want the stack to "hug" its content.
`spacing`/`gap` controls the distance between children, `padding` the
container's inner space, and `margin` the outer space of each control or
container inside its parent. `padding` and `margin` accept one, two, or four
numbers: `8` applies 8 px to all four sides; `4 12` means
`vertical: 4, horizontal: 12`; and `2 8 4 6` means
`top, right, bottom, left`. The previous single-value form is still valid, and
the designer keeps the compact form when saving.

**Defaults:** every container starts with `padding: 8` and `spacing`/`gap: 8`.
They can be set to `0` explicitly. That padding is a *wish*, not a straitjacket:
if a child declares a fixed size (`height: 32`, `width: 240`) that does not fit
the inner area but does fit the container's outer box, the padding gives way and
the control keeps its declared size, centered. It used to clip silently to the
inner area: a 36 px row with `padding` 8 left 20 px, and a 32 px `Edit` was
drawn at 20 without warning. On the main axis of a stack, clipping still happens
when the container is smaller than the child (there is no physical room).

The container's `align` centers, aligns to start/end, or stretches its children
on the cross axis of a stack. A control can define its own `align` to override
that inherited alignment; `Inherit` in the designer returns to using the
parent's alignment. In a stack, individual alignment acts on the **cross axis**,
not the main one; for example:

```text
stack horizontal band {
  spacing: 8
  align: end
  control text title { width: fill height: 20 }
  control button reset { width: 110 height: 30 align: end class: danger }
}
```

Here the button's `align: end` moves it down to the bottom edge of the horizontal
band; it does not move it to the end of the row. In a grid it centers/aligns on
both axes. In a `grid`, `row` and `column` (optionally
`row-span`/`column-span`) assign a cell; elements without a cell are placed in
the next free one. In stacks, the order of elements in the file is the
distribution order.

Quoted texts accept `\"`, `\\`, `\n`, `\r`, and `\t`. In Windows paths you must
**double the backslash**: `picture { text: "D:\\imgs\\logo.png" }`; with a single
backslash the parser fails with `unsupported escape`. The `text` of a `picture`
is a path: it is resolved against the `.ark` file (not the cwd); if the file does
not exist, the runtime writes `ark: picture not found: ...` to stderr and leaves
the broken-image placeholder. A `Picture` can be used as a button: it accepts
`on.click`, `on.doubleclick`, `on.mouseover`, and `on.mouseleave`; the Designer
exposes those four fields. Line comments `;` and `//` and block comments
`/* ... */` (which can span multiple lines) are allowed outside quoted values.
An **unknown property** does not break the file: `ark.exe` ignores it and warns
on stderr (`ark: warning: file.arkui: line N: unknown control property `x`
(ignored)`), visible with `--check` or `--console`. The ArkUI Designer still
rejects those files when opening them, so it does not lose the property on save.
Layout, control, class, and handler IDs use unique ASCII identifiers. Classes
are resolved with the `Class` selectors of `.arkskin`. A stack or grid **without
`class` is invisible**: it only distributes space among its children and paints
no background, border, or shadow. Assign `class` to the container when you want
it to be visible; the background, border, width, and radius are defined in
`.arkskin`. A fake `.plain` class is no longer needed to hide layout containers.

A `text` **does not wrap text by default**: if the string does not fit the
control's width, it is clipped on the right. With `text-overflow: ellipsis` in
the skin it ends in `…`. To distribute text across lines according to the width, set `wrap: true` on the
control:

```
control text body {
  text: "A long sentence..."
  wrap: true
}
```

The skin can also enable it with a rule (`text.card_body { wrap: true; }`); the
`.arkui` property wins over the skin. Wrapping is **opt-in** so old labels do
not reflow. The text is vertically centered as a block, so in tall boxes it will
sit in the middle, not at the top. If you prefer fixed positions, splitting by
hand with `\n` still works.

A multiline `edit` is declared with `rows: N` (equivalent to the `rN` option in
`.ark`): `rows: 4` creates four lines and the text wraps to the width
automatically. With `wrap: false` (AHK v2's `-Wrap`), long lines scroll
horizontally instead of wrapping.

When the content exceeds the `edit` height, the view scrolls by itself to keep
the cursor visible (also while typing or pasting). A vertical bar appears with
arrows, a draggable thumb, and mouse wheel support; the bar width is reserved
when calculating line wrapping, so the text never ends up underneath.
`↑`/`↓` move across **visual lines** keeping the column, `PageUp`/`PageDown`
jump one page, `Home`/`End` go to the start/end of the visual line, and
`Ctrl+Home`/`Ctrl+End` to the start/end of the document. Scrolling is calculated
over visual lines (including wrapped ones), not over the text's `\n` characters.

For example, assign `class: sidebar` to a stack and load this rule:

```css
.sidebar {
    background: linear-gradient(#ffffff, #e8efff);
    border-color: #4c6fa8;
    border-width: 1;
    radius: 12;
}

.plain {
    background: transparent;
    border-width: 0;
}
```

Declared controls are available in the script through the global `ArkUI` object,
using the ID as the name:

```ahk
ArkUI["save"].Text := "Saved"
```

**Containers** (`stack`/`grid`) are also in `ArkUI["id"]` (0.1.98; those inside
a `panel`, since 0.2.49) as a `GuiCtrl` of type `groupbox`. This is useful for
changing a container's background at runtime with `class` (a card that goes from
green to red according to the data) without overlapping controls:

```ahk
ArkUI["cState"].SetBackground("#CB2D3E", "#EF5B4C")
```

It is best not to move them with `Move`: the layout decides their place, and it
is recalculated on resize.

Declared events call the `.ark` handler, which receives the control object and
the event name. For `window.on.close`, the handler receives the GUI object and
`"close"`. The window **does not close** until the handler finishes: if it
returns `true`, it stays open (as in AHK v2), so a
`MsgBox("Quit?", , "YesNo")` can cancel the close. Full example:
[`examples/arkui_demo.ark`](../examples/arkui_demo.ark) and
[`examples/arkui_demo.arkui`](../examples/arkui_demo.arkui).

Existing `arkui 1` documents are read and migrated to a vertical stack in
memory. When saving from the designer, `arkui 3` is written if the document has
floating panels and `arkui 2` if it does not; both versions are still read.

## Floating panels (`arkui 3`)

A `panel <id> { ... }` block declares a floating region inside the same window,
with its own layout tree and no coordinates in the `.ark`:

```text
panel new_book {
  width: 430
  height: 380
  position: center       ; center | top-left
  offset-x: 0
  offset-y: 0
  radius: 14
  dismiss: true
  visible: false
  follow-window: true
  class: dialog
  on.close: CancelBook

  stack vertical body {
    spacing: 6
    padding: 18
    control edit title {
      text: ""
      width: fill
      height: 34
      class: input
    }
  }
}
```

Block properties: `width`/`height`, `position` (`center` computes `X`/`Y` on the
GUI thread at `Show()`; `top-left` uses `offset-x`/`offset-y`), `radius`,
`dismiss`, `visible` (default `false`), `follow-window`, `class` (added to
`panel` for `.arkskin`), and `on.close`.

The runtime publishes each panel in `ArkUI.Panels["<id>"]` and its controls in
`ArkUI["<id>"]`. The script only controls the lifecycle:

```ahk
panelNew := ArkUI.Panels["new_book"]
panelNew.Show()
panelNew.Hide()
```

Panel, container, and control IDs must be unique throughout the document. See
[`PANELS.md`](PANELS.md).

### Panels as windows, SVG icons, and balloons

- `drag-strip: 42` on a `panel`: the top 42 px drag it with the mouse, and a
  click brings it to the front. Events: `on.activate`, `on.move` (on release),
  and `on.doubleclick` (double-click on the strip).
- `tooltip: "Files"` on a control: balloon when the mouse rests on it.
- A `picture` image and a button `icon` accept an SVG: the path of a `.svg` file
  or the `<svg ...>` text itself. From the script,
  `ArkUI["photo"].Value := svg`. It covers shapes, strokes, gradients, groups,
  `use`, and text; not filters or masks.
- `icon-size: fill`: the icon fills the whole button.
- `SoundNote(note, ms?, volume?, instrument?)` plays a MIDI note (60 = middle
  C) without waiting for it to finish; `SoundNote()` silences everything. It is
  ARK's, not AHK v2's.

Full example: `examples/demos/2_desktop.ark`.

## Runtime behaviors worth knowing

- **`datetime`**: the format goes in `text`. With a date (`yyyy-MM-dd`), it drops
  down a calendar in the Windows language; with time only (`HH:mm`), hours and
  minutes.

These points are discovered by testing and are not inferred from the declarative
format:

- The body of an `.ark` function must start on the line after the signature.
  `F(a, b) { Y("x") }` on a single line is a parse error.
- An `.arkui` window draws its controls itself and does **not** expose them as
  Win32 child windows (`EnumChildWindows` returns 0), so an external harness must
  use real coordinates and clicks.
- `ComboBox.Choose(n)` and `DropDownList.Choose(n)` change the selection but do
  **not** fire `on.change`; that event is reserved for real user interaction. If
  an initial `Choose()` must recalculate dependencies, call the handler from the
  `.ark` after assigning the value.
- Enter in an `Edit` fires `submit`, but does **not** move focus by default. The
  handler's `ctrl` parameter brings `Name`, `Hwnd`, `Text`, `Value`, and `Type`,
  which allows non-linear jump tables. Auto-advance exists as an explicit
  per-control option, `TabOnEnter` (alias `EnterNext`), not as a global behavior.
  See [`PANELS.md`](PANELS.md).
- `TabOnEnter` and `SelectOnEntry` (alias `SelectedOnEntry`) are real properties
  of an `Edit`, off by default:

  | Form | `TabOnEnter` | `SelectOnEntry` |
  |---|---|---|
  | `.arkui` | `tab-on-enter: true` | `select-on-entry: true` |
  | `.ark` | `ctrl.TabOnEnter := true` | `ctrl.SelectOnEntry := true` |
  | options | `Opt("TabOnEnter")`, `Add(..., "TabOnEnter")` | `Opt("SelectOnEntry")` |
  | classic API | `GuiSetEnterNext(id, control, true)` | `SelectedOnEntry` option |

  With `TabOnEnter`, Enter jumps to the next interactive control (in `.arkui`
  order, skipping `Text`, `Picture`, `Progress`, hidden, and disabled controls),
  does **not** emit `submit`, and does not wrap back to the first control from
  the last one. With `SelectOnEntry`, on receiving focus (by Tab, by code, or by
  click) all text is selected; the selection survives the click that gave focus,
  so typing replaces the content. Reading the property returns the effective
  value with either name.
- `TabStop` (like `WS_TABSTOP` in AHK): `tab-stop: false` in the `.arkui`,
  `ctrl.TabStop := false`, or the `-TabStop` option removes the control from the
  Tab/Shift+Tab cycle and from `TabOnEnter` jumps; it still accepts clicks.
  Useful so Enter goes from Edit to Edit without landing on intermediate
  buttons. While a panel is visible, Tab and `TabOnEnter` only go through the
  controls of that panel (the topmost one), not those of the window behind it.
- Focus: `g.FocusedCtrl` returns the focused `GuiCtrl` (`""` if none),
  `ctrl.Focused` returns `true`/`false`, and in the classic API,
  `GuiGetFocusedCtrl(id)` returns the control ID (`""` if none).
- In `DropDownList` and `ComboBox`, the `rN` option (or `rows: N` in the
  `.arkui`) does **not** change the height of the closed control: it sets how
  many rows the list shows when dropped down. The height of the closed control
  comes from `h` or the default value.
- `Gui.Add` warns on the console (`ark: warning: ... unknown option(s)`) when a
  bare option is neither AHK v2 nor ARK, instead of silently ignoring it. With
  `#Warn` or `--strict`, the warning is an error. `key=value` options are inline
  styles and are not validated here.
- `switch value [, CaseSense] { case a, b: … default: … }` works as in AHK v2
  (no fallthrough; a false `CaseSense` compares without case). Without a value,
  each `case` is a condition. `Loop Parse` also accepts the v1 comma:
  `Loop Parse, text, ","`.
  With no delimiters (`Loop Parse text`), it walks **one character per pass**,
  as in AHK v2 (before 0.1.87 it split on spaces and tabs).
- `Loop Files Pattern [, Mode]` loops over files (`F`, default), folders (`D`),
  or both, and with `R` also subfolders. Inside: `A_LoopFileName`,
  `A_LoopFilePath`, `A_LoopFileFullPath`, `A_LoopFileDir`, `A_LoopFileExt`,
  `A_LoopFileSize(KB/MB)`, `A_LoopFileAttrib`, and `A_LoopFileTime*`. The list is
  taken when entering the loop.
- `Loop Read Input [, Output]` does one pass per line (`A_LoopReadLine`, without
  the line break). With `Output`, `FileAppend text` without a file writes there.
- `n++`, `n--`, `++n`, and `--n` are valid standalone and inside expressions
  (`while i++ < 5`, `y := n++`). `a - -b` (with a space) is still subtraction.
- Implicit concatenation as in AHK v2: `x := s "|" n`, `FileDelete dir "\x"`,
  and `s (x)` **with a space** concatenates (`s(x)` without a space calls).
  ARK's own exception: `x := FileRead "ruta"` calls if `FileRead` is a function
  and there is no variable with that name.
- `Loop Reg Key [, Mode]` loops over values (`V`, default), subkeys (`K`), or
  both, with recursive `R`: `A_LoopRegKey`, `A_LoopRegName`, `A_LoopRegType`,
  `A_LoopRegTimeModified`.
- `ClipWait([Seconds, AnyData])`, `ControlClick` (also on controls of an ARK
  window, by ClassNN, name, or text), and `GetPos`/`GetClientPos` of `Gui` and
  `GuiCtrl`.
- `!==` is the "not equal" that distinguishes case (`"A" !== "a"` is true);
  `!=` does not distinguish it.
- `and`/`or` (`&&`/`||`) short-circuit as in AHK (0.1.91): if the left side
  already decides, the right side is not evaluated (`(StrLen(v) = 8) and (v <
  today)` does not compare an empty `v`). `<`, `>`, `<=`, `>=` compare as numbers
  if both are numbers and, if not, alphabetically without case sensitivity
  (before they gave the error `` `` is not a number``).
- An uncaught error shows which functions it passed through, from innermost to
  outermost: `in: StateMark <- DataPanel <- GUI_Main` (0.1.91).
- `IsTime(v)` (0.1.90), as in AHK v2: true if `v` is a full `YYYYMMDDHH24MISS`
  or trimmed to pairs (`2026`, `202604`, `20260430`…), digits only, year from
  1601, and an existing date: `IsTime("20260431")` and `IsTime("20230229")` are
  false.
- `lv.Modify(n, "Group")` turns the row into a group header (a full-width band;
  `-Group` makes it normal again). `ctrl.Class := "segon"` changes the skin class
  live, and `ctrl.Class` reads it. `SetImage`/`SetIcon` also work on `edit` and `picture`.
- In `.arkui`: `icon-align: right` on an `edit` puts the icon at the end
  (calendar, checkmark); in compact `sidebar` items, `^N` at the end sets the
  item height (`~SERVICES^34`, `icon>All#104^44`) and `#*N` marks the counter as
  an alert. A `sidebar` with `expanded: true` is always drawn open even if
  `width` and `expanded-width` are equal, and its header/footer controls receive
  clicks.
- `ListView.ModifyCol(N, "80 Right")` aligns the header and cells of that
  column. `ModifyCol(N, "Right")` and `ModifyCol(N, "80 Right", "NET")` are also
  accepted. `InsertCol` accepts the same options. Unknown tokens are rejected
  with an error. `align: right` in `.arkskin` does not affect `ListView` cells;
  use `ModifyCol` per column.
- An `Edit` emits `on.change` on **every keystroke**, so a color editor can
  repaint the panel while you type. `panel.SetBackground(a, b)` and
  `ctrl.SetBackground(a, b)` change the background at runtime without reloading
  the skin; a single color leaves a flat fill. See [`PANELS.md`](PANELS.md).

## Files: `FileCopy`, `FileMove`, `FileWrite`, `FileAppend`

- `FileCopy(Source, Dest [, Overwrite])` and `FileMove(...)` have the AHK v2
  signature. `Source` accepts wildcards (`C:\data\*.txt`). `Dest` can be an
  existing folder (or one ending in `\`), a full path, or a pattern with `*`
  (`copy_*.bak`: the first `*` is the name without extension). Without
  `Overwrite = 1`, a destination that already exists is an error. The
  destination folder is **not** created: if it is missing, it is an error. It
  returns how many files it processed; if any fails, the error says how many and
  the first reason with the path (`destination folder C:\x does not exist`,
  `... already exists`).
- `FileAppend(Text, File)` is AHK v2. `FileWrite(Text, File)` is ARK's own: same
  argument order, but it replaces the content. If `Text` looks like a path with
  an existing folder and `File` is a bare name without extension, ARK assumes
  the arguments are reversed and fails instead of creating a file named after
  the content.
- `XlsxWrite(Rows, File [, Sheet])` (ARK's own) writes a single-sheet Excel
  `.xlsx` workbook without needing Excel. `Rows` is an Array of Arrays; a number
  goes as a number and the rest as text (so a phone number or a code does not
  lose digits, pass them as text: `x . ""`).
  `Sheet` is `Sheet1` if omitted. It replaces the file if it exists.
- `ComObject(Class)`, `ComObjActive(Class)`, and `ComObjGet(Name)` handle Excel,
  Word, ADO, etc. as in AHK v2: create a new one, take the one already open, or
  open it by name (`"winmgmts:"`). They accept methods, properties, indexes
  (`workbook.Worksheets[1]`, `sheet.Range["A1"]`), omitted arguments
  (`Open(path, , true)`), and `for sheet in workbook.Worksheets`. A COM error is
  an `OSError` with the program's text. If the program is busy, it retries for
  up to 10 seconds. There are still no events (`ComObjConnect`) or arrays
  (`Range("A1:B9").Value`: read cell by cell).

  ```ahk
  xl := ComObject("Excel.Application")
  workbook := xl.Workbooks.Open(A_ScriptDir . "\template.xlsx")
  workbook.ActiveSheet.Cells(5, 2).Value := 1234.5
  workbook.SaveAs(A_ScriptDir . "\output.xlsx", 51)
  xl.Visible := true
  ```

## Controls of other programs: `UIA`

`UIA` handles the fields, buttons, and lists of another program by name and type,
without coordinates. It uses the names from Descolada's UIA-v2 library, in its
most common part; you do not need to include anything. The **Window Inspector**
(`tools/inspector/inspector.ark`) shows the name of each control. Step-by-step
guide, with tips and functions to copy: `UIA.md`.

```ahk
f := UIA.ElementFromHandle("Members")
f.FindElement({Type:"Edit", Name:"txtName"}).Value := "Alex Parker"
f.FindElement({Type:"ComboBox", Name:"CBOTYPE"}).Value := "Fee"
f.FindElement({Type:"Button", Name:"Save"}).Click()
if WinWait("Notice", 3000)
    UIA.ElementFromHandle("Notice").FindElement({Type:"Button"}).Click()
```

- **Getting started:** `UIA.ElementFromHandle(Window)`, `GetRootElement()`,
  `GetFocusedElement()`, `ElementFromPoint([x, y])` (with no data, the mouse).
- **Finding:** `FindElement(c)` (if not found, `TargetError`), `ElementExist(c)`
  (if not found, 0), `FindElements(c)`, `WaitElement(c [, ms])`,
  `WaitElementNotExist(c [, ms])`. The last two return 0 if time expires; without
  `ms` they wait forever.
- **Condition:** `{Type:, Name:, AutomationId:, ClassName:}` are all at once;
  `[{...}, {...}]`, any; `not:{...}`, none. `mm:` is the match mode (1 starts
  with, 2 contains, 3 exact, `"RegEx"`), `cs:0` ignores case, `index:` picks
  which one (negative: from the end), and `scope:2` looks only at children.
- **Methods:** `Click()` uses the control's action, without moving the mouse;
  `Click("left")` performs a real click in the center. `SetFocus()`,
  `Highlight([ms])`, `Dump()`, `DumpAll()`.
- **Properties:** `Value` (read and write), `Name`, `Type`, `TypeName`,
  `AutomationId`, `ClassName`, `IsEnabled`, `IsPassword`, `IsOffscreen`,
  `HasKeyboardFocus`, `ToggleState` (0, 1, or 2), `Exists`, `Location`
  (`x y w h`), `BoundingRectangle` (`l t r b`), `WinId`, `Parent`, `Children`.

If the other program runs as administrator, the script must too. Change
notifications, cache, paths, and `UIA_Browser` are not included.

## Checking without running: `--check`

`ark --check script.ark` parses and also checks that every `Name(...)` call
resolves to a script function, a class, a builtin, or a variable (which can hold
an arrow function). If not, it exits with code 1 and names the function where the
call is:

```text
ark: error: Fill40: call to unknown function `Load40`
```

`--strict` / `--strict-error` add warnings for unassigned variables and unknown
`A_*`; `ArkUI` counts as a known name.

## Running and compiling

```powershell
cargo run --bin ark -- examples\arkui_demo.ark
cargo run --bin ark -- --check examples\arkui_demo.ark
cargo run --bin ark -- --compile examples\arkui_demo.ark --out ArkUiDemo.exe
```

When compiling, `ark.exe` validates and embeds the `.arkui` alongside the script.
The resulting `.exe` does not need the `.arkui` file at runtime.

## Standalone visual designer

The designer is a separate executable; it does not replace or modify the runtime's
normal GUI. To open or create a document:

```powershell
cargo run --bin arkui-designer -- examples\arkui_demo.arkui
```

The designer window is split into **three columns**: the palette and layout tree
on the left, the canvas in the center, and properties on the right. The three
areas are docked and rearrange when the window is resized; the canvas is its own
child window, so it clips the design to its area and does not invade the
columns. The canvas shows a configurable grid (10 px initially), container
outlines, and the controls in the layout computed with the current dimensions of
the target window. It scrolls with the `<` `>` `^` `v` buttons, with `Center`, or
by **dragging from the background**, so a design larger than the screen is never
cut off. `File > New` creates a blank document; the `.arkui file` field lets you
choose the file and `Save` saves the document. The window fields edit the
initial and minimum size; `Grid step` changes the design grid.

The palette adds any of the controls available in the backend (including `Text`
and `ListView`), grids, and stacks, and the **Add floating panel** button creates
a `panel` block. There is no separate `Card` control, since any container can get
that look with its `Class` property. The tree shows panels as roots: when you
select a panel (or a control inside it), **the canvas switches to showing only
its layout**, without the background window, and the properties panel edits
`Class`, `Width`, `Height`, `Align`, spacing, size, position, offset, radius,
`Dismiss`, `Visible at start`, `Follow window`, and `On close`. `File > Load
skin...` loads an `.arkskin` to show those classes on the canvas and in the
preview. Saving a document with panels writes the `arkui 3` header. Controls are
not dragged or resized individually: containers reflow automatically when the
window is resized, even when maximizing the preview. The designer validates and
saves the document, and can open a preview.

The palette is intentionally limited to controls already supported by the
backend. Container styles use the properties `.arkskin` already supports;
visual features and events the backend does not support yet are out of this
iteration.
