# Genera los PNG que el diseñador incrusta en la paleta a partir de
# imgs\ico\*.svg. GDI+ no dibuja SVG, así que el ejecutable lleva PNG.
# Requiere ImageMagick 7 (`magick` en el PATH).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$src = Join-Path $root 'imgs\ico'
$dst = Join-Path $root 'crates\ark-ui\assets\palette'
New-Item -ItemType Directory -Force $dst | Out-Null

# SVG de origen -> PNG incrustado; el orden no importa aquí.
$map = [ordered]@{
    'text.svg'        = 'text.png'
    'editbox.svg'     = 'edit.png'
    'button.svg'      = 'button.png'
    'combobox.svg'    = 'combo.png'
    'listview.svg'    = 'list.png'
    'checkbox.svg'    = 'check.png'
    'progressbar.svg' = 'progress.png'
    'slider.svg'      = 'slider.png'
}

foreach ($pair in $map.GetEnumerator()) {
    $in = Join-Path $src $pair.Key
    $out = Join-Path $dst $pair.Value
    & magick -background none -density 384 $in -resize 24x24 ("PNG32:" + $out)
}

Write-Host "Iconos regenerados en $dst"
