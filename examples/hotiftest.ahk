; #HotIf smoke test: Ctrl+Alt+B types `in-window` only while the scratch
; window ("ark type test") is active.
#HotIf WinActive("ark type test")
^!b::Send "in-window"

; Back to unconditional definitions.
#HotIf
^!b::Send "outside"
