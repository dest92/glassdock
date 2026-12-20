. $PSScriptRoot\e2e.ps1
$cfg = "$env:APPDATA\GlassDock\config.toml"
function MenuRect { $h = [E2E.U]::FindWindowW("GlassDockMenu", [IntPtr]::Zero); if ($h -eq [IntPtr]::Zero -or -not [E2E.U]::IsWindowVisible($h)) { return $null }; $r = New-Object E2E.U+RECT; [E2E.U]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function CfgVal($key) { $m = Select-String -Path $cfg -Pattern "^$key = (.*)$"; if ($m) { $m.Matches[0].Groups[1].Value } }

"fg=" + (Fg)
Away; $st = Reveal
# clic derecho en zona vacía del vidrio (entre el último ícono y el borde del pill)
$px = [int]($st.pill[0] + $st.pill[2] - 6); $py = [int]($st.pill[1] + $st.pill[3] / 2)
RClick $px $py; Start-Sleep -Milliseconds 700
$r = MenuRect
Check "clic derecho en el dock abre el menú de vidrio" ($r -ne $null)
if ($r) {
    Shot "50-dock-menu" $r.L $r.T ($r.R - $r.L) ($r.B - $r.T) | Out-Null
    Check "dock visible con el menú abierto" (-not (State 300).hidden)
    Esc; Start-Sleep -Milliseconds 500
    Check "Esc cierra el menú" ((MenuRect) -eq $null)
}
# teclado: abrir, bajar hasta "Vista previa de ventanas" y Enter
$before = CfgVal "previews"
$st = Reveal
RClick $px $py; Start-Sleep -Milliseconds 700
# orden de ítems habilitados: Configuración, Nunca, Siempre, Inteligente, Abajo, Arriba, Izquierda, Derecha, Íconos vidrio, Vista previa (10°)
for ($i = 0; $i -lt 10; $i++) { Key 0x28; Start-Sleep -Milliseconds 60 }
Key 0x0D; Start-Sleep -Milliseconds 900
$after = CfgVal "previews"
Check "flechas + Enter alternan 'Vista previa'" ($before -ne $after) ("$before -> $after")
# volver a dejarlo con el mouse: clic en el ítem
$st = Reveal
RClick $px $py; Start-Sleep -Milliseconds 700
$r = MenuRect
if ($r) {
    Shot "51-dock-menu-2" $r.L $r.T ($r.R - $r.L) ($r.B - $r.T) | Out-Null
    # la fila 'Vista previa' está a ~ margen(16)+pad(6)+ filas: 1 item(32) + sep(9) + header(26) + 3*32 + header(26) + 4*32 + sep(9) + 1*32  ->
    $y = $r.T + 16 + 6 + 32 + 9 + 26 + 96 + 26 + 128 + 9 + 32 + 16
    Glide ($r.L + 120) $y; Start-Sleep -Milliseconds 300; Click ($r.L + 120) $y; Start-Sleep -Milliseconds 900
    Check "clic en el ítem lo aplica" ((CfgVal "previews") -eq $before) ("previews=" + (CfgVal "previews"))
}
# clic afuera cancela
$st = Reveal
RClick $px $py; Start-Sleep -Milliseconds 600
Click 400 300; Start-Sleep -Milliseconds 500
Check "clic afuera cierra el menú" ((MenuRect) -eq $null)
# menú de un ícono
$st = Reveal
$it = HoverTo "*explorer.exe"
$p = New-Object E2E.U+POINT; [E2E.U]::GetCursorPos([ref]$p) | Out-Null
RClick $p.X $p.Y; Start-Sleep -Milliseconds 700
$r = MenuRect
Check "menú de ícono abre" ($r -ne $null)
if ($r) { Shot "52-item-menu" $r.L $r.T ($r.R - $r.L) ($r.B - $r.T) | Out-Null; Esc; Start-Sleep -Milliseconds 400 }
Away
Summary
