; Suspend smoke test: Ctrl+Alt+F1 silences every hotkey, so a later
; Ctrl+Alt+F2 types nothing.
^!F1::Suspend()

^!F2::Send "still-running"
