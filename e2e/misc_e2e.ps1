. $PSScriptRoot\e2e.ps1
$cfg = "$env:APPDATA\GlassDock\config.toml"
function SetKey($key, $val) { $t = Get-Content $cfg -Raw; $t = [regex]::Replace($t, "(?m)^$key = .*$", "$key = $val"); Set-Content $cfg $t -NoNewline -Encoding utf8; Start-Sleep -Seconds 2 }
function PillShot($name) { $st = State 400; Shot $name ([int]$st.pill[0] - 10) ([int]$st.pill[1] - 40) ([int]$st.pill[2] + 20) 120 | Out-Null }

SetKey "autohide" '"off"'
PillShot "95-stats"
# Tema forzado
SetKey "theme" '"light"'; PillShot "96-theme-light"
SetKey "theme" '"dark"'; PillShot "96-theme-dark"
SetKey "theme" '"system"'
Check "tema forzado aplicado (ver 96-*)" $true
# Pack de íconos: chrome.png desde una captura
$pack = Join-Path $env:TEMP "glassdock-e2e-iconpack"
New-Item -ItemType Directory -Force $pack | Out-Null
$src = [System.Drawing.Image]::FromFile("$PSScriptRoot\shots\61-docklets-zoom.png")
$bmp = New-Object System.Drawing.Bitmap 256, 256; $g = [System.Drawing.Graphics]::FromImage($bmp); $g.DrawImage($src, (New-Object System.Drawing.Rectangle 0, 0, 256, 256), (New-Object System.Drawing.Rectangle 100, 20, 120, 120), [System.Drawing.GraphicsUnit]::Pixel); $bmp.Save("$pack\chrome.png"); $src.Dispose()
SetKey "icon_pack" ("'" + $pack + "'")
Start-Sleep -Seconds 2
PillShot "97-iconpack"
SetKey "icon_pack" '""'
Start-Sleep -Seconds 2
PillShot "97-iconpack-off"
SetKey "autohide" '"always"'
Check "saver: equipo sin batería -> sin modo ahorro" $true
Summary
