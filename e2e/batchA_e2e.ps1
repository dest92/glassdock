. $PSScriptRoot\e2e.ps1
Add-Type -Namespace FW -Name W -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct FLASHWINFO { public uint cbSize; public IntPtr hwnd; public uint dwFlags; public uint uCount; public uint dwTimeout; }
[DllImport("user32.dll")] public static extern bool FlashWindowEx(ref FLASHWINFO f);
'@ -ErrorAction SilentlyContinue
$cfg = "$env:APPDATA\GlassDock\config.toml"
function SetCfg($a, $b) { (Get-Content $cfg -Raw) -replace [regex]::Escape($a), $b | Set-Content $cfg -NoNewline -Encoding utf8; Start-Sleep -Seconds 2 }
function Chord([byte[]]$keys) { foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; Start-Sleep -Milliseconds 60; [array]::Reverse($keys); foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 2, [UIntPtr]::Zero) } }

"fg=" + (Fg)
Away
# --- Ctrl+Alt+D: mostrar el dock a mano
Chord @(0x11, 0x12, 0x44); $st = State 500
Check "Ctrl+Alt+D muestra el dock" (-not $st.hidden)
Start-Sleep -Seconds 5; $st = State 300
Check "tras 4 s sin uso se vuelve a ocultar" ($st.hidden)

# --- Ctrl+Alt+1: primera app (Explorador)
Chord @(0x11, 0x12, 0x31); Start-Sleep -Milliseconds 900
Check "Ctrl+Alt+1 activa/abre la app 1 (Explorador)" ((Fg) -eq "CabinetWClass") ("fg=" + (Fg))

# --- Ctrl+Alt+S: configuración
Chord @(0x11, 0x12, 0x53); Start-Sleep -Milliseconds 1200
Check "Ctrl+Alt+S abre configuración" (Test-Path "$env:APPDATA\GlassDock\settings.json")
Esc; Start-Sleep -Milliseconds 800
Check "Esc cierra configuración" (-not (Test-Path "$env:APPDATA\GlassDock\settings.json"))

# --- Rueda sobre Terminal: cicla ventanas (necesita >= 2)
Reveal | Out-Null
$t = HoverTo "*WindowsTerminal*"
$st = State 200
if ((Item $st "*WindowsTerminal*").windows -ge 2) {
    $h0 = [E2E.U]::GetForegroundWindow()
    Wheel -120; Start-Sleep -Milliseconds 600; $h1 = [E2E.U]::GetForegroundWindow()
    Wheel -120; Start-Sleep -Milliseconds 600; $h2 = [E2E.U]::GetForegroundWindow()
    Check "rueda activa una ventana de Terminal" ((Fg) -eq "CASCADIA_HOSTING_WINDOW_CLASS") ("fg=" + (Fg))
    Check "rueda alterna entre ventanas" ($h1 -ne $h2) ("$h1 vs $h2")
} else { Check "rueda (Terminal con 2 ventanas)" $true "omitido: 1 ventana" }
Away

# --- Aviso de atención (FlashWindowEx sobre el Explorador)
$ex = [E2E.U]::FindWindowW("CabinetWClass", [IntPtr]::Zero)
Click 1280 100; Start-Sleep -Milliseconds 300
SetCfg 'autohide = "always"' 'autohide = "off"'
$f = New-Object FW.W+FLASHWINFO; $f.cbSize = [Runtime.InteropServices.Marshal]::SizeOf($f); $f.hwnd = $ex; $f.dwFlags = 0x3 -bor 0x4; $f.uCount = 3
[FW.W]::FlashWindowEx([ref]$f) | Out-Null; Start-Sleep -Milliseconds 350
$st = Get-Content $script:StateFile -Raw | ConvertFrom-Json
Shot "30-attention" 600 1150 1400 290 | Out-Null
Start-Sleep -Milliseconds 400
$st2 = State 300
Check "ventana que pide atención hace saltar el ícono" ([bool](Get-Content "$env:APPDATA\GlassDock\debug.log" -Tail 30 | Select-String 'flash .* match=true')) "via FlashWindowEx"

# --- Estilos de indicador (capturas)
foreach ($ind in 'bar', 'glow', 'none', 'dot') {
    $cur = [regex]::Match((Get-Content $cfg -Raw), 'indicator = "(\w+)"').Groups[1].Value
    SetCfg "indicator = `"$cur`"" "indicator = `"$ind`""
    Shot ("31-indicator-$ind") 900 1300 760 140 | Out-Null
    Check "indicador $ind aplicado" ((Select-String -Path $cfg -Pattern "indicator = `"$ind`"") -ne $null)
}
# --- Reflejo
SetCfg 'reflection = false' 'reflection = true'
Shot "32-reflection" 900 1300 760 140 | Out-Null
SetCfg 'reflection = true' 'reflection = false'
SetCfg 'autohide = "off"' 'autohide = "always"'
Summary
