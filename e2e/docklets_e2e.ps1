. $PSScriptRoot\e2e.ps1
$cfg = "$env:APPDATA\GlassDock\config.toml"
function SetText($a, $b) { (Get-Content $cfg -Raw) -replace [regex]::Escape($a), $b | Set-Content $cfg -NoNewline -Encoding utf8; Start-Sleep -Seconds 2 }
function Tip($st, $like) { (Item $st $like).name }

"fg=" + (Fg)
Away
$st = State 300
Check "docklets presentes (reloj, volumen, escritorio)" ((Item $st "glassdock:clock") -and (Item $st "glassdock:volume") -and (Item $st "glassdock:desktop"))
Check "tooltip del reloj con fecha" ((Tip $st "glassdock:clock") -match '\d{2}:\d{2}') (Tip $st "glassdock:clock")

# --- Volumen: rueda + mute (restaurando)
$v0 = Tip $st "glassdock:volume"
Reveal | Out-Null
HoverTo "glassdock:volume" | Out-Null
Wheel 120; Start-Sleep -Milliseconds 400; Wheel 120; Start-Sleep -Milliseconds 600
$v1 = Tip (State 300) "glassdock:volume"
Check "rueda sube el volumen" ($v1 -ne $v0) "$v0 -> $v1"
Wheel -120; Start-Sleep -Milliseconds 400; Wheel -120; Start-Sleep -Milliseconds 600
$v2 = Tip (State 300) "glassdock:volume"
Check "rueda baja el volumen al valor original" ($v2 -eq $v0) "$v1 -> $v2"
ClickItem "glassdock:volume" | Out-Null; Start-Sleep -Milliseconds 700
Check "click silencia" ((Tip (State 300) "glassdock:volume") -match 'silenciado')
ClickItem "glassdock:volume" | Out-Null; Start-Sleep -Milliseconds 700
Check "click de nuevo reactiva" ((Tip (State 300) "glassdock:volume") -eq $v0) (Tip (State 300) "glassdock:volume")

# --- Reloj: calendario
ClickItem "glassdock:clock" | Out-Null; Start-Sleep -Milliseconds 1300
$f = Fg
Check "reloj abre el calendario" ($f -eq "Windows.UI.Core.CoreWindow" -or $f -eq "ControlCenterWindow" -or $f -like "*Flyout*") ("fg=" + $f)
Shot "62-clock-calendar" 1300 500 1260 940 | Out-Null
Esc; Start-Sleep -Milliseconds 500

# --- Escritorio: mostrar y volver
$fg0 = Fg
Reveal | Out-Null
ClickItem "glassdock:desktop" | Out-Null; Start-Sleep -Milliseconds 1200
$f = Fg
Check "escritorio: muestra el escritorio" ($f -eq "Progman" -or $f -eq "WorkerW") ("fg=" + $f)
Reveal | Out-Null
ClickItem "glassdock:desktop" | Out-Null; Start-Sleep -Milliseconds 1200
Check "escritorio: segundo click restaura ventanas" ((Fg) -ne "Progman" -and (Fg) -ne "WorkerW") ("fg=" + (Fg))
Away

# --- Papelera: agregar docklet y soltar un archivo propio
SetText 'docklets = [' "docklets = [`n    `"trash`","
$st = State 500
$t = Item $st "glassdock:trash"
Check "docklet papelera agregado" ([bool]$t) ($t.name)
$tmp = Join-Path $env:TEMP "glassdock-e2e-borrar.txt"
Set-Content $tmp "archivo de prueba de GlassDock (se puede borrar)"
Summary
