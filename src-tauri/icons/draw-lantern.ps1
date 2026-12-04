# Draws the Lychnos icon: an ink-style hurricane lantern in black and white on a transparent
# background, with a thin white outline so it stays visible on dark taskbars.
# Usage: .\draw-lantern.ps1 -Out C:\full\path\source.png   then: npx tauri icon src-tauri\icons\source.png
param([Parameter(Mandatory)][string]$Out)
Add-Type -AssemblyName System.Drawing
$S = 1024

function C($a, $r, $gg, $b) { [System.Drawing.Color]::FromArgb($a, $r, $gg, $b) }
function P([float]$x, [float]$y) { New-Object System.Drawing.PointF $x, $y }
function Pen($c, $w) { $p = New-Object System.Drawing.Pen $c, $w; $p.StartCap = 'Round'; $p.EndCap = 'Round'; $p.LineJoin = 'Round'; $p }
function Fill($c) { New-Object System.Drawing.SolidBrush $c }
function RR($x, $y, $w, $h, $r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $p.AddArc($x, $y, $r, $r, 180, 90); $p.AddArc($x + $w - $r, $y, $r, $r, 270, 90)
    $p.AddArc($x + $w - $r, $y + $h - $r, $r, $r, 0, 90); $p.AddArc($x, $y + $h - $r, $r, $r, 90, 90)
    $p.CloseFigure(); $p
}

$ink = C 255 17 17 17
$white = C 255 255 255 255

# ---------------------------------------------------------------- the lantern
$art = New-Object System.Drawing.Bitmap $S, $S
$g = [System.Drawing.Graphics]::FromImage($art)
$g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'
$g.Clear([System.Drawing.Color]::Transparent)

# bail handle (wire)
$g.DrawArc((Pen $ink 22), 352, 60, 320, 300, 200, 140)
$g.DrawLine((Pen $ink 22), 362, 160, 376, 238)
$g.DrawLine((Pen $ink 22), 662, 160, 648, 238)

# top vent and cap
$g.FillPath((Fill $ink), (RR 462 150 100 70 22))
$g.DrawLine((Pen $white 6), 482, 172, 482, 206); $g.DrawLine((Pen $white 6), 498, 172, 498, 206)
$cap = New-Object System.Drawing.Drawing2D.GraphicsPath
$cap.AddPolygon([System.Drawing.PointF[]]@((P 420 214), (P 604 214), (P 676 286), (P 348 286)))
$g.FillPath((Fill $ink), $cap)
foreach ($i in 0..5) { $x = 392 + $i * 16; $g.DrawLine((Pen $white 5), $x + 30, 226, $x, 276) }
$g.FillPath((Fill $ink), (RR 336 280 352 30 14))

# glass globe: white, with engraved shading strokes on the right
$globe = New-Object System.Drawing.Drawing2D.GraphicsPath
$globe.AddBezier((P 448 316), (P 360 410), (P 360 660), (P 436 724))
$globe.AddLine((P 436 724), (P 588 724))
$globe.AddBezier((P 588 724), (P 664 660), (P 664 410), (P 576 316))
$globe.CloseFigure()
$g.FillPath((Fill $white), $globe)
foreach ($i in 0..3) {
    $sx = 596 + $i * 12
    $sh = New-Object System.Drawing.Drawing2D.GraphicsPath
    $sh.AddBezier((P $sx (410 + $i * 14)), (P ($sx + 14) 480), (P ($sx + 14) 580), (P $sx (650 - $i * 14)))
    $g.DrawPath((Pen $ink 5), $sh)
}
$g.DrawPath((Pen $ink 18), $globe)

# side frame tubes (drawn over the glass edge)
foreach ($side in -1, 1) {
    $x0 = 512 + $side * 170; $x1 = 512 + $side * 214; $x2 = 512 + $side * 196
    $tube = New-Object System.Drawing.Drawing2D.GraphicsPath
    $tube.AddBezier((P $x0 300), (P $x1 400), (P ($x1 + $side * 6) 640), (P $x2 790))
    $g.DrawPath((Pen $ink 30), $tube)
    $g.DrawPath((Pen $white 7), $tube)
}

# flame: black, with a white core
$flame = New-Object System.Drawing.Drawing2D.GraphicsPath
$flame.AddBezier((P 512 436), (P 466 520), (P 462 604), (P 512 644))
$flame.AddBezier((P 512 644), (P 562 604), (P 558 520), (P 512 436))
$g.FillPath((Fill $ink), $flame)
$core = New-Object System.Drawing.Drawing2D.GraphicsPath
$core.AddBezier((P 512 540), (P 494 576), (P 494 610), (P 512 626))
$core.AddBezier((P 512 626), (P 530 610), (P 530 576), (P 512 540))
$g.FillPath((Fill $white), $core)

# burner
$g.FillPath((Fill $ink), (RR 462 648 100 56 16))
$g.FillEllipse((Fill $white), 496, 660, 32, 32)
$g.FillEllipse((Fill $ink), 504, 668, 16, 16)

# fuel tank with engraved hatching
$tank = New-Object System.Drawing.Drawing2D.GraphicsPath
$tank.AddArc(290, 730, 444, 90, 180, 180)
$tank.AddLine((P 734 775), (P 734 860))
$tank.AddArc(290, 815, 444, 90, 0, 180)
$tank.CloseFigure()
$g.FillPath((Fill $ink), $tank)
foreach ($i in 0..9) { $x = 320 + $i * 15; $g.DrawLine((Pen $white (6 - $i * 0.45)), $x, 790, $x, 880) }
$g.DrawArc((Pen $white 6), 306, 742, 412, 70, 15, 150)
$g.DrawArc((Pen $white 4), 300, 826, 424, 70, 25, 130)

# base plate
$g.FillPath((Fill $ink), (RR 262 884 500 44 22))
$g.Dispose()

# ---------------------------------------------------------------- white outline
# A white copy of the silhouette, drawn in a ring around the art (a simple dilation).
$silhouette = New-Object System.Drawing.Imaging.ImageAttributes
$m = New-Object System.Drawing.Imaging.ColorMatrix
$m.Matrix00 = 0; $m.Matrix11 = 0; $m.Matrix22 = 0
$m.Matrix40 = 1; $m.Matrix41 = 1; $m.Matrix42 = 1   # every pixel becomes white, alpha kept
$silhouette.SetColorMatrix($m)

$final = New-Object System.Drawing.Bitmap $S, $S
$f = [System.Drawing.Graphics]::FromImage($final)
$f.SmoothingMode = 'AntiAlias'; $f.InterpolationMode = 'HighQualityBicubic'
$f.Clear([System.Drawing.Color]::Transparent)
# Shrink slightly so the outline fits inside the canvas.
$scale = 0.94; $size = [int]($S * $scale); $off = [int](($S - $size) / 2)
$radius = 16
for ($a = 0; $a -lt 360; $a += 15) {
    $dx = [int]([math]::Cos($a * [math]::PI / 180) * $radius)
    $dy = [int]([math]::Sin($a * [math]::PI / 180) * $radius)
    $f.DrawImage($art, (New-Object System.Drawing.Rectangle ($off + $dx), ($off + $dy), $size, $size), 0, 0, $S, $S, 'Pixel', $silhouette)
}
$f.DrawImage($art, (New-Object System.Drawing.Rectangle $off, $off, $size, $size))
$f.Dispose()

$final.Save($Out, [System.Drawing.Imaging.ImageFormat]::Png)
$final.Dispose(); $art.Dispose()
