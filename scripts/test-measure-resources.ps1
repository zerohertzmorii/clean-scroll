#requires -Version 5.1
# Collector integration smoke. It never launches Clean Scroll or installs a hook.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('CleanScroll-collector-' + [Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($root)
$child = $null
try {
    $shell = (Get-Process -Id $PID).Path
    $child = Start-Process -FilePath $shell -ArgumentList @('-NoProfile', '-NonInteractive', '-Command', 'Start-Sleep -Seconds 60') -PassThru
    $script = Join-Path $PSScriptRoot 'measure-resources.ps1'
    $path = Join-Path $root 'sample.json'
    $hash = (Get-FileHash -LiteralPath $shell -Algorithm SHA256).Hash
    & $script -ProcessId $child.Id -Label 'collector-smoke' -Scenario 'sleeping-powershell' `
        -OutputPath $path -DurationSeconds 1 -WarmupSeconds 0 -IntervalMilliseconds 250 -ExpectedSha256 $hash | Out-Null
    $report = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
    if ($report.status -ne 'completed' -or $report.samples.Count -lt 2 -or $report.target.sha256 -ne $hash) {
        throw 'Collector did not produce the expected identity and complete samples.'
    }
    if ($null -eq $report.summary.cpu_delta_ms -or $report.summary.cpu_delta_ms -lt 0 -or
        $report.summary.observed_duration_ms -lt 1000 -or $report.summary.counters.private_bytes.first -le 0 -or
        $report.summary.counters.working_set_bytes.first -le 0 -or $report.summary.counters.handles.first -le 0) {
        throw 'Required native counters are missing or invalid.'
    }
    $before = [IO.File]::ReadAllBytes($path)
    $rejected = $false
    try { & $script -ProcessId $child.Id -Label 'collision' -Scenario 'smoke' -OutputPath $path -DurationSeconds 1 -WarmupSeconds 0 | Out-Null }
    catch { $rejected = $true }
    if (-not $rejected -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -ne [Convert]::ToBase64String($before)) {
        throw 'Collector overwrote an existing report.'
    }
    $badPath = Join-Path $root 'wrong-hash.json'
    $rejected = $false
    try { & $script -ProcessId $child.Id -Label 'wrong-hash' -Scenario 'smoke' -OutputPath $badPath -DurationSeconds 1 -WarmupSeconds 0 -ExpectedSha256 ('0' * 64) | Out-Null }
    catch { $rejected = $true }
    if (-not $rejected -or (Test-Path -LiteralPath $badPath)) { throw 'Wrong executable hash was not rejected before collection.' }
    Write-Output 'Resource collector smoke passed: samples, identity, hash rejection, no overwrite.'
}
finally {
    if ($null -ne $child) {
        if (-not $child.HasExited) { $child.Kill(); $child.WaitForExit() }
        $child.Dispose()
    }
    if (Test-Path -LiteralPath $root) { Remove-Item -LiteralPath $root -Recurse -Force }
}
