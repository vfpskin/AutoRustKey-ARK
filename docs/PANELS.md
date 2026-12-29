# Internal panels (secondary windows inside the GUI)

A **panel** is a secondary window that lives **inside** the main window: it
opens, you interact with it and it closes, but it never leaves the GUI or
appears in the taskbar. It is what you need for a search box, a calendar, a
drop-down, a filter box or a quick form.

```ahk
panel := g.Panel("x44 y176 w430 h330 Radius=14 Dismiss")
panel.Add("Edit", "x16 y42 w398 h34 vQuery", "")
panel.Add("ListBox", "x16 y86 w398 h200", "")
panel.Hide()

panel.Show()      ; open
panel.Hide()      ; close
panel.Toggle()    ; toggle
panel.Move(50, 60, 300, 220)
panel.Center()    ; center in the current content area
panel.Destroy()   ; delete the panel and its controls
panel.OnEvent("Close", SearchClosed)
```

## Two ways to create them

| Form | Where it is defined | When to use it |
|---|---|---|
| **Declarative** (recommended) | `panel <id> { ... }` block in the `.arkui` (`arkui 3` header) | panels known at startup: dialogs, forms, summaries |
| Dynamic | `g.Panel("x… y… w… h…")` in the `.ark` | panels created at run time or in a loop |

A declarative panel **has no coordinates in the `.ark`**. The document
describes size, anchoring and controls; the runtime creates the panel when
loading the `.arkui` and the script only decides when to open it:

```text
panel new_book {
  width: 430
  height: 380
  position: center        ; center | top-left
  offset-x: 0             ; offset from the anchor
  offset-y: 0
  radius: 14
  dismiss: true
  visible: false          ; starts hidden
  follow-window: true     ; repositions itself on maximize/resize
  class: dialog           ; extra class for the .arkskin (in addition to `panel`)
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
    control button save {
      text: "Save"
      width: 112
      height: 34
      on.click: SaveBook
    }
  }
}
```

```ahk
newBookPanel := ArkUI.Panels["new_book"]   ; Panel object already created
newBookPanel.Show()                        ; centers here, on the GUI thread
ArkUI["title"].Value := ""
newBookPanel.Hide()
```

Details of the `panel` block:

- `position: center` resolves `X`/`Y` on the GUI thread when `Show()` is called,
  so it works with the window at its initial size, maximized or resized.
  `position: top-left` uses `offset-x`/`offset-y` as coordinates from the
  origin of the content area.
- `follow-window: true` repositions visible panels and re-lays out their
  controls when the window changes size.
- Panel controls use the same layout engine as the window: `grid`,
  `stack`, `width/height`, `align`, `class` and `on.*`. Do not write `x/y`.
- Ids must be unique throughout the document (window **and** panels).
- `class: dialog` is added to the `panel` class, so `window.panel` rules still
  apply, and `.dialog` does too.
- `.arkui` files with panels require a runtime that understands `arkui 3`;
  older versions give a header error instead of failing silently.

### Gradient background in a panel

The panel is painted with the class declared by `class:`, so a
`linear-gradient(a, b)` in its rule covers the **whole** panel, from edge to
edge:

```css
/* app.arkskin */
.panel_fire { background: linear-gradient(#22C1C3, #FDBB2D); border-color: #17a2a8; border-width: 1; radius: 18; shadow: 18; shadow-color: #33000000; shadow-offset: 6; }
```

```text
; app.arkui
panel fire {
  width: 440
  height: 300
  position: center
  radius: 18
  class: panel_fire
  ...
}
```

The gradient is **vertical**: the first color is at the top and the second at
the bottom. Only those two ends are used (intermediate steps of a CSS with
three or more colors are ignored). `radius`, `border-width` and `shadow` combine
with the gradient without any problem.

As the background goes from one end to the other, choose the text color thinking
about **both**: with light ends use dark text, and with dark ends use light text.
Three panels with gradients and three skins that change them live demonstrate
this.

### Change the gradient live: `panel.SetBackground`

The skin is not the only way. From the `.ark` you can repaint the panel whenever
you want, without reloading the skin or closing it:

```text
panel.SetBackground(topColor, bottomColor)   ; vertical gradient
panel.SetBackground(color)                   ; flat fill
```

```text
#ArkUI "app.arkui"

view := ArkUI.Panels["fire"]
view.Show()
view.SetBackground("#22C1C3", "#FDBB2D")      ; visible immediately
view.SetBackground("#8E2DE2")                 ; and now, flat
```

Details worth knowing:

- Accepts everything a skin accepts: `#RGB`, `#RRGGBB`, `#AARRGGBB`,
  `rgb()`, `rgba()`, `transparent` and names (`white`, `navy`, …). A
  misspelled color **is an error**, not a silent change.
- The gradient is vertical and two colors: the first is at the top.
- What you set in code wins over the skin until you reload it with
  `ArkUI.LoadSkin()`, which repaints with the `.arkskin` values.
- A single color really paints flat: it does not leave half the panel with the
  previous gradient.
- The same method exists on any control
  (`ArkUI["box"].SetBackground(a, b)`), not only on panels.

An editor lets you type the two colors and the panel changes with every
keystroke.

## Why a panel and not another `Gui()`

A panel **is not** a Windows window: it is a floating region drawn on top of the
content in the same window. Therefore:

| | Internal panel | Second `Gui()` |
|---|---|---|
| Thread and message loop | The same | Another |
| Skin and theme | Inherited live | You have to apply them by hand |
| Focus and keyboard | Shared (a single focus) | Separate windows |
| Event channel | The same `g.Wait()` | You have to pump both |
| Taskbar | Never appears | May appear |
| `Owner` / z-order | Not applicable | You have to manage it |
| Cost | None extra | New window + loop |

The practical consequence: **changing the skin repaints the open panel** without
reopening it, and `panel.OnEvent("Close", …)` arrives through the same
`g.Wait()` as the rest of the window.

### What a panel **cannot** do

A panel is not a real secondary window. If what you need is one, use a second
`Gui()` with its own `g2.Wait()`:

- **It cannot be moved**: there is no title bar or `WM_NCHITTEST`; its position
  is decided by the script with `p.Move(x, y)`.
- **It cannot be minimized, maximized or resized** with the mouse: the size is
  set by the script (`w`/`h`) or by the anchors of its controls.
- **It has no real z-order** relative to other system windows: it lives inside
  the parent window, so it is always above the content and below any other
  application.
- **It has no `HWND` of its own**: AutoHotkey's `WinExist`/`WinActivate`/`WinMove`
  do not see it, and it cannot be captured separately.
- **It has no message loop of its own**: if the script stays waiting in a
  `MsgBox` or in a long loop, the panel does not repaint.

With `Dismiss`, a click **outside** the panel closes it and that click **does
not reach** the control underneath (it is consumed). If you need "close and also
click", you have to send the click again or not use `Dismiss`.

## Create a dynamic panel from the script

The classic API is still available for panels not known when loading the
`.arkui`:

```ahk
p := g.Panel(options)
```

The coordinates are **relative to the window client area**. Options:

| Option | Effect |
|---|---|
| `x.. y.. w.. h..` | Position and size (default `320x200`). |
| `Radius=N` (`Redondeo=`, `Esquinas=`) | Corner radius; if omitted, it uses the skin's (`theme.border_radius + 4`). |
| `Dismiss` | Closes itself on a click outside, and **swallows that click**. |
| `Anchor=…` (`Anclaje=`) | Panel anchor relative to the window (see `docs/ANCHORS.md`). |
| `Hidden` | Starts hidden (same as calling `panel.Hide()` right after). |

## Controls inside the panel

```ahk
ctrl := panel.Add(type, options, text)
```

- `panel.Add` coordinates are **relative to the panel**, not to the window.
- The control is a normal `GuiCtrl`: `SetText`, `Value`, `Opt`, `Move`,
  `OnEvent`, `Focus`… work the same as outside.
- `Ctrl.Move(...)` and `Ctrl.Opt("x+10")` inside a panel speak in **panel**
  coordinates (the panel origin is added automatically).
- Layout state (`xm`, `ym`, `xp`, `yp`, `x+n`, `y+n`) is **per container**: a new
  panel has its own margins (20 px by default) and its own "previous control";
  it does not inherit the window's.
- You can also create controls the classic way by passing the panel as the 5th
  argument:

```ahk
guiadd("g", "Button", "x10 y10 w120 h30", "Accept", panel.__id)
```

## Methods and properties

| Method | Effect |
|---|---|
| `Add(type, options, text)` | Creates a control inside the panel. Returns a `GuiCtrl`. |
| `Show()` / `Hide()` | Shows or hides the panel **and its controls**. |
| `Toggle()` | Toggles. Returns the new state. |
| `Move(x?, y?, w?, h?)` | Moves/resizes the panel, dragging its controls. In one declared in `.arkui`, `w`/`h` re-run its layout. |
| `Center()` | Centers the panel in the current content area; keeps `W`/`H`. |
| `Destroy()` | Deletes the panel and all its controls. |
| `OnEvent(event, function)` | `Close` (closed by `Dismiss`), `Submit`… |
| `Submit()` | Runs the `Submit` of the panel's controls. |

| Property | Type |
|---|---|
| `X`, `Y`, `W`, `H` | number (relative to the window) |
| `Visible` | boolean |
| `Name` | the `panel` id in `.arkui` |
| `Dismiss` | boolean |

### Center on open

`panel.Center()` reads the **real** size of the content area on the GUI thread
(with `WinGetClientPos` you got the Win32 client, which includes the title bar
drawn by ARK). That is why it works the same with the window at its initial
size, maximized or resized, without the script having to know the window title
or recalculate coordinates. Call it just before `panel.Show()`:

```ahk
panel.Center()
panel.Show()
```

It only changes `X`/`Y`, drags the panel controls and updates those properties
on the object. If the panel is larger than the available area, it stays at
`(0, 0)`. It does not re-layout the panel if the window changes size while it is
open: for that there is `Anchor=…`.

## `Dismiss`: close when clicking outside

With `Dismiss`, a click **outside** the panel:

1. closes the panel,
2. **consumes** the click (the control underneath is not activated), and
3. fires the panel's `Close` event, with **its own id**.

```ahk
searchPanel := g.Panel("x44 y176 w430 h330 Radius=14 Dismiss")
searchPanel.OnEvent("Close", (ctrl, event) => status.SetText("Search closed"))
```

Without `Dismiss` the panel stays open until the script closes it
(`panel.Hide()` or a "Close" button of its own). That is what a calendar or a
modal form wants.

The consumed click matters: without that rule, closing the search panel by
clicking the background would also activate the button underneath.

## Drawing: clipping, shadow and z-order

- Panels are painted **above** the window controls, in creation order (the last
  one is on top).
- Each panel **clips to its children** (`GdipSetClipRect`): a control that goes
  outside the panel is cut at the edge instead of invading the rest of the
  window.
- Default style: card with the color `theme.panel`, border, rounded corners
  (`theme.border_radius + 4`) and a shadow somewhat larger than a button's.
- The skin can restyle it with its own selectors:

```css
window.panel { background: #1e1e2e; border-color: #45475a; shadow: 18; }
#p12 { radius: 20; }
```

## Mouse and keyboard input

- A visible panel is **opaque** to the mouse: controls underneath (even if they
  are in the window) **do not** receive the click.
- Hiding a panel clears `hover`, `pressed` and the focus of its children: an
  invisible control cannot keep the text cursor.
- A single-line `Edit` fires `Submit` when **Enter** is pressed, but focus **does
  not** move automatically. The handler receives the source control and can
  decide where to jump; that allows non-linear paths. Auto-advance is an
  explicit per-control option: `GuiSetEnterNext(id, control, true)` or
  `Opt("EnterNext")`. Without that option, typing, pressing Enter and choosing a
  result with the handler is still the usual search flow. `ComboBox.Choose(n)`
  changes the selection in code but does not emit `on.change`.

## Anchors

`apply_anchors` resolves in three passes:

1. panels anchor to the **window**,
2. the controls of each panel anchor to the **panel**, and
3. the remaining controls anchor to the window.

That way a panel with `Anchor=rb` sticks to the bottom-right corner when the
window grows, and its children keep their spacing **from the panel** (they do
not move twice). See `docs/ANCHORS.md`.

## Complete example

A member list with two panels:

- **Search** (`Radius=14 Dismiss`): `Edit` + `ListBox` that filters with `InStr`,
  closes when choosing a result or clicking outside.
- **Calendar** (no `Dismiss`): month navigation, 42 day buttons, "Today" and
  "Close". The panel inherits the skin live: the example changes skin with the
  calendar open.

## Performance notes

- Opening a panel is just a `Show()`: it creates no windows or threads.
- Every call **that returns a value** (`LB.Add`, `LV.GetText`, `Ctrl.Text`…) is
  a round trip to the GUI thread. In a loaded window (~70 controls with shadows)
  each trip can cost a full repaint (~120 ms in a `debug` build), so it is
  better to **fill lists in one go** by passing an `Array` instead of calling
  `Add` in a loop:

```ahk
rows := []
while (i <= total) {
    rows.Push(data[i])
    i += 1
}
list.Add(rows)          ; a single call
```

- Painting a visible panel costs the same as painting any card: it has no loop
  or timer of its own.
