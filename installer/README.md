# AutoRustKey

Script interpreter with AutoHotkey v2 syntax, for Windows 7 or later.

## Demos

**AutoRustKey → Showcase** in the Start menu, or double click
`Examples\1_showcase.ark` if `.ark` files are associated. It shows in a single
window what ARK adds to AutoHotkey v2: seven pages, three themes, effects,
PDF report and notices.

**AutoRustKey → Desktop** (`Examples\2_desktop.ark`): a complete desktop in one
window, with backgrounds drawn by the script, dock, widgets and applications.

**AutoRustKey → Manual** (`Examples\3_manual.ark`): the manuals running, one theme per
page; at the bottom the line of code that has just run is always visible.

| File | What it has |
|---|---|
| `1_showcase.ark` | The logic |
| `1_showcase.arkui` | The structure of the window |
| `showcase-light/night/aurora.arkskin` | The look of each theme |
| `2_desktop.ark/.arkui/.arkskin` | The desktop |
| `3_manual.ark/.arkui`, `3_manual-light/dark.arkskin` | The manuals |

## Usage

| Command | What for |
|---|---|
| `ark.exe script.ark` | Run a script (also `.ahk`) |
| `ark.exe --console script.ark` | Run it showing errors |
| `ark.exe --check script.ark` | Check it without running it |

The documentation is in the `docs` folder.
