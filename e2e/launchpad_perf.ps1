param(
    [ValidateRange(1, 120)][int]$WarmOpens = 30,
    [ValidateRange(0, 60000)][int]$IconReadyTimeoutMs = 5000,
    [string]$ExecutablePath = (Join-Path $PSScriptRoot '..\target\lp4\release\glassdock.exe'),
    [string]$CsvPath = (Join-Path $PSScriptRoot 'launchpad-perf.csv'),
    [switch]$SelfTest
)

$ErrorActionPreference = 'Stop'
$culture = [Globalization.CultureInfo]::InvariantCulture

function Convert-DebugDurationToMs([string]$Value, [string]$Unit) {
    $number = [double]::Parse($Value, $culture)
    switch -Regex ($Unit) {
        '^ns$' { return $number / 1000000.0 }
        '^(µs|us)$' { return $number / 1000.0 }
        '^ms$' { return $number }
        '^s$' { return $number * 1000.0 }
        default { throw "Unidad de duración desconocida: '$Unit'." }
    }
}

function Parse-LaunchpadLog([string[]]$Lines) {
    $panels = New-Object 'System.Collections.Generic.List[object]'
    $iconsReady = New-Object 'System.Collections.Generic.List[object]'
    $duration = '(?<value>\d+(?:\.\d+)?)(?<unit>ns|µs|us|ms|s)'
    foreach ($line in $Lines) {
        $panelPattern = "apps:\s*índice\s+$duration,\s*panel\s+$duration\s+\((?<apps>\d+) apps, (?<cells>\d+) celdas colgadas\)"
        $panelMatch = [regex]::Match($line, $panelPattern)
        if ($panelMatch.Success) {
            $matches = [regex]::Matches($line, $duration)
            if ($matches.Count -lt 2) { continue }
            $panelMs = Convert-DebugDurationToMs $matches[1].Groups['value'].Value $matches[1].Groups['unit'].Value
            $indexMs = Convert-DebugDurationToMs $matches[0].Groups['value'].Value $matches[0].Groups['unit'].Value
            $panels.Add([pscustomobject]@{
                IndexMs = $indexMs
                PanelMs = $panelMs
                Apps = [int]$panelMatch.Groups['apps'].Value
                Cells = [int]$panelMatch.Groups['cells'].Value
                Raw = $line
            })
        }
        $readyPattern = "launchpad:\s*iconos visibles listos\s+$duration\s+\((?<ready>\d+)\/(?<total>\d+)\)"
        $readyMatch = [regex]::Match($line, $readyPattern)
        if ($readyMatch.Success) {
            $ready = [int]$readyMatch.Groups['ready'].Value
            $total = [int]$readyMatch.Groups['total'].Value
            if ($total -gt 0 -and $ready -eq $total) {
                $iconMatch = [regex]::Match($line, $duration)
                $iconsReady.Add([pscustomobject]@{
                    Milliseconds = Convert-DebugDurationToMs $iconMatch.Groups['value'].Value $iconMatch.Groups['unit'].Value
                    Ready = $ready
                    Total = $total
                    Raw = $line
                })
            }
        }
    }
    return [pscustomobject]@{ Panels = $panels.ToArray(); IconsReady = $iconsReady.ToArray() }
}

function Get-NearestRankStats([double[]]$Values) {
    if (-not $Values -or $Values.Count -eq 0) { throw 'No hay muestras de latencia.' }
    $sorted = @($Values | Sort-Object)
    $p50Index = [Math]::Max(0, [int][Math]::Ceiling(0.50 * $sorted.Count) - 1)
    $p95Index = [Math]::Max(0, [int][Math]::Ceiling(0.95 * $sorted.Count) - 1)
    return [pscustomobject]@{
        Count = $sorted.Count
        P50 = [double]$sorted[$p50Index]
        P95 = [double]$sorted[$p95Index]
        Max = [double]$sorted[-1]
        Method = 'nearest-rank'
    }
}

function Test-LatencySla([double]$ColdMs, [double[]]$WarmMs) {
    $warmStats = Get-NearestRankStats $WarmMs
    return [pscustomobject]@{
        ColdPass = ($ColdMs -lt 100.0)
        WarmPass = ($warmStats.P95 -lt 50.0)
        ColdMs = $ColdMs
        Warm = $warmStats
    }
}

function Assert-SelfTest([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "LP4 SELFTEST FAIL: $Message" }
}

function Invoke-SelfTest {
    $fixture = @(
        'apps: índice 1.25ms, panel 90ms (228 apps, 42 celdas colgadas)',
        'apps: índice 0.2ms, panel 10ms (228 apps, 42 celdas colgadas)',
        'apps: índice 0.2ms, panel 20ms (228 apps, 42 celdas colgadas)',
        'apps: índice 0.2ms, panel 30ms (228 apps, 42 celdas colgadas)',
        'apps: índice 0.2ms, panel 40ms (228 apps, 42 celdas colgadas)',
        'apps: índice 0.2ms, panel 45ms (228 apps, 42 celdas colgadas)',
        'launchpad: iconos visibles listos 75ms (42/42)'
    )
    $parsed = Parse-LaunchpadLog $fixture
    Assert-SelfTest ($parsed.Panels.Count -eq 6) 'debe parsear las seis duraciones de panel'
    Assert-SelfTest ($parsed.Panels[0].IndexMs -eq 1.25 -and $parsed.Panels[0].PanelMs -eq 90) 'debe convertir duraciones de índice/panel a milisegundos'
    Assert-SelfTest ($parsed.Panels[0].Apps -eq 228 -and $parsed.Panels[0].Cells -eq 42) 'debe parsear conteos del panel'
    Assert-SelfTest ($parsed.IconsReady.Count -eq 1 -and $parsed.IconsReady[0].Milliseconds -eq 75) 'debe parsear el evento de todos los iconos listos'

    $warm = [double[]]@(10, 20, 30, 40, 45)
    $stats = Get-NearestRankStats $warm
    Assert-SelfTest ($stats.P50 -eq 30 -and $stats.P95 -eq 45 -and $stats.Max -eq 45) 'p50/p95/max deben usar nearest-rank'
    $pass = Test-LatencySla 90 $warm
    Assert-SelfTest ($pass.ColdPass -and $pass.WarmPass) '90ms fría y p95 45ms deben pasar los límites estrictos'
    $fail = Test-LatencySla 100 ([double[]]@(10, 20, 30, 40, 50))
    Assert-SelfTest (-not $fail.ColdPass -and -not $fail.WarmPass) '100ms fría y p95 50ms deben fallar los límites estrictos'
    $withoutIcons = Parse-LaunchpadLog @('apps: índice 1ms, panel 2ms (1 apps, 1 celdas colgadas)')
    Assert-SelfTest ($withoutIcons.IconsReady.Count -eq 0) 'sin evento de readiness debe quedar no medible'
    Write-Output 'LP4 SELFTEST PASS (parsing, nearest-rank, umbrales y evento ausente)'
}

if ($SelfTest) {
    Invoke-SelfTest
    exit 0
}

if ($WarmOpens -lt 30) {
    Write-Warning "WarmOpens=$WarmOpens; el SLA p95 es más representativo con el default de 30."
}

. (Join-Path $PSScriptRoot 'e2e.ps1')

function Test-ForegroundFullscreen {
    $handle = [E2E.U]::GetForegroundWindow()
    if ($handle -eq [IntPtr]::Zero) { return $false }
    $className = New-Object Text.StringBuilder 256
    [void][E2E.U]::GetClassName($handle, $className, 256)
    if ($className.ToString().StartsWith('GlassDock')) { return $false }
    if ($className.ToString() -in @('Progman', 'WorkerW', 'Shell_TrayWnd', 'Shell_SecondaryTrayWnd')) { return $false }
    $rect = New-Object E2E.U+RECT
    if (-not [E2E.U]::GetWindowRect($handle, [ref]$rect)) { return $false }
    foreach ($screen in [System.Windows.Forms.Screen]::AllScreens) {
        $bounds = $screen.Bounds
        if ([Math]::Abs($rect.L - $bounds.Left) -le 2 -and [Math]::Abs($rect.T - $bounds.Top) -le 2 -and
            [Math]::Abs($rect.R - $bounds.Right) -le 2 -and [Math]::Abs($rect.B - $bounds.Bottom) -le 2) {
            return $true
        }
    }
    return $false
}

function Send-LaunchpadHotkey {
    # Ctrl+Alt+A es el acceso de Launchpad configurado por GlassDock; no mueve el cursor.
    [E2E.U]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    [E2E.U]::keybd_event(0x12, 0, 0, [UIntPtr]::Zero)
    [E2E.U]::keybd_event(0x41, 0, 0, [UIntPtr]::Zero)
    [E2E.U]::keybd_event(0x41, 0, 2, [UIntPtr]::Zero)
    [E2E.U]::keybd_event(0x12, 0, 2, [UIntPtr]::Zero)
    [E2E.U]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
}

function Get-LogLines([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return ,@() }
    return ,([IO.File]::ReadAllLines($Path))
}

function Wait-PanelEvent([string]$LogPath, [int]$BeforeLineCount, [Diagnostics.Process]$Process, [int]$TimeoutMs = 30000) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $TimeoutMs) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "GlassDock terminó inesperadamente (exit $($Process.ExitCode))." }
        $lines = Get-LogLines $LogPath
        if ($lines.Count -gt $BeforeLineCount) {
            $newLines = @($lines | Select-Object -Skip $BeforeLineCount)
            $parsed = Parse-LaunchpadLog $newLines
            if ($parsed.Panels.Count -gt 0) { return $parsed.Panels[-1] }
        }
        Start-Sleep -Milliseconds 10
    }
    throw "No apareció un evento 'apps: índice ..., panel ...' en debug.log tras ${TimeoutMs}ms."
}

function Wait-LaunchpadVisible([string]$Path, [Diagnostics.Process]$Process, [int]$TimeoutMs = 5000) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $TimeoutMs) {
        $Process.Refresh()
        if ($Process.HasExited) { throw 'GlassDock terminó mientras abría Launchpad.' }
        if (Test-Path -LiteralPath $Path -PathType Leaf) { return }
        Start-Sleep -Milliseconds 10
    }
    throw "Launchpad no produjo su estado de depuración en ${TimeoutMs}ms."
}

function Wait-LaunchpadClosed([string]$Path, [int]$TimeoutMs = 5000) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $TimeoutMs) {
        if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return }
        Start-Sleep -Milliseconds 10
    }
    throw "Launchpad no cerró dentro de ${TimeoutMs}ms."
}

function Wait-IconReadyEvent([string]$LogPath, [int]$BeforeLineCount, [Diagnostics.Process]$Process, [int]$TimeoutMs) {
    if ($TimeoutMs -le 0) { return $null }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ($clock.ElapsedMilliseconds -lt $TimeoutMs) {
        $Process.Refresh()
        if ($Process.HasExited) { throw 'GlassDock terminó mientras esperaba los iconos visibles.' }
        $lines = Get-LogLines $LogPath
        if ($lines.Count -gt $BeforeLineCount) {
            $newLines = @($lines | Select-Object -Skip $BeforeLineCount)
            $parsed = Parse-LaunchpadLog $newLines
            if ($parsed.IconsReady.Count -gt 0) { return $parsed.IconsReady[-1] }
        }
        Start-Sleep -Milliseconds 20
    }
    return $null
}

function Get-MemorySnapshot([Diagnostics.Process]$Process, [datetime]$ExpectedStartTime) {
    $Process.Refresh()
    if ($Process.HasExited -or $Process.StartTime -ne $ExpectedStartTime) { throw 'PID de GlassDock salió o fue reemplazado durante la medición.' }
    return [pscustomobject]@{
        ProcessId = $Process.Id
        StartTime = $ExpectedStartTime.ToUniversalTime().ToString('o')
        WorkingSetBytes = [int64]$Process.WorkingSet64
        PrivateBytes = [int64]$Process.PrivateMemorySize64
    }
}

function Press-EscapeAndWait([string]$LaunchpadStatePath) {
    Key 0x1B
    Wait-LaunchpadClosed $LaunchpadStatePath
}

try {
    if (Test-ForegroundFullscreen) {
        Skip 'Launchpad performance' 'hay una ventana fullscreen en primer plano; no se envió ninguna tecla ni se movió el cursor.'
        Summary
    }

    $exe = (Resolve-Path -LiteralPath $ExecutablePath -ErrorAction Stop).Path
    $existing = @(Get-Process -Name 'glassdock' -ErrorAction SilentlyContinue)
    if ($existing.Count -gt 0) {
        throw 'Cerrá GlassDock antes de la medición fría. El arnés no cierra procesos que no inició.'
    }

    $appDir = Join-Path $env:APPDATA 'GlassDock'
    $logPath = Join-Path $appDir 'debug.log'
    $dockStatePath = Join-Path $appDir 'state.json'
    $launchpadStatePath = Join-Path $appDir 'launchpad.json'
    $oldDockStateWrite = if (Test-Path -LiteralPath $dockStatePath) { (Get-Item -LiteralPath $dockStatePath).LastWriteTimeUtc } else { [datetime]::MinValue }
    $logStartLines = (Get-LogLines $logPath).Count

    $startInfo = New-Object Diagnostics.ProcessStartInfo
    $startInfo.FileName = $exe
    $startInfo.WorkingDirectory = Split-Path -Parent $exe
    $startInfo.UseShellExecute = $false
    $startInfo.EnvironmentVariables['GLASSDOCK_DEBUG'] = '1'
    $process = [Diagnostics.Process]::Start($startInfo)
    $process.Refresh()
    $expectedStartTime = $process.StartTime
    $readyClock = [Diagnostics.Stopwatch]::StartNew()
    while ($readyClock.Elapsed.TotalSeconds -lt 30) {
        $process.Refresh()
        if ($process.HasExited) { throw "GlassDock salió al iniciar (exit $($process.ExitCode))." }
        if (Test-Path -LiteralPath $dockStatePath) {
            $stateWrite = (Get-Item -LiteralPath $dockStatePath).LastWriteTimeUtc
            if ($stateWrite -gt $oldDockStateWrite) { break }
        }
        Start-Sleep -Milliseconds 50
    }
    if (-not (Test-Path -LiteralPath $dockStatePath) -or (Get-Item -LiteralPath $dockStatePath).LastWriteTimeUtc -le $oldDockStateWrite) {
        throw 'GlassDock no escribió un state.json nuevo en 30s; el proceso puede no tener GLASSDOCK_DEBUG activo.'
    }
    $null = State 0 5000
    $before = Get-MemorySnapshot $process $expectedStartTime

    if (Test-ForegroundFullscreen) {
        Skip 'Launchpad performance' 'apareció una ventana fullscreen antes de la apertura fría; no se envió ninguna tecla ni se movió el cursor.'
        Summary
    }
    $coldBeforeLines = (Get-LogLines $logPath).Count
    $coldClock = [Diagnostics.Stopwatch]::StartNew()
    Send-LaunchpadHotkey
    $coldPanel = Wait-PanelEvent $logPath $coldBeforeLines $process
    $coldClock.Stop()
    Wait-LaunchpadVisible $launchpadStatePath $process
    $coldEndToEndMs = $coldClock.Elapsed.TotalMilliseconds
    $coldIcons = Wait-IconReadyEvent $logPath $coldBeforeLines $process $IconReadyTimeoutMs
    $iconReadyLoggingAvailable = $null -ne $coldIcons
    Press-EscapeAndWait $launchpadStatePath

    $rows = New-Object 'System.Collections.Generic.List[object]'
    $coldReadyMs = if ($coldIcons) { $coldIcons.Milliseconds } else { $null }
    $rows.Add([pscustomobject]@{ Kind = 'cold'; Index = 0; PanelMs = $coldPanel.PanelMs; EndToEndMs = $coldEndToEndMs; VisibleIconsReadyMs = $coldReadyMs })
    $warmValues = New-Object 'System.Collections.Generic.List[double]'
    $skippedForFullscreen = $false
    for ($i = 1; $i -le $WarmOpens; $i++) {
        if (Test-ForegroundFullscreen) {
            Skip 'Warm Launchpad' "pantalla completa detectada antes de la apertura $i; no se envió ninguna tecla ni se movió el cursor."
            $skippedForFullscreen = $true
            break
        }
        $beforeLines = (Get-LogLines $logPath).Count
        $clock = [Diagnostics.Stopwatch]::StartNew()
        Send-LaunchpadHotkey
        $panel = Wait-PanelEvent $logPath $beforeLines $process
        $clock.Stop()
        Wait-LaunchpadVisible $launchpadStatePath $process
        $e2eMs = $clock.Elapsed.TotalMilliseconds
        $warmValues.Add([double]$panel.PanelMs)
        $icons = if ($iconReadyLoggingAvailable) { Wait-IconReadyEvent $logPath $beforeLines $process $IconReadyTimeoutMs } else { $null }
        $readyMs = if ($icons) { $icons.Milliseconds } else { $null }
        $rows.Add([pscustomobject]@{ Kind = 'warm'; Index = $i; PanelMs = $panel.PanelMs; EndToEndMs = $e2eMs; VisibleIconsReadyMs = $readyMs })
        Press-EscapeAndWait $launchpadStatePath
    }

    $after = Get-MemorySnapshot $process $expectedStartTime
    $allLines = @(Get-LogLines $logPath | Select-Object -Skip $logStartLines)
    $events = Parse-LaunchpadLog $allLines
    $readySamples = @($rows | Where-Object { $null -ne $_.VisibleIconsReadyMs } | ForEach-Object { [double]$_.VisibleIconsReadyMs })
    if ($readySamples.Count -gt 0) {
        $iconStats = Get-NearestRankStats ([double[]]$readySamples)
        Write-Output ("Íconos visibles listos: {0} evento(s); p50={1:N3}ms p95={2:N3}ms max={3:N3}ms" -f $events.IconsReady.Count, $iconStats.P50, $iconStats.P95, $iconStats.Max)
    } else {
        Write-Output 'Íconos visibles listos: no medible; debug.log no contiene el evento de readiness.'
    }

    $warmStats = if ($warmValues.Count -gt 0) { Get-NearestRankStats ([double[]]$warmValues.ToArray()) } else { $null }
    Write-Output ("Primer panel frío (proxy de primer frame desde Launchpad::new): {0:N3}ms; hotkey→log {1:N3}ms" -f $coldPanel.PanelMs, $coldEndToEndMs)
    if ($warmStats) {
        Write-Output ("Panel cálido (nearest-rank, n={0}): p50={1:N3}ms p95={2:N3}ms max={3:N3}ms" -f $warmStats.Count, $warmStats.P50, $warmStats.P95, $warmStats.Max)
    }
    Write-Output 'WorkingSet/private (bytes; decimal MB = bytes / 1e6):'
    Write-Output ("antes={0}/{1}; después={2}/{3}; PID={4}" -f $before.WorkingSetBytes, $before.PrivateBytes, $after.WorkingSetBytes, $after.PrivateBytes, $after.ProcessId)
    $rows | Export-Csv -LiteralPath $CsvPath -NoTypeInformation -Encoding utf8
    Write-Output "CSV=$CsvPath"
    Write-Output "GlassDock quedó abierto con PID $($process.Id); cerralo normalmente cuando termines."

    if (-not $skippedForFullscreen) {
        if ($warmValues.Count -ne $WarmOpens) { throw "Se midieron $($warmValues.Count) de $WarmOpens aperturas cálidas." }
        $assessment = Test-LatencySla $coldPanel.PanelMs ([double[]]$warmValues.ToArray())
        Check 'fría <100 ms' $assessment.ColdPass ("{0:N3}ms" -f $assessment.ColdMs)
        Check 'cálida p95 <50 ms' $assessment.WarmPass ("p95={0:N3}ms, n={1}" -f $assessment.Warm.P95, $assessment.Warm.Count)
        Summary
    }
    Write-Output "Medición parcial por fullscreen: $($warmValues.Count)/$WarmOpens cálidas; umbrales no evaluados."
    exit 0
} catch {
    Write-Error $_
    exit 1
}
