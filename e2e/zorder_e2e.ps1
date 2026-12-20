. $PSScriptRoot\e2e.ps1
# E2E de z-order/foco de las ventanas propias + desanclar desde el menú.
if (-not ("E2E.Z" -as [type])) {
Add-Type -Namespace E2E -Name Z -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, IntPtr t);
'@
}
function Hw([string]$cls) { [E2E.Z]::FindWindowW($cls, [IntPtr]::Zero) }
# ¿a está por encima de b?
function Above([IntPtr]$a, [IntPtr]$b) { $h = [E2E.Z]::GetWindow($b, 3); for ($i = 0; $i -lt 5000 -and $h -ne [IntPtr]::Zero; $i++) { if ($h -eq $a) { return $true }; $h = [E2E.Z]::GetWindow($h, 3) }; $false }
function Visible([string]$cls) { $h = Hw $cls; $h -ne [IntPtr]::Zero -and [E2E.U]::IsWindowVisible($h) }
function Chord([byte[]]$keys) { foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 }; Start-Sleep -Milliseconds 100; [array]::Reverse($keys); foreach ($k in $keys) { [E2E.U]::keybd_event($k, 0, 2, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40 } }
function Downs([int]$n) { for ($i = 0; $i -lt $n; $i++) { Key 0x28; Start-Sleep -Milliseconds 60 } }
$cfg = "$env:APPDATA\GlassDock\config.toml"
function MenuUp { Visible "GlassDockMenu" }
function MenuPick([string]$like) {
    $rows = Get-Content "$env:APPDATA\GlassDock\menu.json" -Raw -Encoding utf8 | ConvertFrom-Json
    $r = $rows | Where-Object { $_.label -like $like -and $_.enabled } | Select-Object -First 1
    if (-not $r) { Write-Output "  (no hay fila '$like': $(($rows.label) -join ' | '))"; Esc; return }
    Click $r.x $r.y
}
# Punto vacío del vidrio: a la derecha del último ícono, con estado fresco.
function EmptySpot {
    $st = Reveal
    $last = $st.items | Sort-Object x | Select-Object -Last 1
    HoverTo $last.path | Out-Null
    for ($k = 0; $k -lt 4; $k++) {
        $st = State 250; $l = $st.items | Sort-Object x | Select-Object -Last 1
        $x = [int](($l.x + $l.size / 2 + $st.pill[0] + $st.pill[2]) / 2); $y = [int]$l.y
        Glide $x $y; $st = State 250
        if ($st.hover_idx -eq $null -and -not $st.hidden) { break }
    }
    $x, $y
}
function DockMenu { $p = EmptySpot; RClick $p[0] $p[1]; Start-Sleep -Milliseconds 700; MenuUp }
function ItemMenu([string]$like) { $st = Reveal; $it = HoverTo $like; if (-not $it) { return $false }; $q = New-Object E2E.U+POINT; [E2E.U]::GetCursorPos([ref]$q) | Out-Null; RClick $q.X $q.Y; Start-Sleep -Milliseconds 700; MenuUp }

WaitGame
# ---------- desanclar desde el menú
Stop-Process -Name CalculatorApp -ErrorAction SilentlyContinue
Start-Process calc.exe; Start-Sleep -Seconds 3
Check "Calculadora aparece en el dock" ((Item (State 300) "*Calcula*") -ne $null)
$ok = ItemMenu "*Calcula*"
Check "menú de la Calculadora abre" $ok
if ($ok) { Shot "z00-pin-menu" 0 600 2560 840 | Out-Null; MenuPick "Mantener*"; Start-Sleep -Milliseconds 900 }
Check "Mantener en el dock la ancla" ((Item (State 300) "*Calcula*").pinned -eq $true)
Stop-Process -Name CalculatorApp -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2
Check "sigue anclada tras cerrarla" ((Item (State 300) "*Calcula*") -ne $null)
$ok = ItemMenu "*Calcula*"
Check "menú de la Calculadora cerrada abre" $ok
if ($ok) { Shot "z01-unpin-menu" 0 600 2560 840 | Out-Null; MenuPick "Quitar*"; Start-Sleep -Milliseconds 1500 }
Check "Quitar del dock la saca" ((MaybeItem (State 300) "*Calcula*") -eq $null)
Check "y se borra del config" (-not (Select-String -Path $cfg -Pattern "Calculator" -Quiet))
Shot "z02-unpinned" | Out-Null
Away

# ---------- z-order con una app normal en primer plano
Start-Process notepad.exe; Start-Sleep -Seconds 2
$np = [E2E.U]::GetForegroundWindow()
$dock = Hw "GlassDock"; $tray = Hw "Shell_TrayWnd"
$st = Reveal; Start-Sleep -Milliseconds 400
Check "dock encima de la taskbar al aparecer" (Above $dock $tray)
Check "dock encima de Notepad" (Above $dock $np)
Shot "z10-dock-over-taskbar" | Out-Null

DockMenu | Out-Null
$m = Hw "GlassDockMenu"
Check "menú visible y con foco" ((Visible "GlassDockMenu") -and (Fg) -eq "GlassDockMenu") ("fg=" + (Fg))
Check "menú encima del dock" (Above $m $dock)
Shot "z11-menu" 0 600 2560 840 | Out-Null
Esc; Start-Sleep -Milliseconds 500

$st = Reveal
$it = HoverTo "*explorer.exe"
Start-Sleep -Milliseconds 1200
$pv = Hw "GlassDockPreview"
if ((Item (State 200) "*explorer.exe").windows -gt 0) {
    Check "preview visible" ([E2E.U]::IsWindowVisible($pv))
    Check "preview encima del dock y de Notepad" ((Above $pv $dock) -and (Above $pv $np))
    Shot "z12-preview" 0 600 2560 840 | Out-Null
}
Away

# Launchpad
Chord @(0x11, 0x12, 0x41); Start-Sleep -Milliseconds 1200
Check "Launchpad con foco" ((Fg) -eq "GlassDockLaunchpad") ("fg=" + (Fg))
Check "Launchpad encima de Notepad" (Above (Hw "GlassDockLaunchpad") $np)
Shot "z13-launchpad" 0 0 2560 1440 | Out-Null
Esc; Start-Sleep -Milliseconds 700
Check "Esc cierra el Launchpad" (-not (Visible "GlassDockLaunchpad"))

# Configuración desde el menú del dock (primer ítem)
DockMenu | Out-Null
MenuPick "Configuraci*"; Start-Sleep -Milliseconds 1500
$sw = Hw "GlassDockSettings"
Check "Configuración con foco" ((Fg) -eq "GlassDockSettings") ("fg=" + (Fg))
Check "Configuración encima de Notepad" (Above $sw $np)
Shot "z14-settings" 0 0 2560 1440 | Out-Null
# otra app toma el foco y se vuelve a abrir: tiene que volver al frente
Click 1280 60; Start-Sleep -Milliseconds 500
DockMenu | Out-Null
MenuPick "Configuraci*"; Start-Sleep -Milliseconds 1000
Check "reabrir Configuración la trae al frente" ((Fg) -eq "GlassDockSettings") ("fg=" + (Fg))
Chord @(0x12, 0x73); Start-Sleep -Milliseconds 800
Check "Alt+F4 cierra Configuración" (-not (Visible "GlassDockSettings"))

# Pila de Descargas
$st = Reveal
$it = ClickItem "*stack*"
Start-Sleep -Milliseconds 1000
Check "pila con foco" ((Fg) -eq "GlassDockStack") ("fg=" + (Fg))
if (Visible "GlassDockStack") { Check "pila encima del dock" (Above (Hw "GlassDockStack") $dock); Shot "z15-stack" 0 400 2560 1040 | Out-Null }
Esc; Start-Sleep -Milliseconds 500
Away
Stop-Process -Id ((Get-Process notepad | Sort-Object StartTime | Select-Object -Last 1).Id) -ErrorAction SilentlyContinue
Summary
