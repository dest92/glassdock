param(
    [Parameter(Mandatory = $true)][int]$ProcessId,
    [Parameter(Mandatory = $true)][ValidateSet('idle', 'hover', 'preview', 'reload')][string]$State,
    [ValidateRange(1, 3600)][int]$Samples = 30,
    [ValidateRange(100, 60000)][int]$IntervalMs = 1000,
    [string]$CsvPath = '.\glassdock-runtime.csv'
)

$ErrorActionPreference = 'Stop'
$identity = Get-Process -Id $ProcessId -ErrorAction Stop
$startTime = $identity.StartTime
$startTimeUtc = $startTime.ToUniversalTime().ToString('o')
$priorCpu = $identity.TotalProcessorTime.TotalMilliseconds
$priorAt = [DateTimeOffset]::UtcNow
$coreCount = [Math]::Max(1, [Environment]::ProcessorCount)
$rows = [System.Collections.Generic.List[object]]::new()

for ($i = 0; $i -lt $Samples; $i++) {
    if ($i -gt 0) { Start-Sleep -Milliseconds $IntervalMs }
    $process = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if (-not $process -or $process.StartTime -ne $startTime) {
        throw "GlassDock PID $ProcessId salió o fue reemplazado durante el muestreo."
    }
    $process.Refresh()
    $at = [DateTimeOffset]::UtcNow
    $cpu = $process.TotalProcessorTime.TotalMilliseconds
    $elapsed = ($at - $priorAt).TotalMilliseconds
    $ws = [int64]$process.WorkingSet64
    $private = [int64]$process.PrivateMemorySize64
    $peak = [int64]$process.PeakWorkingSet64
    $rows.Add([pscustomobject]@{
        TimestampUtc = $at.ToString('o')
        State = $State
        ProcessId = $ProcessId
        StartTimeUtc = $startTimeUtc
        Sample = $i + 1
        WorkingSetBytes = $ws
        WorkingSetMB = [Math]::Round($ws / 1e6, 6)
        PrivateBytes = $private
        PrivateMB = [Math]::Round($private / 1e6, 6)
        PeakWorkingSetBytes = $peak
        PeakWorkingSetMB = [Math]::Round($peak / 1e6, 6)
        CpuPercent = [Math]::Round((($cpu - $priorCpu) / [Math]::Max(1, $elapsed)) * 100 / $coreCount, 3)
    })
    $priorCpu = $cpu
    $priorAt = $at
}

$rows | Export-Csv -LiteralPath $CsvPath -NoTypeInformation -Encoding utf8
$summary = [pscustomobject]@{
    State = $State
    ProcessId = $ProcessId
    StartTimeUtc = $startTimeUtc
    Samples = $rows.Count
    WorkingSetMinBytes = [int64](($rows | Measure-Object WorkingSetBytes -Minimum).Minimum)
    WorkingSetMaxBytes = [int64](($rows | Measure-Object WorkingSetBytes -Maximum).Maximum)
    WorkingSetMaxMB = [Math]::Round((($rows | Measure-Object WorkingSetBytes -Maximum).Maximum) / 1e6, 6)
    PrivateMinBytes = [int64](($rows | Measure-Object PrivateBytes -Minimum).Minimum)
    PrivateMaxBytes = [int64](($rows | Measure-Object PrivateBytes -Maximum).Maximum)
    PrivateMaxMB = [Math]::Round((($rows | Measure-Object PrivateBytes -Maximum).Maximum) / 1e6, 6)
    PeakWorkingSetBytes = [int64](($rows | Measure-Object PeakWorkingSetBytes -Maximum).Maximum)
    PeakWorkingSetMB = [Math]::Round((($rows | Measure-Object PeakWorkingSetBytes -Maximum).Maximum) / 1e6, 6)
    SampledWorkingSetMaxBytes = [int64](($rows | Measure-Object WorkingSetBytes -Maximum).Maximum)
    CpuAvgPercent = [Math]::Round((($rows | Measure-Object CpuPercent -Average).Average), 3)
}
$summary | Format-List
Write-Host "CSV=$CsvPath"
