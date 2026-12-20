param([switch]$ProbeFailureSummary)

. $PSScriptRoot\e2e.ps1

if ($ProbeFailureSummary) {
    Check 'probe FAIL' $false 'el código del proceso debe ser 1'
    Summary
    exit 99
}

$testPath = Join-Path ([IO.Path]::GetTempPath()) ("glassdock-e2e-state-{0}.json" -f [guid]::NewGuid())
$script:StateFile = $testPath
$checks = 0
function Assert([string]$name, [bool]$condition) {
    if (-not $condition) { throw "FAIL harness: $name" }
    $script:checks++
    Write-Output "[PASS] harness: $name"
}
function Assert-Throws([string]$name, [scriptblock]$action) {
    $threw = $false
    try { & $action } catch { $threw = $true }
    Assert $name $threw
}

try {
    $valid = @{ items = @(@{ name = 'Alpha'; path = 'alpha.exe' }); pill = @(1, 2, 30, 40); fullscreen = $false } | ConvertTo-Json -Depth 5
    Set-Content -LiteralPath $testPath -Value $valid -Encoding utf8
    $state = State 0 1500 5000
    Assert 'State acepta JSON fresco válido' ($state.items.Count -eq 1 -and $state.pill.Count -eq 4)
    Assert-Throws 'Item falla con cero coincidencias' { Item $state 'missing*' | Out-Null }
    Assert-Throws 'Item falla con múltiples coincidencias' {
        $duplicate = @{ items = @(@{ name='Alpha'; path='a.exe' }, @{ name='Alpine'; path='b.exe' }); pill=@(1,2,3,4) }
        Item $duplicate 'Al*' | Out-Null
    }
    Assert 'MaybeItem permite ausencia esperada' ($null -eq (MaybeItem $state 'missing*'))

    Set-Content -LiteralPath $testPath -Value '{' -Encoding utf8
    Assert-Throws 'State rechaza JSON mal formado con timeout' { State 0 250 5000 | Out-Null }

    Set-Content -LiteralPath $testPath -Value $valid -Encoding utf8
    (Get-Item -LiteralPath $testPath).LastWriteTimeUtc = [datetime]::UtcNow.AddMinutes(-1)
    Assert-Throws 'State rechaza JSON vencido con timeout' { State 0 250 500 | Out-Null }

    Remove-Item -LiteralPath $testPath -Force
    Assert-Throws 'State rechaza archivo inexistente con timeout' { State 0 250 5000 | Out-Null }
} finally {
    Remove-Item -LiteralPath $testPath -Force -ErrorAction SilentlyContinue
}

$shellPath = (Get-Process -Id $PID).Path
& $shellPath -NoProfile -ExecutionPolicy Bypass -File $PSCommandPath -ProbeFailureSummary 2>&1 | ForEach-Object { Write-Output $_ }
$summaryExit = $LASTEXITCODE
Assert 'Summary convierte FAIL en exit code 1' ($summaryExit -eq 1)
Write-Output "Resumen harness: $checks PASS / 0 FAIL"
