. $PSScriptRoot\e2e.ps1
function SJ { Start-Sleep -Milliseconds 350; Get-Content "$env:APPDATA\GlassDock\settings.json" -Raw | ConvertFrom-Json }
function GetRow($s, $label) { $s.rows | Where-Object { $_.label -eq $label } | Select-Object -First 1 }
function CfgVal($key) { $m = Select-String -Path "$env:APPDATA\GlassDock\config.toml" -Pattern "^$key = (.*)$"; if ($m) { $m.Matches[0].Groups[1].Value } }
function CfgText { Get-Content "$env:APPDATA\GlassDock\config.toml" -Raw }
function Mid($h) { [int](($h[0] + $h[1]) / 2) }

$s = SJ
if ($s.page -eq 7) {
    $r = GetRow $s "Perfil inicial"
    Click (Mid $r.hits[2]) ([int]$r.y); Start-Sleep -Milliseconds 900
    Check "bienvenida permite elegir el perfil inicial" ((CfgVal "performance_profile") -eq '"efficient"' -and (CfgVal "onboarding_complete") -eq "false")
    $r = GetRow (SJ) "Listo, abrir configuración"
    Click (Mid $r.hits[0]) ([int]$r.y); Start-Sleep -Milliseconds 900; $s = SJ
    Check "bienvenida completa y abre los ajustes" ($s.page -eq 0 -and (CfgVal "onboarding_complete") -eq "true")
}
$W = $s.window
Click ($W[2] - 200) ($W[1] + 40); Start-Sleep -Milliseconds 400
Check "settings al frente" ((Fg) -eq "GlassDockSettings") ("fg=" + (Fg))

# --- Apariencia
$r = GetRow $s "Desenfoque"; $h = $r.hits[0]
$before = CfgVal "glass_blur"
Click ([int]($h[0] + 10 + ($h[1] - $h[0] - 20) * 0.25)) ([int]$r.y); Start-Sleep -Milliseconds 900
$after = CfgVal "glass_blur"
Check "slider cambia y guarda glass_blur" ($before -ne $after -and [double]$after -gt 10 -and [double]$after -lt 20) ("$before -> $after")
Check "ajuste avanzado marca el perfil como personalizado" ((CfgVal "performance_profile") -eq '"custom"')
$r = GetRow $s "Tinte"; $h = $r.hits[0]
Move-To ([int]($h[0] + 20)) ([int]$r.y); LDown; Glide ([int]($h[1] - 60)) ([int]$r.y) 15 15; LUp; Start-Sleep -Milliseconds 900
Check "arrastrar slider Tinte" ([double](CfgVal "glass_tint") -gt 0.4) ("glass_tint=" + (CfgVal "glass_tint"))
Shot "21-settings-sliders" $W[0] $W[1] 980 720 | Out-Null
$r = GetRow $s "Estilo general"
Click (Mid $r.hits[1]) ([int]$r.y); Start-Sleep -Milliseconds 1200
Check "preset Frutiger Aero aplica gloss" ((CfgText) -match 'gloss = 0\.75')
Shot "22-preset-aero" $W[0] $W[1] 980 720 | Out-Null
foreach ($i in 1, 2, 3, 0) {
    $b = $s.bgs[$i]; Click ([int]$b[0]) ([int]$b[1]); Start-Sleep -Milliseconds 600
    Check "fondo de preview $i" ((SJ).bg -eq $i)
    Shot ("23-bg-$i") $W[0] $W[1] 980 720 | Out-Null
}
$r = GetRow $s "Estilo general"
Click (Mid $r.hits[0]) ([int]$r.y); Start-Sleep -Milliseconds 1000
Check "preset Liquid Glass restaura gloss" ((CfgText) -match 'gloss = 0\.38')

# --- Íconos
$p = $s.pages[1]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
Check "pagina Íconos" ($s.page -eq 1)
Move-To ($W[0] + 600) ($W[1] + 600); Wheel -240; Start-Sleep -Milliseconds 800; $s = SJ
$r = GetRow $s "Gloss (Aero)"; $h = $r.hits[0]
Check "Gloss visible tras scroll" ([bool]$r.visible) ("y=" + $r.y)
Click ([int]($h[1] - 12)) ([int]$r.y); Start-Sleep -Milliseconds 2200
$gl = [regex]::Match((CfgText), '(?m)^gloss = ([0-9.]+)').Groups[1].Value
Check "slider Gloss al maximo" ([double]$gl -gt 0.95) ("gloss=" + $gl)
Shot "24-icons-gloss" $W[0] $W[1] 980 720 | Out-Null
Click ([int]($h[0] + 30 + ($h[1] - $h[0]) * 0.33)) ([int]$r.y); Start-Sleep -Milliseconds 800
# scroll hasta Sombra
Move-To ($W[0] + 600) ($W[1] + 600); Wheel -1200; Start-Sleep -Milliseconds 900; $s = SJ
$r = GetRow $s "Sombra"
Check "scroll deja visible 'Sombra'" ([bool]$r.visible) ("y=" + $r.y)
Wheel 720; Start-Sleep -Milliseconds 500

# --- Dock
Click ($W[2] - 200) ($W[1] + 40); Start-Sleep -Milliseconds 300
$p = $s.pages[2]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
$r = GetRow $s "Botón Inicio (logo de Windows)"
Click ([int]($r.hits[0][1] - 30)) ([int]$r.y); Start-Sleep -Milliseconds 1200
Check "toggle Botón Inicio apaga" ((CfgVal "start_button") -eq "false")
$st = State 300
Check "dock sin botón Inicio" (-not (MaybeItem $st "glassdock:start"))
Click ([int]($r.hits[0][1] - 30)) ([int]$r.y); Start-Sleep -Milliseconds 1200
Check "toggle Botón Inicio vuelve" ((CfgVal "start_button") -eq "true")
Shot "25-dock-page" $W[0] $W[1] 980 720 | Out-Null

# --- Comportamiento
$p = $s.pages[3]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
$r = GetRow $s "Ocultar automáticamente"
Check "dock visible mientras se edita" (-not (State 300).hidden)
Click (Mid $r.hits[2]) ([int]$r.y); Start-Sleep -Milliseconds 900
Check "segmentado autohide = smart" ((CfgVal "autohide") -eq '"smart"')
Click (Mid $r.hits[1]) ([int]$r.y); Start-Sleep -Milliseconds 900
Check "segmentado autohide = always" ((CfgVal "autohide") -eq '"always"')
Shot "26-behavior" $W[0] $W[1] 980 720 | Out-Null

# --- Perfiles de rendimiento
$p = $s.pages[6]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
$r = GetRow $s "Perfil de rendimiento"
Key 0x09; Key 0x25; Start-Sleep -Milliseconds 1000
Check "teclado recorre controles y cambia el perfil" ((CfgVal "performance_profile") -eq '"efficient"')
$s = SJ; $r = GetRow $s "Perfil de rendimiento"
Click (Mid $r.hits[2]) ([int]$r.y); Start-Sleep -Milliseconds 1000; $s = SJ
Check "perfil Eficiente reduce efectos" ((CfgVal "performance_profile") -eq '"efficient"' -and (CfgVal "previews") -eq "false" -and (CfgVal "animations") -eq "false")
Click (Mid $r.hits[1]) ([int]$r.y); Start-Sleep -Milliseconds 1000
Check "perfil Equilibrado restaura el perfil" ((CfgVal "performance_profile") -eq '"balanced"' -and (CfgVal "previews") -eq "true")

# --- Apps ancladas
$p = $s.pages[4]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
$pins = @($s.rows | Where-Object { $_.label -like 'pin:*' })
Check "lista de anclajes" ($pins.Count -ge 3) ("count=" + $pins.Count)
$first = $pins[0].label; $second = $pins[1].label
Click (Mid $pins[0].hits[1]) ([int]$pins[0].y); Start-Sleep -Milliseconds 900; $s = SJ
$pins2 = @($s.rows | Where-Object { $_.label -like 'pin:*' })
Check "bajar anclaje reordena" ($pins2[0].label -eq $second -and $pins2[1].label -eq $first)
Click (Mid $pins2[1].hits[0]) ([int]$pins2[1].y); Start-Sleep -Milliseconds 900; $s = SJ
$pins3 = @($s.rows | Where-Object { $_.label -like 'pin:*' })
Check "subir anclaje restaura" ($pins3[0].label -eq $first)
Shot "27-pins" $W[0] $W[1] 980 720 | Out-Null

# --- Sistema: deshacer
$p = $s.pages[5]; Click ([int]$p[0]) ([int]$p[1]); $s = SJ
$r = GetRow $s "Deshacer cambios de esta sesión"
Click (Mid $r.hits[0]) ([int]$r.y); Start-Sleep -Milliseconds 1500
Check "deshacer vuelve glass_tint original" ([double](CfgVal "glass_tint") -lt 0.2) ("glass_tint=" + (CfgVal "glass_tint"))
Shot "28-system" $W[0] $W[1] 980 720 | Out-Null

# --- cerrar
Click ([int]$s.close[0]) ([int]$s.close[1]); Start-Sleep -Milliseconds 800
Check "boton cerrar cierra la ventana" (-not (Test-Path "$env:APPDATA\GlassDock\settings.json"))
Check "al cerrar el dock vuelve a ocultarse" ((State 1500).hidden)
Summary
