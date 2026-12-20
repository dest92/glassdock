. $PSScriptRoot\e2e.ps1

$st = State 0
$bounds = Get-ScreenBounds $st
$pill = $st.pill
$inside = ([int]$pill[0] -ge $bounds.Left) -and ([int]$pill[1] -ge $bounds.Top) -and
    (([int]$pill[0] + [int]$pill[2]) -le $bounds.Right) -and (([int]$pill[1] + [int]$pill[3]) -le $bounds.Bottom)
Check "state JSON reciente con items y pill" ($st.items.Count -gt 0 -and $inside) ("items=$($st.items.Count), screen=$($bounds.Width)x$($bounds.Height), pill=$($pill -join ',')")
Shot "smoke-dock"

if ($st.fullscreen) {
    Skip "Reveal muestra el dock" 'pantalla completa activa; autohide debe mantener el dock oculto y no se mueve el cursor del usuario.'
} else {
    $revealed = Reveal
    Check "Reveal muestra el dock" (-not $revealed.hidden) ("hidden=$($revealed.hidden)")
    Away
}
Summary
