param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('smoke', 'harness', 'settings', 'batchA', 'batchB', 'docklets', 'keyboard', 'launchpad', 'menu', 'misc', 'phase2', 'zorder')]
    [string[]]$Scenario
)

$ErrorActionPreference = 'Stop'
$scenarioFiles = @{
    smoke = 'smoke_e2e.ps1'
    harness = 'harness-selftest.ps1'
    settings = 'settings_e2e.ps1'
    batchA = 'batchA_e2e.ps1'
    batchB = 'batchB_e2e.ps1'
    docklets = 'docklets_e2e.ps1'
    keyboard = 'keyboard_e2e.ps1'
    launchpad = 'launchpad_e2e.ps1'
    menu = 'menu_e2e.ps1'
    misc = 'misc_e2e.ps1'
    phase2 = 'phase2_e2e.ps1'
    zorder = 'zorder_e2e.ps1'
}
$shellPath = (Get-Process -Id $PID).Path
$script:RunResults = New-Object System.Collections.ArrayList

foreach ($name in $Scenario) {
    $file = Join-Path $PSScriptRoot $scenarioFiles[$name]
    if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { throw "No existe el escenario '$name': $file" }
    Write-Output "=== Escenario $name ==="
    & $shellPath -NoProfile -ExecutionPolicy Bypass -File $file 2>&1 | ForEach-Object { Write-Output $_ }
    $code = $LASTEXITCODE
    $ok = ($code -eq 0)
    [void]$script:RunResults.Add([pscustomobject]@{ Scenario = $name; OK = $ok; ExitCode = $code })
    $mark = if ($ok) { 'PASS' } else { 'FAIL' }
    Write-Output "[$mark] escenario $name (exit=$code)"
}

$passed = @($script:RunResults | Where-Object OK).Count
$failed = @($script:RunResults | Where-Object { -not $_.OK })
Write-Output "`nResumen runner: $passed PASS / $($failed.Count) FAIL / $($script:RunResults.Count) escenarios"
if ($failed.Count -gt 0) { $failed | Format-Table Scenario, ExitCode -AutoSize | Out-String | Write-Output; exit 1 }
exit 0
