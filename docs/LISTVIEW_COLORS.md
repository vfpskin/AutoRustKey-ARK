# `ListView` colors — an AutoRustKey extension

> **This does NOT exist in AutoHotkey v2.** AHK v2 does not let you color cells,
> rows or columns of a `ListView` (you have to use `+Background`, custom-draw
> with low-level `LV_*`, or third-party libraries).
> AutoRustKey provides it **natively** because the GUI is drawn entirely with
> GDI+ (`crates/ark-gui`), not with Windows common controls. It is a **runtime
> extension**, not a syntax change: it is used with normal method/function calls,
> so `.ark` still shares exactly the same parser as `.ahk`.
>
> Guided example: `examples/demos/3_manual.ark`.

## 1. Object-oriented API

All indices are **1-based**. `lv` is the object returned by
`g.Add("ListView", "...", "Col1|Col2|Col3")`.

| Method | What it does | Returns |
|---|---|---|
| `lv.SetCellColor(rows, columns, background, text)` | Color of one cell, two, or a set | Number of affected cells |
| `lv.SetRowColor(rows, background, text)` | Color of whole rows | Number of rows |
| `lv.SetColumnColor(columns, background, text)` | Color of whole columns (**including the header**) | Number of columns |
| `lv.ColorIf(col, op, value, background, text, scope)` | Color **conditional on the value** of a column | Number of matching rows |
| `lv.ColorByValue(...)` | Alias of `ColorIf` | Same |
| `lv.GetCellColor(row, col)` | **Effective** color after resolving priority | `"#BACKGROUND\|#TEXT"` |
| `lv.ClearColor(target)` / `lv.ClearColors(target)` | Clears one layer or all | `1` |

- `background` and `text` are independent: `""` in one leaves that part
  inherited.
- To **remove** a color: `""`, `Default`, `None`, `Clear`, `-`, `transparent`
  in both arguments, or `lv.SetCellColor(f, c, "Clear", "Clear")`.
- `target` of `ClearColor`: `"cells"` / `"celdas"`, `"rows"` / `"filas"`,
  `"columns"` / `"columnas"`, or `""` / `"All"` for **everything**. Any unknown
  value is treated as "everything".

### Row / column selectors

`rows` and `columns` accept a number, an `Array` of numbers or a string:

| Selector | Meaning |
|---|---|
| `2` | Index 2 only |
| `"1,3"` | Indices 1 and 3 |
| `"2-4"` | Indices 2, 3 and 4 |
| `"1,3,5-7"` | Combined |
| `0`, `"0"`, `"*"`, `"All"`, `""` | **All** existing indices |
| `[1, 3]` (Array) | Flattened to `"1,3"` |

Out-of-range indices are discarded; duplicates are deduplicated.

### Conditional color

```ahk
; Paint the whole ROW for anyone with Stock < 20
n := lv.ColorIf(2, "<", 20, "#FFCCCC", "#990000", "Row")

; Paint only the CELL in column 3 that contains "error"
n := lv.ColorByValue(3, "contains", "error", "#FF0000", "White", "Cell")

; If at least one row matches, paint the whole COLUMN
n := lv.ColorIf(2, ">=", 50, "#CCFFCC", "", "Column")
```

`scope` (6th argument): `"Row"` / `"fila"` (default), `"Cell"` / `"celda"`,
`"Column"` / `"Columnas"`. Operators: `=`, `==`, `eq`, `!=`, `<>`, `ne`,
`contains`, `has`, `>`, `gt`, `>=`, `ge`, `<`, `lt`, `<=`, `le`.
If both sides parse as numbers, the comparison is **numeric**; otherwise it is
**case-insensitive text**. An unknown operator is treated as equality.

## 2. Classic aliases (`LV_*`)

They act on the **last `ListView` created or used**, like the rest of `LV_*`.
Useful for AHK v1-style code / to avoid keeping the reference:

| Alias | Equivalent to |
|---|---|
| `LV_SetCellColor(f, c, background, text)` | `lv.SetCellColor` |
| `LV_SetRowColor(f, background, text)` | `lv.SetRowColor` |
| `LV_SetColumnColor(c, background, text)` | `lv.SetColumnColor` |
| `LV_ClearColor(target)` / `LV_ClearColors(target)` | `lv.ClearColor` |
| `LV_ColorIf(col, op, value, background, text, scope)` | `lv.ColorIf` |
| `LV_ColorByValue(...)` | `lv.ColorByValue` |
| `LV_GetCellColor(f, c)` | `lv.GetCellColor` |

## 3. Colors when adding / modifying rows

The `Back` and `Text` tokens travel in the option string of `Add`, `Insert` and
`Modify`, without adding new arguments to the AHK v2 API:

```ahk
lv.Add("Back#CCFFCC TextRed", "New kit", "7", "new")
lv.Insert(1, "Back:#FFFF88", "First", "1", "ok")
lv.Modify(2, "Back#FFE0E0 c990000", "Bob", "20", "error")
lv.Modify(2, "Clear", "Bob", "20", "ok")   ; clears the row color
```

Accepted keys (with `:`/`=` or attached): `Back`, `Background`, `Bg`,
`Text`, `Fore`, `Fg`, `Color`, `Colour`, `c`, `Clear`, `Default`.
`Select`, `Checked`, `Focus`, `Vis` still work: the `c` prefix is only treated
as a color if what follows **really parses as a color**, so it is not confused
with `Checked` / `Center`.

## 4. Color formats

| Form | Example |
|---|---|
| Short / long hex | `#abc`, `#FFCCCC`, `FFCCCC` |
| Prefixes | `0xFFCCCC`, `cFFCCCC` |
| Functional | `rgb(255, 204, 204)`, `rgba(255, 0, 0, 128)` |
| Names | `Red`, `Blue`, `White`, `LightYellow`, `LightGreen`, `LightBlue`, `LightGray`, `Gray`, `Silver`, `Black`, `Green`, `Yellow`, `Maroon`, `Olive`, `Navy`, `Purple`, `Teal`, `Lime`, `Orange` |

**Hex is RGB**, not the BGR of `COLORREF` used by AHK in other functions.
`SetFont("cFF0000", ...)` and `ListView` colors share the same parser
(`ark_gui::parse_list_color`), so `c` keeps its usual meaning.

### 4.1 Symbolic colors (follow the theme)

Besides a literal color, any channel accepts a **semantic token**. It is not a
fixed value: the same `ok` is light green on a dark theme and dark green on a
light one, so it **stays readable after `LoadSkin`**.

| Token | Use |
|---|---|
| `ok` / `good` / `success` | Success text |
| `error` / `bad` / `danger` | Error text |
| `warn` / `warning` | Warning |
| `info` | Informational |
| `okbg` / `errorbg` / `warnbg` / `infobg` | Row/cell background for that state |
| `sel` / `selection` | Theme selection color |
| `accent`, `accentfg` | Accent and its text |
| `muted`, `bg`, `fg`, `panel`, `input`, `border` | Theme channels |

```ahk
lv.SetRowColor(0, "okbg")              ; every row, the "ok" background
lv.ColorIf(4, "=", "0", "errorbg", "error")   ; stock 0 → red, readable in both themes
lv.SetCellColor(3, 2, "", "warn")      ; text only, in amber
```

**Fixed colors are discarded when loading a skin; symbolic ones are not.** A
`#FFCCCC` was chosen looking at the previous theme; when switching from dark to
light it would clash, so `LoadSkin` clears it. An `okbg` is not: it resolves
against the new theme every time it is painted. Rule of thumb: if the color
means something, use the token; if it is one-off decoration, use hex.

`GetCellColor` returns the token as is (`"okbg|ok"`), not the resolved hex, so
the script can tell whether the color was symbolic.

## 5. Priority and painting

```
CELL  >  ROW  >  COLUMN  >  THEME / SELECTION / ALTERNATE BAND
```

Resolution is done **channel by channel**: a cell with only `text` inherits the
background of its row, and vice versa. `GetCellColor` returns the already
resolved result, in the format `"#BACKGROUND|#TEXT"` (empty side = inherits from
the theme).

During painting: the column color also tints its **header**; the row color is
applied to the whole row before the cells; the cell color is applied on top. If
a row with a custom background is selected, an accent bar is kept so the
selection remains visible.

**Colors follow structure**: when inserting or deleting rows, and when inserting
or deleting columns, the color arrays shift so they do not stay associated with
the wrong row/column (`sync_list_colors()` and tests
`listview_colors_follow_structural_changes`).

## 6. Honest limitations

- It is an **extension**: a script that uses these methods **will not work in
  AutoHotkey v2**. It is not part of the compatibility target.
- `GetCellColor` returns the effective color; there is no separate getter per
  layer. To know which layer applied a color, clear by layers with
  `ClearColor("cells")` / `("rows")` / `("columns")`.
- **Fixed** colors are not saved in `.arkskin` skins: they are control state, and
  that is why `LoadSkin` discards them (see §4.1). **Symbolic** colors do survive,
  because they resolve against the theme on every paint.
