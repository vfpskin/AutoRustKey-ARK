; Control-flow smoke test: Ctrl+Alt+B should type `threewwll`.
^!b::
{
    n := 3
    if n > 5 {
        Send "big"
    } else if n == 3 {
        Send "three"
    } else {
        Send "small"
    }

    i := 0
    while i < 2 {
        i := i + 1
        Send "w"
    }

    loop 2
        Send "l"
}
