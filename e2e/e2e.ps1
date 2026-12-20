# Arnés E2E de GlassDock: mueve el mouse, hace clicks, saca capturas y lee el
# estado que vuelca el dock con GLASSDOCK_DEBUG=1 (%APPDATA%\GlassDock\state.json).
# Uso: . .\e2e\e2e.ps1   (dot-source) y después llamar las funciones.

Add-Type -AssemblyName System.Windows.Forms, System.Drawing
if (-not ("E2E.U" -as [type])) {
Add-Type -Namespace E2E -Name U -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, int data, UIntPtr extra);
[DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint f, UIntPtr extra);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowW(string c, IntPtr t);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT p);
public struct RECT { public int L, T, R, B; }
public struct POINT { public int X, Y; }
'@
}
[E2E.U]::SetProcessDPIAware() | Out-Null

$script:Shots = Join-Path $PSScriptRoot "shots"
New-Item -ItemType Directory -Force $script:Shots | Out-Null
$script:StateFile = Join-Path $env:APPDATA "GlassDock\state.json"
$script:Results = New-Object System.Collections.ArrayList
$script:Skipped = New-Object System.Collections.ArrayList
$script:StateMaxAgeMs = 10000
$script:DefaultTimeoutMs = 10000

function Fg { $s = New-Object Text.StringBuilder 256; [E2E.U]::GetClassName([E2E.U]::GetForegroundWindow(), $s, 256) | Out-Null; $s.ToString() }
function FgTitle { $s = New-Object Text.StringBuilder 256; [E2E.U]::GetWindowText([E2E.U]::GetForegroundWindow(), $s, 256) | Out-Null; $s.ToString() }
function Move-To([int]$x, [int]$y) { [E2E.U]::SetCursorPos($x, $y) | Out-Null }
function Glide([int]$x, [int]$y, [int]$steps = 12, [int]$ms = 8) {
    $p = New-Object E2E.U+POINT; [E2E.U]::GetCursorPos([ref]$p) | Out-Null
    for ($i = 1; $i -le $steps; $i++) {
        Move-To ([int]($p.X + ($x - $p.X) * $i / $steps)) ([int]($p.Y + ($y - $p.Y) * $i / $steps)); Start-Sleep -Milliseconds $ms
    }
}
function LDown { [E2E.U]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero) }
function LUp { [E2E.U]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero) }
function Click([int]$x, [int]$y) { Glide $x $y; Start-Sleep -Milliseconds 60; LDown; Start-Sleep -Milliseconds 60; LUp }
function RClick([int]$x, [int]$y) { Glide $x $y; Start-Sleep -Milliseconds 60; [E2E.U]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [E2E.U]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero) }
function MClick([int]$x, [int]$y) { Glide $x $y; Start-Sleep -Milliseconds 60; [E2E.U]::mouse_event(0x0020, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 60; [E2E.U]::mouse_event(0x0040, 0, 0, 0, [UIntPtr]::Zero) }
function Wheel([int]$delta) { [E2E.U]::mouse_event(0x0800, 0, 0, $delta, [UIntPtr]::Zero) }
function Key([byte]$vk) { [E2E.U]::keybd_event($vk, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 30; [E2E.U]::keybd_event($vk, 0, 2, [UIntPtr]::Zero) }
function Esc { Key 0x1B }

function Get-ScreenBounds($st = $null) {
    if ($st -and $st.pill -and $st.pill.Count -eq 4) {
        $center = New-Object System.Drawing.Point ([int]($st.pill[0] + $st.pill[2] / 2)), ([int]($st.pill[1] + $st.pill[3] / 2))
        return [System.Windows.Forms.Screen]::FromPoint($center).Bounds
    }
    return [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
}

function Shot([string]$name, [int]$x = -1, [int]$y = -1, [int]$w = -1, [int]$h = -1) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    if ($x -lt 0 -or $y -lt 0 -or $w -le 0 -or $h -le 0) {
        $st = State 0
        $b = Get-ScreenBounds $st
        $pill = $st.pill
        $x = [int]$pill[0] - $b.Left - 24; $y = [int]$pill[1] - $b.Top - 32
        $w = [int]$pill[2] + 48; $h = [int]$pill[3] + 64
    }
    # Las coordenadas explícitas históricas son relativas al origen de la pantalla primaria.
    $left = [Math]::Max($b.Left, $b.Left + $x)
    $top = [Math]::Max($b.Top, $b.Top + $y)
    $right = [Math]::Min($b.Right, $b.Left + $x + $w)
    $bottom = [Math]::Min($b.Bottom, $b.Top + $y + $h)
    if ($right -le $left -or $bottom -le $top) { throw "El recorte '$name' queda fuera de Screen.Bounds ($($b.Left),$($b.Top),$($b.Width),$($b.Height))." }
    $size = New-Object System.Drawing.Size ($right - $left), ($bottom - $top)
    $bmp = New-Object System.Drawing.Bitmap $size.Width, $size.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.CopyFromScreen($left, $top, 0, 0, $size)
        $path = Join-Path $script:Shots "$name.png"
        $bmp.Save($path)
        return $path
    } finally { $g.Dispose(); $bmp.Dispose() }
}

# Lee un estado JSON existente, bien formado, estable y reciente. El límite de edad
# evita reutilizar state.json de una instancia anterior si el dock no está activo.
function State([int]$waitMs = 400, [int]$timeoutMs = $script:DefaultTimeoutMs, [int]$maxAgeMs = $script:StateMaxAgeMs) {
    if ($waitMs -gt 0) { Start-Sleep -Milliseconds $waitMs }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $lastError = 'todavía no se pudo leer el estado'
    $lastWrite = [datetime]::MinValue
    $stableSince = [datetime]::UtcNow
    while ($clock.ElapsedMilliseconds -lt $timeoutMs) {
        if (-not (Test-Path -LiteralPath $script:StateFile -PathType Leaf)) {
            $lastError = "no existe $script:StateFile"
            Start-Sleep -Milliseconds 100
            continue
        }
        try {
            $info = Get-Item -LiteralPath $script:StateFile -ErrorAction Stop
            $ageMs = ([datetime]::UtcNow - $info.LastWriteTimeUtc).TotalMilliseconds
            if ($ageMs -lt -1000 -or $ageMs -gt $maxAgeMs) {
                $lastError = "estado vencido/futuro: edad $([int]$ageMs) ms (máximo $maxAgeMs ms)"
                Start-Sleep -Milliseconds 100
                continue
            }
            if ($info.LastWriteTimeUtc -ne $lastWrite) {
                $lastWrite = $info.LastWriteTimeUtc
                $stableSince = [datetime]::UtcNow
                Start-Sleep -Milliseconds 100
                continue
            }
            if (([datetime]::UtcNow - $stableSince).TotalMilliseconds -lt 150) {
                Start-Sleep -Milliseconds 50
                continue
            }
            $json = Get-Content -LiteralPath $script:StateFile -Raw -Encoding utf8 -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
            if ($null -eq $json -or $null -eq $json.items -or $null -eq $json.pill -or @($json.pill).Count -ne 4) {
                throw 'JSON válido pero faltan items o pill[4].'
            }
            foreach ($n in $json.pill) {
                $number = [double]$n
                if ([double]::IsNaN($number) -or [double]::IsInfinity($number)) { throw 'pill contiene coordenadas no finitas.' }
            }
            return $json
        } catch {
            $lastError = $_.Exception.Message
            Start-Sleep -Milliseconds 100
        }
    }
    throw "Timeout de State tras ${timeoutMs} ms: $lastError"
}

# Item exige una única coincidencia. Usar MaybeItem solo cuando la ausencia sea el resultado esperado.
function Item($st, [string]$like) {
    $matches = @($st.items | Where-Object { $_.name -like $like -or $_.path -like $like })
    if ($matches.Count -ne 1) { throw "Item '$like': se esperaba 1 coincidencia; encontradas $($matches.Count)." }
    return $matches[0]
}
function MaybeItem($st, [string]$like) {
    $matches = @($st.items | Where-Object { $_.name -like $like -or $_.path -like $like })
    if ($matches.Count -gt 1) { throw "MaybeItem '$like': coincidencia ambigua ($($matches.Count))." }
    if ($matches.Count -eq 0) { return $null }
    return $matches[0]
}

function Check([string]$name, [bool]$ok, [string]$detail = "") {
    $r = [pscustomobject]@{ Test = $name; OK = $ok; Detail = $detail }
    [void]$script:Results.Add($r)
    $mark = if ($ok) { "PASS" } else { "FAIL" }
    Write-Output ("[{0}] {1} {2}" -f $mark, $name, $detail)
}
function Skip([string]$name, [string]$reason) {
    [void]$script:Skipped.Add([pscustomobject]@{ Test = $name; Reason = $reason })
    Write-Output "[SKIP] $name $reason"
}

function Reveal([int]$timeoutMs = $script:DefaultTimeoutMs) {
    $st = State 0 $timeoutMs
    $b = Get-ScreenBounds $st
    $p = $st.pill
    $distances = @(
        @{ Edge='left'; Distance=[Math]::Abs([int]$p[0] - $b.Left) },
        @{ Edge='top'; Distance=[Math]::Abs([int]$p[1] - $b.Top) },
        @{ Edge='right'; Distance=[Math]::Abs($b.Right - ([int]$p[0] + [int]$p[2])) },
        @{ Edge='bottom'; Distance=[Math]::Abs($b.Bottom - ([int]$p[1] + [int]$p[3])) }
    )
    $edge = $distances | Sort-Object Distance | Select-Object -First 1
    $x = [int]($p[0] + $p[2] / 2); $y = [int]($p[1] + $p[3] / 2)
    switch ($edge.Edge) {
        'left' { $x = $b.Left; $y = [Math]::Min($b.Bottom - 1, [Math]::Max($b.Top, $y)) }
        'right' { $x = $b.Right - 1; $y = [Math]::Min($b.Bottom - 1, [Math]::Max($b.Top, $y)) }
        'top' { $y = $b.Top; $x = [Math]::Min($b.Right - 1, [Math]::Max($b.Left, $x)) }
        'bottom' { $y = $b.Bottom - 1; $x = [Math]::Min($b.Right - 1, [Math]::Max($b.Left, $x)) }
    }
    Move-To $x $y
    Start-Sleep -Milliseconds 700
    return (State 0 $timeoutMs)
}
function Away {
    $st = State 0
    $b = Get-ScreenBounds $st
    $x = [int]($b.Left + $b.Width / 2); $y = [int]($b.Top + $b.Height / 2)
    Glide $x $y
    Start-Sleep -Milliseconds 900
}
function WaitGame([int]$timeoutSec = 120) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ((Fg) -eq 'UnrealWindow') {
        if ($clock.Elapsed.TotalSeconds -ge $timeoutSec) { throw "Timeout esperando que termine la ventana Unreal (${timeoutSec}s)." }
        Start-Sleep -Seconds 2
    }
}
function Summary {
    $passed = @($script:Results | Where-Object { $_.OK }).Count
    $failed = @($script:Results | Where-Object { -not $_.OK })
    Write-Output "`nResumen E2E: $passed PASS / $($failed.Count) FAIL / $($script:Skipped.Count) SKIP / $($script:Results.Count) comprobaciones"
    if ($failed.Count -gt 0) { $failed | Format-Table Test, Detail -AutoSize | Out-String | Write-Output; exit 1 }
    exit 0
}

# Lleva el cursor hasta que el propio dock reporte hover sobre el ítem (índice por path).
function HoverTo([string]$like) {
    $st = State 200
    $clock = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt 25; $i++) {
        if ($clock.ElapsedMilliseconds -ge $script:DefaultTimeoutMs) { throw "Timeout de HoverTo '$like'." }
        $it = Item $st $like
        $idx = 0
        while ($idx -lt $st.items.Count -and $st.items[$idx].path -ne $it.path) { $idx++ }
        if ($idx -ge $st.items.Count) { throw "Item '$like' desapareció del estado durante el hover." }
        $it = $st.items[$idx]
        if ($st.hover_idx -eq $idx -and [math]::Abs($it.x - $st.mouse[0]) -lt ($it.size / 3)) { return $it }
        Move-To $it.x $it.y
        $st = State 250
    }
    throw "Timeout de HoverTo '$like': el dock no reportó hover dentro del plazo."
}
function ClickItem([string]$like) { $it = HoverTo $like; if ($it) { $p = New-Object E2E.U+POINT; [E2E.U]::GetCursorPos([ref]$p) | Out-Null; Click $p.X $p.Y }; $it }
