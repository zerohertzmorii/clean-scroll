#requires -Version 5.1
<#
.SYNOPSIS
Read-only resource sampling for one already-running Windows process.
.DESCRIPTION
Does not start/stop the target, change its settings, or generate input. Use the same
artifact, settings and workload when comparing runs. The JSON includes raw samples;
its completed status means collection completed, not that an application test passed.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidateRange(1, 2147483647)][int]$ProcessId,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][string]$Scenario,
    [Parameter(Mandatory = $true)][string]$OutputPath,
    [ValidateRange(1, 3600)][int]$DurationSeconds = 60,
    [ValidateRange(0, 600)][int]$WarmupSeconds = 30,
    [ValidateRange(250, 10000)][int]$IntervalMilliseconds = 1000,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256,
    [string]$Settings = 'not recorded',
    [string]$Notes = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Resource collection requires Windows.'
}
$destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
if ([IO.Path]::GetExtension($destination) -ne '.json') { throw 'OutputPath must end in .json.' }
if (Test-Path -LiteralPath $destination) { throw "Refusing to overwrite: $destination" }
if (-not (Test-Path -LiteralPath ([IO.Path]::GetDirectoryName($destination)) -PathType Container)) {
    throw 'Create the output directory before collecting.'
}

if ($null -eq ('CleanScroll.ResourceCounters' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
namespace CleanScroll {
    public static class ResourceCounters {
        [DllImport("user32.dll", SetLastError = true)]
        private static extern uint GetGuiResources(IntPtr process, uint flags);
        [DllImport("kernel32.dll")]
        private static extern void SetLastError(uint error);
        public static uint Read(IntPtr process, uint flags) {
            SetLastError(0);
            uint value = GetGuiResources(process, flags);
            int error = Marshal.GetLastWin32Error();
            if (value == 0 && error != 0) throw new Win32Exception(error);
            return value;
        }
    }
}
'@
}

$unavailable = [ordered]@{}
function Read-Counter([string]$Name, [scriptblock]$Read) {
    try { & $Read }
    catch { $unavailable[$Name] = $_.Exception.Message; $null }
}
function Summarize([object[]]$Values) {
    $valid = @($Values | Where-Object { $null -ne $_ })
    if ($valid.Count -eq 0) { return $null }
    $stats = $valid | Measure-Object -Minimum -Maximum -Average
    [ordered]@{
        available_samples = $valid.Count
        first = $valid[0]; last = $valid[-1]
        min = $stats.Minimum; max = $stats.Maximum; mean = $stats.Average
        end_minus_start = $valid[-1] - $valid[0]
    }
}

$target = $null
$stream = $null
$failure = $null
try {
    $target = [Diagnostics.Process]::GetProcessById($ProcessId)
    # Keep a process handle and start time so a recycled PID cannot silently change the target.
    $targetHandle = $target.Handle
    $started = $target.StartTime.ToUniversalTime()
    if ($target.HasExited) { throw 'The target process has already exited.' }
    $exe = $target.MainModule.FileName
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
    if ($ExpectedSha256 -and $hash -ne $ExpectedSha256) { throw 'Executable SHA256 does not match ExpectedSha256.' }

    $os = Read-Counter 'os_metadata' { Get-CimInstance Win32_OperatingSystem -ErrorAction Stop }
    $powerPlan = Read-Counter 'power_plan' {
        $text = & powercfg.exe /getactivescheme 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'powercfg /getactivescheme failed.' }
        $text -join ' '
    }
    $collector = [Diagnostics.Process]::GetCurrentProcess()
    try { $collectorSession = $collector.SessionId } finally { $collector.Dispose() }
    $samples = [Collections.Generic.List[object]]::new()
    $report = [ordered]@{
        schema_version = 1; status = 'collecting'; label = $Label; scenario = $Scenario
        settings = $Settings; notes = $Notes
        target = [ordered]@{
            pid = $ProcessId; start_utc = $started.ToString('o'); executable = $exe
            sha256 = $hash; executable_bytes = (Get-Item -LiteralPath $exe).Length
            session_id = $target.SessionId
        }
        environment = [ordered]@{
            os_caption = $(if ($null -ne $os) { $os.Caption } else { $null })
            os_version = $(if ($null -ne $os) { $os.Version } else { $null })
            os_build = $(if ($null -ne $os) { $os.BuildNumber } else { $null })
            os_product_type = $(if ($null -ne $os) { $os.ProductType } else { $null })
            os_architecture = $(if ($null -ne $os) { $os.OSArchitecture } else { $null })
            collector_session_id = $collectorSession
            collector_logical_processor_count = [Environment]::ProcessorCount
            powershell = $PSVersionTable.PSVersion.ToString()
            power_plan = $powerPlan
            github_actions = ($env:GITHUB_ACTIONS -eq 'true')
            runner_os = $env:RUNNER_OS; image_os = $env:ImageOS; image_version = $env:ImageVersion
        }
        requested = [ordered]@{
            warmup_seconds = $WarmupSeconds; duration_seconds = $DurationSeconds
            interval_milliseconds = $IntervalMilliseconds
        }
        started_utc = [DateTime]::UtcNow.ToString('o')
        measurement_started_utc = $null; completed_utc = $null
        summary = $null; samples = $samples; unavailable = $unavailable; failure = $null
        limitations = @(
            'Collection is not a functional, hook-health, or Windows-client acceptance test.',
            'No input latency, scheduler wakeups or context switches are measured here; use a separate ETW trace.',
            'Snapshots are sequential rather than atomic. Missing counters are null, not zero.',
            'CPU percentage is relative to one logical core. Low totals may be below accounting resolution.',
            'Polling observes the process and adds system load; use the same sampling setup for comparisons.',
            'Scenario and settings are operator labels, not automatically verified application state.'
        )
    }
    # CreateNew is the final no-overwrite check, including a race after Test-Path above.
    $stream = [IO.File]::Open($destination, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try {
        $warmup = [Diagnostics.Stopwatch]::StartNew()
        while ($warmup.Elapsed.TotalSeconds -lt $WarmupSeconds) {
            if ($target.HasExited) { throw 'Target exited during warmup.' }
            Start-Sleep -Milliseconds 250
        }
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $report.measurement_started_utc = [DateTime]::UtcNow.ToString('o')
        do {
            $target.Refresh()
            if ($target.HasExited -or $target.StartTime.ToUniversalTime() -ne $started) {
                throw 'Target exited or changed during collection.'
            }
            $cpu = Read-Counter 'cpu_ms' { $target.TotalProcessorTime.TotalMilliseconds }
            $elapsed = $clock.Elapsed.TotalMilliseconds
            $samples.Add([pscustomobject][ordered]@{
                elapsed_ms = $elapsed; cpu_ms = $cpu
                private_bytes = (Read-Counter 'private_bytes' { $target.PrivateMemorySize64 })
                working_set_bytes = (Read-Counter 'working_set_bytes' { $target.WorkingSet64 })
                threads = (Read-Counter 'threads' { $target.Threads.Count })
                handles = (Read-Counter 'handles' { $target.HandleCount })
                gdi_objects = (Read-Counter 'gdi_objects' { [CleanScroll.ResourceCounters]::Read($targetHandle, 0) })
                user_objects = (Read-Counter 'user_objects' { [CleanScroll.ResourceCounters]::Read($targetHandle, 1) })
            })
            $endAt = $samples[0].elapsed_ms + $DurationSeconds * 1000
            if ($elapsed -ge $endAt) { break }
            $remaining = $endAt - $clock.Elapsed.TotalMilliseconds
            if ($remaining -gt 0) {
                Start-Sleep -Milliseconds ([int][Math]::Ceiling([Math]::Min($IntervalMilliseconds, $remaining)))
            }
        } while ($true)
        $report.status = 'completed'
    }
    catch { $failure = $_; $report.status = 'incomplete'; $report.failure = $_.Exception.Message }
    finally {
        $cpuDelta = $null; $oneCorePercent = $null; $elapsedMs = $null
        if ($samples.Count -gt 1) {
            $elapsedMs = $samples[-1].elapsed_ms - $samples[0].elapsed_ms
            if ($null -ne $samples[0].cpu_ms -and $null -ne $samples[-1].cpu_ms) {
                $cpuDelta = $samples[-1].cpu_ms - $samples[0].cpu_ms
                if ($elapsedMs -gt 0) { $oneCorePercent = 100.0 * $cpuDelta / $elapsedMs }
            }
        }
        $metrics = [ordered]@{}
        foreach ($name in @('private_bytes', 'working_set_bytes', 'threads', 'handles', 'gdi_objects', 'user_objects')) {
            $metrics[$name] = Summarize @($samples | ForEach-Object { $_.$name })
        }
        $report.summary = [ordered]@{
            sample_count = $samples.Count; observed_duration_ms = $elapsedMs
            cpu_delta_ms = $cpuDelta; cpu_percent_one_logical_core = $oneCorePercent
            counters = $metrics
        }
        $report.completed_utc = [DateTime]::UtcNow.ToString('o')
        $writer = [IO.StreamWriter]::new($stream, [Text.UTF8Encoding]::new($false))
        try { $writer.Write(($report | ConvertTo-Json -Depth 10)); $writer.Flush() }
        finally { $writer.Dispose(); $stream = $null }
    }
    if ($null -ne $failure) { throw $failure }
    Write-Output ([pscustomobject]@{
        OutputPath = $destination; Status = $report.status
        Samples = $samples.Count; CpuMilliseconds = $cpuDelta
        CpuPercentOneLogicalCore = $oneCorePercent
    })
}
finally {
    if ($null -ne $stream) { $stream.Dispose() }
    if ($null -ne $target) { $target.Dispose() }
}
