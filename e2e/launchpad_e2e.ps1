. $PSScriptRoot\e2e.ps1
$lpFile = "$env:APPDATA\GlassDock\launchpad.json"
function LP { Start-Sleep -Milliseconds 400; if (Test-Path $lpFile) { Get-Content $lpFile -Raw | ConvertFrom-Json } else { $null } }
function Chord([byte[]]$keys) { foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }; Start-Sleep -Milliseconds 100; [array]::Reverse($keys); foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 } }
function TypeText($t) { foreach ($ch in $t.ToCharArray()) { $vk = [byte][char]::ToUpper($ch); Key $vk; Start-Sleep -Milliseconds 60 } }

$l = LP
if (-not $l) { Chord @(0x11, 0x12, 0x41); Start-Sleep -Seconds 2; $l = LP }
Check "Launchpad abierto con todas las apps" ($l -and $l.apps -gt 20) ("apps=" + $l.apps)
Check "Launchpad tiene el foco" ((Fg) -eq "GlassDockLaunchpad") ("fg=" + (Fg))
# rueda
Move-To 1280 800; Wheel -480; Start-Sleep -Milliseconds 900
$l2 = LP
Check "la rueda desplaza la grilla" ($l2.cells[0].y -lt $l.cells[0].y) ("y " + $l.cells[0].y + " -> " + $l2.cells[0].y)
# buscar
TypeText "calcu"; $l = LP
Check "tipear filtra" ($l.query -eq "calcu" -and $l.shown -ge 1 -and $l.shown -lt 10) ("query=" + $l.query + " shown=" + $l.shown)
Shot "83-launchpad-search" 0 0 2560 600 | Out-Null
Key 0x08; $l = LP
Check "Backspace borra" ($l.query -eq "calc")
# Enter abre la primera (Calculadora)
$calc0 = @(Get-Process CalculatorApp -ErrorAction SilentlyContinue).Count
Key 0x0D; Start-Sleep -Seconds 3
Check "Enter abre la primera coincidencia y cierra el Launchpad" (-not (Test-Path $lpFile) -and @(Get-Process CalculatorApp -ErrorAction SilentlyContinue).Count -gt $calc0) ("fg=" + (Fg))
Get-Process CalculatorApp -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null }
Start-Sleep -Seconds 1
# Ctrl+Alt+A abre, Esc cierra
Chord @(0x11, 0x12, 0x41); Start-Sleep -Seconds 2
Check "Ctrl+Alt+A abre el Launchpad" (Test-Path $lpFile)
Esc; Start-Sleep -Milliseconds 700
Check "Esc lo cierra" (-not (Test-Path $lpFile))
# click en el vacío cierra
Chord @(0x11, 0x12, 0x41); Start-Sleep -Seconds 2
Click 60 1300; Start-Sleep -Milliseconds 700
Check "click en el vacío lo cierra" (-not (Test-Path $lpFile))
Summary
