#requires -Version 5.1
# Short, isolated Server observations, not active-scroll or client acceptance.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReferenceExe,
    [Parameter(Mandatory = $true)][string]$CandidateExe,
    [Parameter(Mandatory = $true)][string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::UserInteractive) {
    throw 'This harness is restricted to disposable GitHub-hosted Windows runners.'
}

if ($null -eq ('CleanScroll.IdleWindows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
namespace CleanScroll {
    public sealed class IdleWindow {
        public IntPtr Handle;
        public uint ProcessId;
        public string ClassName;
    }
    public static class IdleWindows {
        private delegate bool EnumProc(IntPtr window, IntPtr context);
        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool EnumWindows(EnumProc callback, IntPtr context);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetClassNameW(IntPtr window, StringBuilder text, int length);
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
        [DllImport("user32.dll")]
        private static extern IntPtr GetDlgItem(IntPtr window, int id);
        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool PostMessageW(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, UIntPtr wParam,
            StringBuilder lParam, uint flags, uint timeout, out UIntPtr result);
        [DllImport("kernel32.dll")]
        private static extern void SetLastError(uint error);
        public static IdleWindow[] List() {
            var matches = new List<IdleWindow>();
            if (!EnumWindows(delegate(IntPtr window, IntPtr ignored) {
                var name = new StringBuilder(256);
                if (GetClassNameW(window, name, name.Capacity) != 0 &&
                    (name.ToString() == "CleanScrollTrayWindow01" || name.ToString() == "CleanScrollSettings01")) {
                    uint processId;
                    GetWindowThreadProcessId(window, out processId);
                    matches.Add(new IdleWindow { Handle = window, ProcessId = processId, ClassName = name.ToString() });
                }
                return true;
            }, IntPtr.Zero)) throw new Win32Exception(Marshal.GetLastWin32Error());
            return matches.ToArray();
        }
        private static void Own(IntPtr window, uint processId) {
            uint owner;
            if (window == IntPtr.Zero || GetWindowThreadProcessId(window, out owner) == 0 || owner != processId)
                throw new InvalidOperationException("Window does not belong to the spawned process.");
        }
        public static string ToggleText(IntPtr settings, uint processId) {
            Own(settings, processId);
            IntPtr button = GetDlgItem(settings, 100);
            Own(button, processId);
            var text = new StringBuilder(256);
            UIntPtr result;
            SetLastError(0);
            if (SendMessageTimeoutW(button, 0x000D, new UIntPtr((uint)text.Capacity), text, 0x0022, 500, out result) == IntPtr.Zero)
                throw new InvalidOperationException("Timed out reading the smoothing button (Windows error " + Marshal.GetLastWin32Error() + ").");
            return text.ToString();
        }
        public static void Post(IntPtr window, uint processId, uint message) {
            Own(window, processId);
            if (!PostMessageW(window, message, UIntPtr.Zero, IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }
    }
}
'@
}

function Assert-NoApp {
    $existing = $null
    try { $existing = [Threading.Mutex]::OpenExisting('Local\CleanScroll-0.1-SingleInstance') }
    catch [Threading.WaitHandleCannotBeOpenedException] { }
    if ($null -ne $existing) { $existing.Dispose(); throw 'A Clean Scroll instance already owns the single-instance mutex.' }
    if ([CleanScroll.IdleWindows]::List().Length -ne 0) { throw 'A Clean Scroll window already exists.' }
}
function Find-OwnedWindow([Diagnostics.Process]$App, [string]$ClassName) {
    if ($App.HasExited) { throw 'Spawned Clean Scroll process exited unexpectedly.' }
    $matches = @([CleanScroll.IdleWindows]::List() | Where-Object { $_.ProcessId -eq $App.Id -and $_.ClassName -eq $ClassName })
    if ($matches.Count -gt 1) { throw "Ambiguous owned window class: $ClassName" }
    if ($matches.Count -eq 1) { return $matches[0].Handle }
    return [IntPtr]::Zero
}
function Wait-OwnedWindow([Diagnostics.Process]$App, [string]$ClassName, [bool]$Present = $true) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $window = Find-OwnedWindow $App $ClassName
        if (($window -ne [IntPtr]::Zero) -eq $Present) { return $window }
        Start-Sleep -Milliseconds 50
    } while ($watch.Elapsed.TotalSeconds -lt 10)
    throw "Timed out waiting for $ClassName (present=$Present)."
}
function Wait-State([Diagnostics.Process]$App, [bool]$Enabled) {
    $wanted = if ($Enabled) { 'Disable smoothing' } else { 'Enable smoothing' }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $window = Find-OwnedWindow $App 'CleanScrollSettings01'
        if ($window -ne [IntPtr]::Zero) {
            $text = [CleanScroll.IdleWindows]::ToggleText($window, [uint32]$App.Id)
            if ($text.Contains($wanted)) { return [pscustomobject]@{ Handle = $window; Text = $text } }
        }
        Start-Sleep -Milliseconds 50
    } while ($watch.Elapsed.TotalSeconds -lt 10)
    throw "Smoothing UI did not reach the expected state: $wanted"
}
function Save-OwnedWindow([Diagnostics.Process]$App, [IntPtr]$Window, [string]$Path, [switch]$LegacyLabels) {
    # PrintWindow may block indefinitely. Only the spawned helper is killed.
    if ($App.HasExited) { throw 'The target process has exited.' }
    $helper = Join-Path $PSScriptRoot 'capture-owned-window.ps1'
    $shell = Join-Path $PSHOME $(if ($PSVersionTable.PSEdition -eq 'Core') { 'pwsh.exe' } else { 'powershell.exe' })
    $pending = "$Path.pending.png"
    $stdout = "$Path.capture.stdout.txt"
    $stderr = "$Path.capture.stderr.txt"
    foreach ($output in @($Path,$pending,$stdout,$stderr)) {
        if (Test-Path -LiteralPath $output) { throw 'Refusing to overwrite an existing diagnostic.' }
    }
    $capture = $null
    try {
        $arguments = @('-NoProfile','-NonInteractive','-File',('"{0}"' -f $helper),
            '-TargetProcessId',$App.Id,'-StartTicks',$App.StartTime.ToUniversalTime().Ticks,
            '-WindowHandle',$Window.ToInt64(),'-OutputPath',('"{0}"' -f $pending))
        if ($LegacyLabels) { $arguments += '-LegacyLabels' }
        # Explicit stdio handles keep the child's environment on the direct
        # process-start path, including packaged PowerShell installations.
        $capture = Start-Process -FilePath $shell -ArgumentList $arguments -WindowStyle Hidden -PassThru `
            -RedirectStandardOutput $stdout -RedirectStandardError $stderr
        if (-not $capture.WaitForExit(15000)) {
            $capture.Kill()
            if (-not $capture.WaitForExit(2000)) { throw 'Capture helper did not terminate after timeout.' }
            throw 'PrintWindow diagnostic exceeded the 15 second deadline.'
        }
        if ($capture.ExitCode -ne 0 -or -not (Test-Path -LiteralPath $pending -PathType Leaf)) { throw 'Capture helper failed.' }
        Move-Item -LiteralPath $pending -Destination $Path
        Write-Host "Window diagnostic saved: $Path"
    } finally {
        if ($null -ne $capture) {
            try { if (-not $capture.HasExited) { $capture.Kill(); [void]$capture.WaitForExit(2000) } }
            finally { $capture.Dispose() }
        }
        if (Test-Path -LiteralPath $pending) { Remove-Item -LiteralPath $pending -Force }
    }
}
function Assert-NoSettings {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CleanScroll', $false)
    if ($null -ne $key) {
        try { if ($key.GetValueNames() -contains 'SettingsV1') { throw 'Refusing to overwrite preexisting Clean Scroll settings.' } }
        finally { $key.Dispose() }
    }
}
function Remove-OwnedSettings([byte[]]$Expected) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CleanScroll', $true)
    if ($null -eq $key) { return }
    try {
        if ($key.GetValueNames() -notcontains 'SettingsV1') { return }
        $value = $key.GetValue('SettingsV1', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($key.GetValueKind('SettingsV1') -ne [Microsoft.Win32.RegistryValueKind]::Binary -or
            $value -isnot [byte[]] -or [Convert]::ToBase64String($value) -ne [Convert]::ToBase64String($Expected)) {
            throw 'SettingsV1 changed unexpectedly; preserving it rather than deleting an unowned value.'
        }
        $key.DeleteValue('SettingsV1', $false)
    }
    finally { $key.Dispose() }
}
function Write-NewJson([string]$Path, [object]$Value) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    $writer = [IO.StreamWriter]::new($stream, [Text.UTF8Encoding]::new($false))
    try { $writer.Write(($Value | ConvertTo-Json -Depth 12)); $writer.Flush() }
    finally { $writer.Dispose() }
}

Assert-NoApp
Assert-NoSettings
$root = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $root) {
    if (-not (Test-Path -LiteralPath $root -PathType Container) -or @(Get-ChildItem -LiteralPath $root -Force).Count -ne 0) {
        throw 'OutputDirectory must be new or empty.'
    }
} else { [void][IO.Directory]::CreateDirectory($root) }
$artifacts = @{}
foreach ($role in @('reference', 'candidate')) {
    $path = if ($role -eq 'reference') { $ReferenceExe } else { $CandidateExe }
    $fullPath = (Resolve-Path -LiteralPath $path).Path
    $artifacts[$role] = [ordered]@{
        path = $fullPath; sha256 = (Get-FileHash -LiteralPath $fullPath -Algorithm SHA256).Hash
        bytes = (Get-Item -LiteralPath $fullPath).Length
        source_commit = $(if ($role -eq 'reference') { '33ae808da882323a5a5ee00fb111b039a69e879a' } else { $env:GITHUB_SHA })
    }
}
$runs = [Collections.Generic.List[object]]::new()
$summary = [ordered]@{
    status = 'running'; reference = $artifacts.reference; candidate = $artifacts.candidate
    comparison = 'Pinned reference versus candidate, same hosted runner; ABBA within each idle scenario'
    scope = 'Short Windows Server idle observations; no physical input, active-scroll benchmark, hook-health proof, or Windows 10/11 acceptance.'
    duration_seconds = 12; warmup_seconds = 2; interval_milliseconds = 1000
    runs = $runs; failure = $null
}
$failure = $null
try {
    foreach ($scenario in @('disabled-tray', 'disabled-settings', 'enabled-classic-tray')) {
        $enabled = $scenario -eq 'enabled-classic-tray'
        $visible = $scenario -eq 'disabled-settings'
        $index = 0
        foreach ($role in @('reference', 'candidate', 'candidate', 'reference')) {
            $index++
            $label = '{0}-{1}-{2}' -f $scenario, $index, $role
            Write-Output "Collecting $label (12 s after 2 s warmup)."
            Assert-NoApp
            Assert-NoSettings
            $artifact = $artifacts[$role]
            [byte[]]$settings = @(1, [byte]$enabled, 1, 0, 100, 0, 160, 0)
            $ownedSettings = $false
            $app = $null
            $runFailure = $null
            $entry = [ordered]@{ label = $label; role = $role; scenario = $scenario; status = 'running'; before = $null; after = $null; report = "$label.json"; failure = $null }
            $runs.Add($entry)
            try {
                $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\CleanScroll')
                try {
                    if ($key.GetValueNames() -contains 'SettingsV1') { throw 'Settings appeared before the run; refusing to overwrite.' }
                    $key.SetValue('SettingsV1', $settings, [Microsoft.Win32.RegistryValueKind]::Binary)
                    $ownedSettings = $true
                } finally { $key.Dispose() }
                $app = Start-Process -FilePath $artifact.path -ArgumentList '--show-settings' -PassThru
                [void]$app.Handle
                $tray = Wait-OwnedWindow $app 'CleanScrollTrayWindow01'
                $before = Wait-State $app $enabled
                $entry.before = $before.Text
                if ($visible -and $index -le 2) {
                    try {
                        Save-OwnedWindow $app $before.Handle (Join-Path $root "$label-window.png") -LegacyLabels:($role -eq 'reference')
                        $entry['window_capture'] = 'saved; requires human visual inspection'
                    } catch {
                        $entry['window_capture'] = "unavailable: $($_.Exception.Message)"
                        Write-Warning $entry['window_capture']
                    }
                }
                if (-not $visible) {
                    [CleanScroll.IdleWindows]::Post($before.Handle, [uint32]$app.Id, 0x0010)
                    [void](Wait-OwnedWindow $app 'CleanScrollSettings01' $false)
                }
                $reportPath = Join-Path $root "$label.json"
                & (Join-Path $PSScriptRoot 'measure-resources.ps1') -ProcessId $app.Id -Label $label -Scenario $scenario `
                    -OutputPath $reportPath -DurationSeconds 12 -WarmupSeconds 2 -IntervalMilliseconds 1000 `
                    -ExpectedSha256 $artifact.sha256 -Settings "Classic; speed=100; nominal=160ms; fine bypass=on; enabled=$enabled; settings_visible=$visible" `
                    -Notes 'Isolated Server idle observation. Local UI state checked before collection; post-check is recorded in ci-idle-summary.json.' | Out-Null
                if (-not $visible) { [CleanScroll.IdleWindows]::Post($tray, [uint32]$app.Id, 0x8006) }
                $after = Wait-State $app $enabled
                $entry.after = $after.Text
                [CleanScroll.IdleWindows]::Post($tray, [uint32]$app.Id, 0x0010)
                if (-not $app.WaitForExit(10000)) { throw 'Clean Scroll did not exit after its own tray-window close request.' }
                if ($app.ExitCode -ne 0) { throw "Clean Scroll exited with code $($app.ExitCode)." }
                $measurement = Get-Content -LiteralPath $reportPath -Raw | ConvertFrom-Json
                if ($measurement.status -ne 'completed' -or $null -eq $measurement.summary.cpu_delta_ms -or
                    $null -eq $measurement.summary.counters.private_bytes -or $null -eq $measurement.summary.counters.working_set_bytes) {
                    throw 'Required idle measurements were incomplete or unavailable.'
                }
                $entry.status = 'completed'
                $entry['summary'] = $measurement.summary
                Write-Output ("{0}: CPU={1:F3} ms; private mean={2:F0} B; working set mean={3:F0} B; samples={4}" -f
                    $label, $measurement.summary.cpu_delta_ms, $measurement.summary.counters.private_bytes.mean,
                    $measurement.summary.counters.working_set_bytes.mean, $measurement.summary.sample_count)
            }
            catch { $runFailure = $_; $entry.status = 'failed'; $entry.failure = $_.Exception.Message }
            finally {
                if ($null -ne $app) {
                    try {
                        if (-not $app.HasExited) {
                            # Only the Process object returned by this run's Start-Process is eligible.
                            $ownTray = Find-OwnedWindow $app 'CleanScrollTrayWindow01'
                            if ($ownTray -ne [IntPtr]::Zero) { [CleanScroll.IdleWindows]::Post($ownTray, [uint32]$app.Id, 0x0010) }
                            if (-not $app.WaitForExit(10000)) { $app.Kill(); $app.WaitForExit() }
                        }
                    }
                    catch {
                        if (-not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
                        if ($null -eq $runFailure) { $runFailure = $_ }
                    }
                    finally { $app.Dispose() }
                }
                if ($ownedSettings) {
                    try { Remove-OwnedSettings $settings }
                    catch { if ($null -eq $runFailure) { $runFailure = $_ }; $entry['cleanup_failure'] = $_.Exception.Message }
                }
                if ($null -ne $runFailure) { $entry.status = 'failed'; $entry.failure = $runFailure.Exception.Message }
            }
            if ($null -ne $runFailure) { throw $runFailure }
        }
    }
    $summary.status = 'completed'
}
catch { $failure = $_; $summary.status = 'failed'; $summary.failure = $_.Exception.Message }
finally { Write-NewJson (Join-Path $root 'ci-idle-summary.json') $summary }
if ($null -ne $failure) { throw $failure }
Write-Output 'CI idle observations complete: 12 runs, three scenarios, reference and candidate in ABBA order.'
