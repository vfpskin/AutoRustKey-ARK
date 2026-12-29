# generar_paleta_skins.ps1 - S81-04: cada skin de fabrica define sus 9 clases
# semanticas (primary .. link), derivadas de su propio acento y fondo.
#
# Uso:  .\tools\generar_paleta_skins.ps1 [-Path examples\demos\x.arkskin ...]
# Sin -Path recorre examples\*.arkskin y examples\demos\*.arkskin.
#
# Idempotente: reescribe el bloque entre los marcadores. Una clase que la skin ya
# define a mano sin tipo (.primary, fuera del bloque) no se genera. Un button.primary
# a mano sigue mandando en los botones; la .primary generada cubre los demas controles.
# Acento: .primary > accent-color > primer button.<clase> > button:hover border-color.
param([string[]]$Path)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if (-not $Path) {
    $Path = @(Get-ChildItem "$root\examples\*.arkskin") + @(Get-ChildItem "$root\examples\demos\*.arkskin") | ForEach-Object { $_.FullName }
}

$BEGIN = '/* --- paleta semantica propia (S81-04), generada por tools/generar_paleta_skins.ps1 --- */'
$END   = '/* --- fin paleta semantica --- */'
$BEGIN_EN = '/* --- own semantic palette (S81-04), made by tools/generar_paleta_skins.ps1 --- */'
$END_EN   = '/* --- end semantic palette --- */'

function Hex2Rgb([string]$h) {
    $h = $h.TrimStart('#')
    if ($h.Length -eq 3) { $h = -join ($h.ToCharArray() | ForEach-Object { "$_$_" }) }
    if ($h.Length -eq 8) { $h = $h.Substring(2) }
    ,@([Convert]::ToInt32($h.Substring(0,2),16), [Convert]::ToInt32($h.Substring(2,2),16), [Convert]::ToInt32($h.Substring(4,2),16))
}
function Rgb2Hex($c) { '#{0:X2}{1:X2}{2:X2}' -f [int]$c[0], [int]$c[1], [int]$c[2] }

function Rgb2Hsl($c) {
    $r = $c[0]/255.0; $g = $c[1]/255.0; $b = $c[2]/255.0
    $max = [Math]::Max($r,[Math]::Max($g,$b)); $min = [Math]::Min($r,[Math]::Min($g,$b))
    $l = ($max+$min)/2; $d = $max-$min
    if ($d -eq 0) { return ,@(0.0, 0.0, $l) }
    $s = if ($l -gt 0.5) { $d/(2-$max-$min) } else { $d/($max+$min) }
    if ($max -eq $r) { $h = (($g-$b)/$d) % 6 } elseif ($max -eq $g) { $h = ($b-$r)/$d + 2 } else { $h = ($r-$g)/$d + 4 }
    $h = $h*60; if ($h -lt 0) { $h += 360 }
    ,@($h, $s, $l)
}
function Hsl2Rgb([double]$h, [double]$s, [double]$l) {
    # 1.0/0.0, no 1/0: con enteros PowerShell elige Min(Int32,Int32) y trunca.
    $l = [Math]::Min(1.0,[Math]::Max(0.0,$l)); $s = [Math]::Min(1.0,[Math]::Max(0.0,$s)); $h = (($h % 360) + 360) % 360
    $c = (1 - [Math]::Abs(2*$l-1))*$s; $x = $c*(1 - [Math]::Abs((($h/60) % 2) - 1)); $m = $l - $c/2
    switch ([int][Math]::Floor($h/60)) { 0 {$t=$c,$x,0} 1 {$t=$x,$c,0} 2 {$t=0,$c,$x} 3 {$t=0,$x,$c} 4 {$t=$x,0,$c} default {$t=$c,0,$x} }
    ,@([Math]::Round(($t[0]+$m)*255), [Math]::Round(($t[1]+$m)*255), [Math]::Round(($t[2]+$m)*255))
}

# WCAG, igual que luminance()/contrast() de ark-gui.
function Lum($c) {
    $sum = 0.0; $w = 0.2126, 0.7152, 0.0722
    for ($i = 0; $i -lt 3; $i++) { $v = $c[$i]/255.0; if ($v -le 0.03928) { $v = $v/12.92 } else { $v = [Math]::Pow(($v+0.055)/1.055, 2.4) }; $sum += $w[$i]*$v }
    $sum
}
function Contrast($a, $b) { $x = Lum $a; $y = Lum $b; ([Math]::Max($x,$y)+0.05)/([Math]::Min($x,$y)+0.05) }
$INK_DARK = Hex2Rgb '#212529'; $INK_WHITE = @(255,255,255)
function Ink($bg) { if ((Contrast $bg $INK_DARK) -ge (Contrast $bg $INK_WHITE)) { $INK_DARK } else { $INK_WHITE } }
function Darken($c, [double]$f) { ,@($c | ForEach-Object { [Math]::Round($_*(1-$f)) }) }

# Un fondo de clase legible: mueve la luminosidad hasta que su tinta llegue a 4.5:1.
function Legible([double]$h, [double]$s, [double]$l) {
    $c = Hsl2Rgb $h $s $l
    $dir = if ($l -ge 0.5) { 0.02 } else { -0.02 }
    for ($n = 0; $n -lt 30 -and (Contrast $c (Ink $c)) -lt 4.5; $n++) { $l += $dir; $c = Hsl2Rgb $h $s $l }
    ,$c
}
function Shift($c, [double]$dl) { $hsl = Rgb2Hsl $c; ,(Hsl2Rgb $hsl[0] $hsl[1] ($hsl[2] + $dl)) }

function FirstColor([string]$text, [string]$selRegex, [string]$prop) {
    $m = [regex]::Match($text, "(?ms)^\s*$selRegex\s*\{([^}]*)\}")
    if (-not $m.Success) { return $null }
    $p = [regex]::Match($m.Groups[1].Value, "(?m)(?<![\w-])$prop\s*:[^;]*?(#[0-9A-Fa-f]{3,8})\b")
    if ($p.Success) { $p.Groups[1].Value } else { $null }
}

foreach ($file in $Path) {
    $raw = [IO.File]::ReadAllText($file)
    # Los demos llevan el bloque con comentarios en ingles.
    $en = $raw.Contains($BEGIN_EN)
    $b = if ($en) { $BEGIN_EN } else { $BEGIN }
    $e = if ($en) { $END_EN } else { $END }
    $body = [regex]::Replace($raw, "(?s)\r?\n*" + [regex]::Escape($b) + ".*?" + [regex]::Escape($e) + "\r?\n?", "`r`n")
    $nl = if ($body -match "`r`n") { "`r`n" } else { "`n" }

    $accentHex = FirstColor $body '[a-z]*\.primary' 'background'
    if (-not $accentHex) { $m = [regex]::Match($body, '(?<![\w-])accent-color\s*:\s*(#[0-9A-Fa-f]{3,8})'); if ($m.Success) { $accentHex = $m.Groups[1].Value } }
    if (-not $accentHex) { $accentHex = FirstColor $body 'button\.[\w-]+' 'background' }
    if (-not $accentHex) { $accentHex = FirstColor $body 'button:hover' 'border-color' }
    if (-not $accentHex) { $accentHex = '#89B4FA' }
    $winHex = FirstColor $body 'window' 'background'
    # Sin regla `window` el fondo es el del tema: .link va transparente y legible en los dos.
    $themeWin = -not $winHex
    if ($themeWin) { $m = [regex]::Match($body, '(?<![\w-])background\s*:[^;]*?(#[0-9A-Fa-f]{3,8})\b'); $winHex = if ($m.Success) { $m.Groups[1].Value } else { '#1E1E2E' } }

    $A = Hex2Rgb $accentHex; $W = Hex2Rgb $winHex
    $ah = Rgb2Hsl $A; $h = $ah[0]; $s = $ah[1]
    $darkWin = (Lum $W) -lt 0.2
    $lift = if ($darkWin) { 0.06 } else { 0.0 }
    # Saturacion de las clases de estado: sigue la del tema, sin perder el significado.
    $sat = [Math]::Min(0.85, [Math]::Max(0.45, 0.35 + 0.5*$s))
    $nudge = { param($base) $d = ((($h - $base) % 360) + 540) % 360 - 180; $base + [Math]::Max(-8.0, [Math]::Min(8.0, $d*0.08)) }

    $bgs = [ordered]@{
        primary   = $A
        secondary = Legible $h ([Math]::Min(0.22, 0.05 + 0.2*$s)) (0.45 + $lift)
        success   = Legible (& $nudge 145) $sat (0.36 + $lift)
        danger    = Legible (& $nudge 355) $sat (0.50 + $lift)
        warning   = Legible (& $nudge 40)  ([Math]::Min(0.95, $sat + 0.1)) 0.52
        info      = Legible (& $nudge 190) $sat (0.45 + $lift)
        light     = Hsl2Rgb $h 0.30 0.95
        dark      = Hsl2Rgb $h 0.25 0.14
    }

    $own = @{}
    foreach ($k in @($bgs.Keys) + 'link') { if ([regex]::IsMatch($body, "(?m)^\s*\.$k\b")) { $own[$k] = $true } }

    $out = New-Object System.Collections.Generic.List[string]
    $out.Add($b)
    if ($en) { $out.Add("/* accent $accentHex, background $(if ($themeWin) { 'from the theme' } else { $winHex }). Editing a class changes only that class in this skin. */") }
    else { $out.Add("/* acento $accentHex, fondo $(if ($themeWin) { 'del tema' } else { $winHex }). Editar una clase cambia solo esa clase en esta skin. */") }
    foreach ($k in $bgs.Keys) {
        if ($own[$k]) { continue }
        $bg = $bgs[$k]; $ink = Ink $bg
        $hov = Shift $bg $(if ((Rgb2Hsl $bg)[2] -lt 0.6) { 0.07 } else { -0.06 })
        $pre = Shift $bg -0.08
        $out.Add(".$k { background: $(Rgb2Hex $bg); color: $(Rgb2Hex $ink); border-color: $(Rgb2Hex (Darken $bg 0.15)); accent-color: $(Rgb2Hex $bg); }")
        $out.Add(".${k}:hover { background: $(Rgb2Hex $hov); }")
        $out.Add(".${k}:pressed { background: $(Rgb2Hex $pre); }")
    }
    if (-not $own['link']) {
        # Fondos contra los que tiene que leerse: el de la skin, o los dos del tema (oscuro y claro).
        # Asignar dentro de cada rama: un `if` como expresion desarma el arreglo.
        if ($themeWin) { $against = @((Hex2Rgb '#1E1E2E'), (Hex2Rgb '#EFF1F5')) } else { $against = @(,$W) }
        $minOf = { param($c) ($against | ForEach-Object { Contrast $c $_ } | Measure-Object -Minimum).Minimum }
        # El acento si ya se lee; si no, el corrimiento de luminosidad mas chico que llegue a 3:1.
        $best = $A; $bestMin = & $minOf $A
        $al = $ah[2]
        for ($d = 0.01; $bestMin -lt 3.0 -and $d -le 1.0; $d += 0.01) {
            foreach ($l in @(($al + $d), ($al - $d))) {
                if ($l -lt 0 -or $l -gt 1) { continue }
                $c = Hsl2Rgb $h $s $l; $m = & $minOf $c
                if ($m -gt $bestMin) { $best = $c; $bestMin = $m }
            }
        }
        $lbg = if ($themeWin) { 'transparent' } else { Rgb2Hex $W }
        $out.Add(".link { background: $lbg; color: $(Rgb2Hex $best); border-width: 0; shadow: 0; }")
    }
    $out.Add($e)

    $new = $body.TrimEnd() + $nl + $nl + ($out -join $nl) + $nl
    [IO.File]::WriteAllText($file, $new, (New-Object Text.UTF8Encoding($false)))
    "{0,-28} acento {1}  fondo {2}  propias: {3}" -f (Split-Path -Leaf $file), $accentHex, $winHex, (($own.Keys | Sort-Object) -join ',')
}
