. $PSScriptRoot\e2e.ps1
$cfg = "$env:APPDATA\GlassDock\config.toml"
function SetKey($key, $val) { $t = Get-Content $cfg -Raw; $t = [regex]::Replace($t, "(?m)^$key = .*$", "$key = $val"); Set-Content $cfg $t -NoNewline -Encoding utf8; Start-Sleep -Seconds 2 }
$B = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
"fg=" + (Fg) + " monitores=" + [System.Windows.Forms.Screen]::AllScreens.Count

SetKey "autohide" '"off"'
# --- Posiciones
SetKey "edge" '"top"'; $st = State 400
Check "dock arriba" ($st.pill[1] -lt 200) ("pill=" + ($st.pill -join ','))
Shot "40-edge-top" 600 0 1400 260 | Out-Null
SetKey "edge" '"left"'; $st = State 400
Check "dock a la izquierda" ($st.pill[0] -lt 200 -and $st.pill[3] -gt $st.pill[2]) ("pill=" + ($st.pill -join ','))
Shot "41-edge-left" 0 300 300 900 | Out-Null
SetKey "edge" '"right"'; $st = State 400
Check "dock a la derecha" ($st.pill[0] -gt ($B.Width - 250)) ("pill=" + ($st.pill -join ','))
Shot "42-edge-right" ($B.Width - 300) 300 300 900 | Out-Null
SetKey "edge" '"bottom"'; $st = State 400
Check "dock abajo" ($st.pill[1] -gt ($B.Height - 250))

# --- Alineación y desplazamiento
SetKey "align" '"start"'; $st = State 400
Check "alineado al inicio" ($st.pill[0] -lt 100) ("x=" + $st.pill[0])
SetKey "align" '"end"'; $st = State 400
Check "alineado al final" (($st.pill[0] + $st.pill[2]) -gt ($B.Width - 100)) ("x1=" + ($st.pill[0] + $st.pill[2]))
SetKey "align" '"center"'; SetKey "offset" "300.0"; $st = State 400
$cx = $st.pill[0] + $st.pill[2] / 2
Check "desplazamiento +300" ([math]::Abs($cx - ($B.Width / 2 + 300)) -lt 60) ("centro=" + $cx)
Shot "43-offset" 600 1150 1400 290 | Out-Null
SetKey "offset" "0.0"

# --- Tinte adaptativo (capturas con y sin)
SetKey "adaptive_tint" "false"; Shot "44-tint-off" 900 1300 760 100 | Out-Null
SetKey "adaptive_tint" "true"; Shot "44-tint-on" 900 1300 760 100 | Out-Null
SetKey "autohide" '"always"'

# --- Previews en grilla: 6 ventanas del Explorador
$before = @(Get-Process explorer -ErrorAction SilentlyContinue).Count
$st = State 200
$n0 = (Item $st "*explorer.exe").windows
for ($i = 0; $i -lt 6; $i++) { Start-Process explorer.exe "C:\Windows"; Start-Sleep -Milliseconds 500 }
Start-Sleep -Seconds 3
$st = State 400
$n1 = (Item $st "*explorer.exe").windows
Check "las 6 ventanas nuevas se agrupan en el Explorador" ($n1 -ge $n0 + 5) ("$n0 -> $n1")
Away; Reveal | Out-Null
HoverTo "*explorer.exe" | Out-Null; Start-Sleep -Milliseconds 1200
$st = State 300
Check "preview muestra todas las ventanas" ($st.preview_cards -eq $n1) ("cards=" + $st.preview_cards)
$pw = [E2E.U]::FindWindowW("GlassDockPreview", [IntPtr]::Zero); $r = New-Object E2E.U+RECT; [E2E.U]::GetWindowRect($pw, [ref]$r) | Out-Null
Check "grilla de más de una fila" (($r.B - $r.T) -gt 300) ("alto=" + ($r.B - $r.T))
Shot "45-preview-grid" ([math]::Max(0, $r.L)) ([math]::Max(0, $r.T)) ([math]::Min($B.Width, $r.R) - [math]::Max(0, $r.L)) ($r.B - $r.T) | Out-Null
# click del medio sobre la primera miniatura: cierra una ventana
$mx = $r.L + 22 + 10 + 100; $my = $r.T + 22 + 10 + 60
Glide $mx $my; Start-Sleep -Milliseconds 400; MClick $mx $my; Start-Sleep -Milliseconds 1500
$st = State 400
Check "click del medio en la preview cierra la ventana" ((Item $st "*explorer.exe").windows -eq $n1 - 1) ("windows=" + (Item $st "*explorer.exe").windows)
Away
# cerrar las ventanas abiertas por la prueba (las de C:\Windows)
$shell = New-Object -ComObject Shell.Application
foreach ($w in @($shell.Windows())) { try { if ($w.LocationURL -like 'file:///C:/Windows') { $w.Quit() } } catch {} }
Start-Sleep -Seconds 2
$st = State 400
Check "al cerrarlas vuelve a la cantidad original" ((Item $st "*explorer.exe").windows -eq $n0) ("windows=" + (Item $st "*explorer.exe").windows + " original=" + $n0)
Summary
