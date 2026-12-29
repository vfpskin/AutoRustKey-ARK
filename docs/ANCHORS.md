# Anchors (`Anchor`) — controls that resize with the panel

Anchors are an **AutoRustKey extension** (AutoHotkey v2 has none). They apply to
controls added at runtime to panels created from the script with
`ArkUI.Panel(...)`, inside a window declared in `.arkui`.

For windows declared in `.arkui`, prefer the grid/stack layout: controls and
containers resize through the layout, without anchors. See
[`ARKUI.md`](ARKUI.md).

## Controls of a script-created panel

```ahk
; In a script with #ArkUI "app.arkui"
p := ArkUI.Panel("x10 y10 w200 h100")
c := p.Add("Text", "x1 y1 w50 h20 Anchor=ltrb", "a")
```

A control inside a panel anchors to the **panel** size, not to the window. The
panel itself follows the window if its options include `Anchor=...` (relative
to the window).

The `Anchor` option is parsed for `p.Add` options. A panel control also
supports:

```ahk
c.Anchor          ; normalized text: "ltrb", "lr", "none"…
c.Anchor := "lr"  ; changes it live; the current box becomes the reference
c.SetAnchor("lr") ; same, as a method
c.Opt("Anchor=ltrb Stretch")   ; option form, applied live
```

`Stretch` applies to a `ListView`: with `Stretch` (or `lv.Stretch := true`),
explicit column widths rescale proportionally to fill the control. Without it,
or if any column is left at `0` (automatic), the columns are not touched.

## Letters and combinations

| Letter | Edge | Effect |
|---|---|---|
| `l` | left | the control keeps its `x` |
| `t` | top | the control keeps its `y` |
| `r` | right | the right edge follows the panel |
| `b` | bottom | the bottom edge follows the panel |

| Anchor | Horizontal | Vertical |
|---|---|---|
| `lt` (default) | fixed position and width | fixed position and height |
| `lr` | **stretches** in width | fixed position and height |
| `r` | moves with the right edge | fixed position and height |
| `tb` | fixed position and width | **stretches** in height |
| `lrb` | **stretches** in width | sticks to the bottom edge |
| `ltrb` | **stretches** in width | **stretches** in height |
| `all` | same as `ltrb` | same as `ltrb` |
| `none` | does not move | does not move |

Accepted forms (case-insensitive): `ltrb`, `lr`, `tb`, `r`, `all`, `none`,
`left`, `right`, `top`, `bottom`, `left,top,right,bottom`, `left right`,
`l|t|r|b`. Separators: `,` `|` `+` `;` and spaces.

**Golden rule: if an axis has no anchor, the control does not move on that
axis.** `Anchor=lr` means "stretch horizontally and do not touch the vertical
axis"; there is no proportional offset in any case (`none` behaves like `lt`,
but is reported as `"none"`).

## Engine rules (for anyone changing the code)

1. When a control is added to a panel, its box (`base`) and the panel size at
   that moment (`base_cw`/`base_ch`) are saved. A panel saves the client size
   when it is created.
2. On `WM_SIZE` (`ark-gui`: `GuiWindow::on_size` → `apply_anchors`), panels are
   laid out against the window first. Then each control recalculates from its
   own `base` and the panel delta: `x = base_x + dw`, `w = base_w + dw`…
   Computing from `base` and not from the previous box means there is no drift
   from rounding.
3. If an axis has no anchor (`l`/`r` horizontally, `t`/`b` vertically), that
   axis is not touched: it neither moves nor stretches. Only `r` (without `l`)
   moves, and only `l`+`r` stretches.
4. `ctrl.Move(...)`, `ctrl.Opt("w…")` and `panel.Move(...)` capture the base
   again: from then on the anchor grows from the new geometry.
5. Widths and heights are clamped to a **1 px** minimum.
6. Layout happens on the GUI thread, without going back and forth to the
   script, so there is no flicker or events.

## Minimum window size

Anchors solve **growing**; the opposite problem is **shrinking**. The minimum
is the client area the user can drag the window down to:

- In `.arkui`, set it in the `window { ... }` block:

  ```text
  window {
    min-width: 300
    min-height: 200
  }
  ```

- At runtime on the `.arkui` window: `ArkUI.SetMinSize(300, 200)` (0 leaves
  that axis free).
- In a native `Gui()`: use the AHK v2 window option
  `Gui("+Resize +MinSize860x640", "Title")`, then show it with
  `g.Show("w1000 h760")`. `Gui("w800 h600")` and `Gui("NativeTitleBar ...")`
  give `Invalid option.`; `Gui()` has the native Windows title bar.

## Limitations

- Anchors themselves provide no flow layout or percentage sizes; use `.arkui`
  grid/stack layout for windows.
- There is no proportional offset: the engine only sticks, stretches or leaves
  a control still. To move a control "halfway", use `ctrl.Move` from the script.
- Anchors do not affect a control's inner content beyond what the control
  already does (`ListView` columns need `Stretch`).
- Each control is independent: changing an `Anchor` does not rearrange the
  others, and incompatible boxes can overlap.
