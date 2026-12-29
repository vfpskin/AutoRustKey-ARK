# Visual designer for MsgBox

Standalone application:

```text
arkmsgbox-designer.exe
```

It installs in the AutoRustKey folder and appears in the Start menu as
**MsgBox Designer**.

## What it is for

It lets you design an ARK `MsgBox` without writing the options by hand and see the
actual result before using it:

- Title.
- Multiline message.
- Icon: information, warning, error, question or success.
- Buttons: OK, OKCancel, YesNo, YesNoCancel, RetryCancel or
  AbortRetryIgnore.
- Default button (`DefaultN`).
- Timeout (`T<seconds>`).
- Window theme.
- `.arkskin` skin loaded from a file.
- Real preview.
- Generated code ready to copy.
- **Test** button, which opens the real MsgBox.
- **Reset** button.
- **Copy code** button.

## Recommended flow

1. Open **MsgBox Designer**.
2. Write the title and the message.
3. Choose icon and buttons.
4. Adjust default button and timeout.
5. Load a skin if you want to check how it looks with the application.
6. Click **Test** to see the real dialog.
7. Click **Copy code** and paste it into the `.ark`.

The generated code has this form:

```ahk
r := MsgBox("3 records were modified without saving.`nDo you want to save before exiting?", "Save changes?", "YesNoCancel Icon? Default2")
```

## Preview

The preview is drawn by the same code as the real `MsgBox`.

## Limitations

The designer does not replace the runtime and does not create Windows TaskDialog
windows: it generates exactly the options that ARK's `MsgBox` understands.

- It does not generate MagicBox's `TaskDialog`, `MessageBoxIndirect` or
  `WTSSendMessage` types: ARK has a single own, skinable `MsgBox`.
- The skin is applied to the dialog and the window; it is not saved inside the `.ark`.
- On timeout (`T`), `MsgBox` returns `Timeout`, as in AutoHotkey v2.

## Relationship with MagicBox

MagicBox is a much broader generator of Windows message boxes. This
designer is the bounded equivalent of what ARK can execute natively:
`MsgBox` with icons, buttons, default and timeout, using ARK's theme/skin.
