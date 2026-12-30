# AutoRustKey (ARK)

ARK is an independent project, not affiliated with AutoHotkey. It is an
interpreter written in Rust for scripts with AutoHotkey v2 syntax. It runs on
Windows 7 and later, on x64 and x86, and uses no external Rust crates.

![A window made with an ARK script](docs/images/showcase.png)

## Download

The installers are in [Releases](../../releases/latest). They need no
administrator rights and nothing else installed.

| Your Windows | Installer |
|---|---|
| 64 bits | `AutoRustKey-<version>-x64-Setup.exe` |
| 32 bits | `AutoRustKey-<version>-x86-Setup.exe` |

They are not signed, so Windows may warn before running them; each release lists
the SHA-256 of its files.

## What ARK adds

- `.arkui` documents for window structure and `.arkskin` files for appearance,
  drawn with GDI+.
- Three visual designers: `arkui-designer`, `arkskin-designer` and
  `arkmsgbox-designer`.
- Built-in SQLite access (`sqlite3.dll`, included in the installer).
- `UIA`: find and control fields, lists and buttons of other programs by name.
- Ark2Exe: `ark2exe.exe` or `ark.exe --compile` builds a standalone `.exe`.
- Styled popups, internal panels, menus, anchors and custom `ListView` colors.

![Ark2Exe](docs/images/ark2exe.png)

## Example

```ahk
^!h:: {
    MsgBox "Hello from ARK", "ARK"
}
```

A window that searches an SQLite database as you type, in three small files:
[`examples/customers`](examples/customers). Download them to the same folder and
run `customers.ark`.

![The customers example](docs/images/customers.png)

The original Window Spy of AutoHotkey v2, unmodified, moves from its classic
window to an `.arkui` one while it runs, with dark and light themes (demo 4):

![Window Spy: the classic window and the new one, dark and light](docs/images/windowspy.png)

A desktop in one window, with landscapes, a dock, widgets and apps (demo 2):

![The desktop demo](docs/images/desktop.png)

## Run and check

```powershell
ark.exe script.ark
ark.exe --check script.ark   # parse, list hotkeys/hotstrings and check calls
```

`ark.exe` runs `.ark` and `.ahk` scripts. `--check` validates a script without running it.

## Build and test

ARK builds on Windows with Cargo. The workspace targets x64 and x86.

```powershell
cargo build
cargo test --workspace
```

`installer\build_installer.ps1` builds the installers with the static CRT
configured in `.cargo\config.toml`:

```powershell
powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1
powershell -ExecutionPolicy Bypass -File installer\build_installer.ps1 -Arch x64
```

The script builds the Tier 3 targets `x86_64-win7-windows-msvc` and
`i686-win7-windows-msvc` by default, so it needs `nightly` with `rust-src`
(`rustup toolchain install nightly --component rust-src`) and Inno Setup 6
(`ISCC.exe`; pass `-Iscc <path>` or use Inno Setup 5). Other switches:
`-SkipBuild`, `-StageOnly`, `-NoBump`, `-TargetVersion <version>`. A complete
build of both architectures increments the patch version through
`tools\bump_version.ps1`; `-NoBump` avoids it, and `-SkipBuild`/`-StageOnly`
never bump. Output goes to `dist\AutoRustKey-<version>-<arch>-Setup.exe`.

## Crates

| Crate | Role |
|---|---|
| `ark-win` | Raw Win32 FFI: hooks, input, dialogs, GDI+, COM, UIA, printing, sound. |
| `ark-hotkey` | Low-level keyboard hook, hotkey table, hotstrings and input injection. |
| `ark-script` | Lexer, parser, preprocessor and checks for AutoHotkey v2 syntax. |
| `ark-runtime` | Interpreter and built-in functions. |
| `ark-gui` | Skinnable GUI, controls and popups drawn with GDI+. |
| `ark-ui` | `.arkui` documents, layout engine and the three visual designers. |
| `ark-db` | SQLite3 FFI wrapper; loads `sqlite3.dll` at runtime. |
| `ark-compile` | Standalone compiler support: embeds script, UI and files in an exe. |
| `ark-cli` | `ark.exe`: launcher, `--check`, `--compat`, `--compile`, `--test`. |

## Manuals

| Manual | Contents |
|---|---|
| [`docs/AHK_V2_COMPATIBILITY.md`](docs/AHK_V2_COMPATIBILITY.md) | Generated compatibility report (`ark --compat`). |
| [`docs/ANCHORS.md`](docs/ANCHORS.md) | Anchors: controls that adapt to window resizing. |
| [`docs/ARK2EXE.md`](docs/ARK2EXE.md) | Ark2Exe GUI and command line. |
| [`docs/ARKUI.md`](docs/ARKUI.md) | `.arkui` format and layout reference. |
| [`docs/LISTVIEW_COLORS.md`](docs/LISTVIEW_COLORS.md) | `ListView` cell, row and column colors. |
| [`docs/MANUAL_ARKUI_DESIGNER.md`](docs/MANUAL_ARKUI_DESIGNER.md) | Manual for `arkui-designer`. |
| [`docs/MANUAL_ARK_ARKUI_ARKSKIN.md`](docs/MANUAL_ARK_ARKUI_ARKSKIN.md) | How `.ark`, `.arkui` and `.arkskin` work together. |
| [`docs/MANUAL_MSGBOX_DESIGNER.md`](docs/MANUAL_MSGBOX_DESIGNER.md) | Manual for `arkmsgbox-designer`. |
| [`docs/MANUAL_SKIN_DESIGNER.md`](docs/MANUAL_SKIN_DESIGNER.md) | Manual for `arkskin-designer`. |
| [`docs/MENUS.md`](docs/MENUS.md) | Menus, menu bars and system tray. |
| [`docs/PANELS.md`](docs/PANELS.md) | Internal panels (secondary windows inside the GUI). |
| [`docs/POPUPS.md`](docs/POPUPS.md) | Styled `MsgBox`, `ToolTip`, `TrayTip` and `SplashScreen`. |
| [`docs/SKINS.md`](docs/SKINS.md) | `.arkskin` skin format and reference. |
| [`docs/SQLITE.md`](docs/SQLITE.md) | Embedded SQLite database. |
| [`docs/UIA.md`](docs/UIA.md) | `UIA` guide: control other programs without coordinates. |

## Demos

| Demo | What it shows |
|---|---|
| `examples/demos/1_showcase.ark` | Seven-page showcase with three themes, effects, PDF report and notices. |
| `examples/demos/2_desktop.ark` | A desktop in one window: landscapes, dock, widgets and apps. |
| `examples/demos/3_manual.ark` | The manuals live: one panel per subject and a strip showing the last line run. |
| `examples/demos/4_windowspy.ark` | The original Window Spy of AutoHotkey v2 moves to a modern window while it runs. |

```powershell
ark.exe examples\demos\1_showcase.ark
ark.exe examples\demos\2_desktop.ark
ark.exe examples\demos\3_manual.ark
ark.exe examples\demos\4_windowspy.ark
```

## Compatibility

`docs/AHK_V2_COMPATIBILITY.md`, generated by `ark --compat`, reports 376 of 376
functions, 132 of 132 `A_*` variables, 146 of 146 methods, 19 of 19 directives
and 72 of 72 syntax constructs implemented (100 % each), with 7 known behaviour
differences. `.arkui` windows are drawn with GDI+, so their controls are not
Win32 windows; `Gui()` uses native Windows controls, like AutoHotkey v2. Object
properties are not counted yet.

## Licence

MIT. See [`LICENSE`](LICENSE). The exception is demo 4 (`examples/demos/4_windowspy*`),
which includes the Window Spy of AutoHotkey and is under the GNU GPL v2: see
[`4_windowspy_LICENSE.txt`](examples/demos/4_windowspy_LICENSE.txt).
