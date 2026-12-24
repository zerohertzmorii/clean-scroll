#requires -Version 5.1
# Short, isolated Windows Server interop regression; not Windows client acceptance.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$CandidateExe,
    [string]$BaselineExe,
    [Parameter(Mandatory=$true)][string]$OutputDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::UserInteractive -or
    -not [Environment]::Is64BitProcess) {
    throw 'Only an interactive, disposable, 64-bit GitHub-hosted Windows runner is supported.'
}
$suiteClock = [Diagnostics.Stopwatch]::StartNew()
$outputRoot = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDirectory)
if (Test-Path -LiteralPath $outputRoot) {
    if (-not (Test-Path -LiteralPath $outputRoot -PathType Container) -or
        @(Get-ChildItem -LiteralPath $outputRoot -Force).Count -ne 0) {
        throw 'OutputDirectory must be new or empty.'
    }
} else { [void][IO.Directory]::CreateDirectory($outputRoot) }
$ps51 = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$probeScript = Join-Path $PSScriptRoot 'probe-ui-automation.ps1'
$captureScript = Join-Path $PSScriptRoot 'capture-owned-window.ps1'
$helpers = [Collections.Generic.List[object]]::new()
$lifetimes = [Collections.Generic.List[object]]::new()
$failures = [Collections.Generic.List[string]]::new()
$summary = [ordered]@{
    schema = 1; status = 'running'; started_utc = [DateTime]::UtcNow.ToString('o')
    finished_utc = $null; elapsed_ms = $null; candidate_commit = $env:GITHUB_SHA
    os_version = [Environment]::OSVersion.Version.ToString(); runner_image = $env:ImageVersion
    scope = 'Real UIA calls and owned-window capture on the current hosted Server desktop; no physical input or Windows 10/11 acceptance.'
    artifacts = [ordered]@{}; helpers = $helpers; lifetimes = $lifetimes; failures = $failures
    preflight = $null; cleanup = $null; persistence = $null
}
$currentApp = $null
$fixtureOwned = $false
$nativeReady = $false
$knownSettings = @(
    '010001006400A000', # Initial fixture: disabled, Fine on, Classic, 100 / 160.
    '010001008900A000', # First UIA RangeValue.SetValue: speed 137.
    '010001008900ED00', # Second range value, and final state: 137 / 237.
    '010000008900ED00', # Fine off.
    '010001018900ED00'  # Fluid selected while disabled.
)

function Write-NewJson([string]$Path, [object]$Value) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    $writer = [IO.StreamWriter]::new($stream, [Text.UTF8Encoding]::new($false))
    try { $writer.Write(($Value | ConvertTo-Json -Depth 20)); $writer.Flush() }
    finally { $writer.Dispose() }
}
function Read-Settings {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CleanScroll', $false)
    if ($null -eq $key) { return [ordered]@{ present=$false; kind=$null; hex=$null } }
    try {
        if ($key.GetValueNames() -notcontains 'SettingsV1') { return [ordered]@{ present=$false; kind=$null; hex=$null } }
        $kind = $key.GetValueKind('SettingsV1')
        $value = $key.GetValue('SettingsV1', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $hex = $null
        if ($value -is [byte[]]) { $hex = [BitConverter]::ToString($value).Replace('-', '') }
        return [ordered]@{ present=$true; kind=$kind.ToString(); hex=$hex }
    } finally { $key.Dispose() }
}
function Test-RunValuePresent {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\Microsoft\Windows\CurrentVersion\Run', $false)
    if ($null -eq $key) { return $false }
    try { return ($key.GetValueNames() -contains 'CleanScroll') }
    finally { $key.Dispose() }
}
function Assert-NoApp {
    $mutex = $null
    try { $mutex = [Threading.Mutex]::OpenExisting('Local\CleanScroll-0.1-SingleInstance') }
    catch [Threading.WaitHandleCannotBeOpenedException] { }
    if ($null -ne $mutex) { $mutex.Dispose(); throw 'An existing Clean Scroll instance owns the mutex.' }
    if ([CleanScroll.InteropWindows]::List().Length -ne 0) { throw 'An existing Clean Scroll window was found.' }
}
function Wait-Settings([string]$ExpectedHex) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $state = Read-Settings
        if ($state.present -and $state.kind -eq 'Binary' -and $state.hex -eq $ExpectedHex) { return $state }
        Start-Sleep -Milliseconds 50
    } while ($clock.ElapsedMilliseconds -lt 4000)
    throw "SettingsV1 did not reach expected test state $ExpectedHex."
}
function Stop-OwnedApp([object]$Context) {
    $app = $Context.App
    $record = [ordered]@{
        label=$Context.Label; pid=$app.Id; start_ticks=$Context.StartTicks
        sha256=$Context.Artifact.sha256; normal_exit=$false; forced=$false
        exit_code=$null; error=$null; finished_utc=$null
    }
    try {
        if ($app.HasExited) { throw 'Owned app exited before the normal close request.' }
        if ($app.StartTime.ToUniversalTime().Ticks -ne $Context.StartTicks) { throw 'Owned process identity changed.' }
        $tray = [CleanScroll.InteropWindows]::Find([uint32]$app.Id, 'CleanScrollTrayWindow01')
        if ($tray -eq [IntPtr]::Zero) { throw 'Owned tray window is missing.' }
        [CleanScroll.InteropWindows]::Close($tray, [uint32]$app.Id)
        if (-not $app.WaitForExit(5000)) { throw 'Owned app did not exit within five seconds.' }
        $record.exit_code = $app.ExitCode
        if ($app.ExitCode -ne 0) { throw "Owned app exited with code $($app.ExitCode)." }
        $record.normal_exit = $true
    } catch { $record.error = $_.Exception.Message }
    finally {
        try {
            if (-not $app.HasExited) {
                # Only this retained Process object from Start-Process is eligible.
                $record.forced = $true
                $app.Kill()
                if (-not $app.WaitForExit(2000)) { throw 'Owned app did not terminate after forced cleanup.' }
            }
            if ($app.HasExited) { $record.exit_code = $app.ExitCode }
        } catch { $record.error = "$($record.error); cleanup: $($_.Exception.Message)" }
        $record.finished_utc = [DateTime]::UtcNow.ToString('o')
        $lifetimes.Add($record)
        try { Write-NewJson (Join-Path $outputRoot ($Context.Label + '-exit.json')) $record }
        finally { $app.Dispose() }
    }
    return $record
}
function Start-OwnedApp([string]$Label, [object]$Artifact) {
    Assert-NoApp
    $app = Start-Process -FilePath $Artifact.path -ArgumentList '--show-settings' -PassThru `
        -RedirectStandardOutput (Join-Path $outputRoot ($Label + '-app.stdout.txt')) `
        -RedirectStandardError (Join-Path $outputRoot ($Label + '-app.stderr.txt'))
    $context = [pscustomobject]@{
        App=$app; Label=$Label; Artifact=$Artifact
        StartTicks=0L; Window=[IntPtr]::Zero
    }
    try {
        [void]$app.Handle
        $context.StartTicks = $app.StartTime.ToUniversalTime().Ticks
        $clock = [Diagnostics.Stopwatch]::StartNew()
        do {
            if ($app.HasExited) { throw "Owned app exited during startup (code $($app.ExitCode))." }
            $window = [CleanScroll.InteropWindows]::Find([uint32]$app.Id, 'CleanScrollSettings01')
            if ($window -ne [IntPtr]::Zero -and [CleanScroll.InteropWindows]::Ready($window, [uint32]$app.Id)) {
                $context.Window = $window
                return $context
            }
            Start-Sleep -Milliseconds 50
        } while ($clock.ElapsedMilliseconds -lt 8000)
        throw 'Owned settings window was not ready within eight seconds.'
    } catch {
        $startupError = $_
        [void](Stop-OwnedApp $context)
        throw $startupError
    }
}
function Invoke-BoundedHelper([string]$Label, [string]$Script, [string[]]$Arguments,
    [int]$DeadlineMs, [string]$ResultPath, [bool]$Required) {
    $record = [ordered]@{
        label=$Label; required=$Required; status='failed'; exit_code=$null
        timed_out=$false; elapsed_ms=$null; helper_pid=$null; helper_start_ticks=$null
        result=[IO.Path]::GetFileName($ResultPath); error=$null
        stdout=($Label + '.stdout.txt'); stderr=($Label + '.stderr.txt')
    }
    $helpers.Add($record)
    $child = $null
    $clock = [Diagnostics.Stopwatch]::StartNew()
    try {
        # Reserve time for normal app close, guarded fixture cleanup and final JSON.
        $remaining = 100000L - $suiteClock.ElapsedMilliseconds
        if ($remaining -le 0) { throw 'The short interop suite reached its overall deadline.' }
        $waitMs = [int][Math]::Min([long]$DeadlineMs, $remaining)
        $allArguments = @('-NoProfile','-NonInteractive','-MTA','-File',('"{0}"' -f $Script)) + $Arguments
        $child = Start-Process -FilePath $ps51 -ArgumentList $allArguments -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput (Join-Path $outputRoot $record.stdout) `
            -RedirectStandardError (Join-Path $outputRoot $record.stderr)
        [void]$child.Handle
        $record.helper_pid = $child.Id
        $record.helper_start_ticks = $child.StartTime.ToUniversalTime().Ticks
        if (-not $child.WaitForExit($waitMs)) { $record.timed_out=$true; throw "Helper exceeded its $waitMs ms deadline." }
        $record.exit_code = $child.ExitCode
        if ($child.ExitCode -ne 0) { throw "Helper exited with code $($child.ExitCode)." }
        if (-not (Test-Path -LiteralPath $ResultPath -PathType Leaf)) { throw 'Helper produced no result file.' }
        if ((Get-Item -LiteralPath $ResultPath).Length -eq 0) { throw 'Helper produced an empty result file.' }
        $record.status = 'passed'
    } catch { $record.error = $_.Exception.Message }
    finally {
        if ($null -ne $child) {
            try {
                if (-not $child.HasExited) {
                    $child.Kill()
                    if (-not $child.WaitForExit(2000)) { throw 'Owned helper did not terminate after timeout.' }
                }
                if ($child.HasExited) { $record.exit_code = $child.ExitCode }
            } catch { $record.status='failed'; $record.error="$($record.error); cleanup: $($_.Exception.Message)" }
            finally { $child.Dispose() }
        }
        $record.elapsed_ms = $clock.ElapsedMilliseconds
    }
    return $record
}
function Invoke-Probe([object]$Context, [string]$Mode, [bool]$Exercise, [bool]$Required) {
    $label = $Context.Label + '-' + $Mode.ToLowerInvariant()
    $path = Join-Path $outputRoot ($label + '.json')
    $arguments = @('-TargetProcessId', [string]$Context.App.Id, '-StartTicks', [string]$Context.StartTicks,
        '-WindowHandle', [string]$Context.Window.ToInt64(), '-OutputPath', ('"{0}"' -f $path), '-ProviderMode', $Mode)
    if ($Exercise) { $arguments += '-Exercise' }
    $record = Invoke-BoundedHelper $label $probeScript $arguments 20000 $path $Required
    $data = $null
    try {
        if (Test-Path -LiteralPath $path -PathType Leaf) { $data=Get-Content -LiteralPath $path -Raw | ConvertFrom-Json }
        if ($record.status -ne 'passed') { throw $record.error }
        if ($null -eq $data -or $data.status -ne 'passed' -or $data.provider_mode -ne $Mode -or
            $data.pid -ne $Context.App.Id -or $data.start_ticks -ne $Context.StartTicks -or
            $data.window_handle -ne $Context.Window.ToInt64() -or
            $data.exe_sha256 -ne $Context.Artifact.sha256 -or $data.exercise_requested -ne $Exercise) {
            throw 'UIA result is failed, incomplete or belongs to a different target.'
        }
    } catch { $record.status='failed'; $record.error=$_.Exception.Message }
    Write-NewJson (Join-Path $outputRoot ($label + '-supervisor.json')) $record
    if ($Required -and $record.status -ne 'passed') { throw "Required UIA probe failed: $label; $($record.error)" }
    return $data
}
function Invoke-Capture([object]$Context, [bool]$Required) {
    $label = $Context.Label + '-capture'
    $path = Join-Path $outputRoot ($label + '.png')
    $arguments = @('-TargetProcessId', [string]$Context.App.Id, '-StartTicks', [string]$Context.StartTicks,
        '-WindowHandle', [string]$Context.Window.ToInt64(), '-OutputPath', ('"{0}"' -f $path))
    $record = Invoke-BoundedHelper $label $captureScript $arguments 15000 $path $Required
    if ($record.status -eq 'passed') {
        $record['sha256'] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
        $record['bytes'] = (Get-Item -LiteralPath $path).Length
    }
    Write-NewJson (Join-Path $outputRoot ($label + '-supervisor.json')) $record
    if ($Required -and $record.status -ne 'passed') {
        # Keep collecting the independent UIA evidence; final status still fails.
        foreach ($log in @($record.stdout,$record.stderr)) {
            $logPath=Join-Path $outputRoot $log
            if (Test-Path -LiteralPath $logPath) { Get-Content -LiteralPath $logPath -Tail 16 | Write-Host }
        }
        $failures.Add("Required capture failed: $label; $($record.error)")
    }
}
function Close-Round([object]$Context) {
    $closed = Stop-OwnedApp $Context
    if (-not $closed.normal_exit -or $closed.forced) { throw "Normal exit failed: $($Context.Label); $($closed.error)" }
    Assert-NoApp
}

try {
    foreach ($path in @($ps51, $probeScript, $captureScript)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Required helper is missing: $path" }
    }
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;
namespace CleanScroll {
    public static class InteropWindows {
        private delegate bool EnumProc(IntPtr window, IntPtr context);
        [DllImport("user32.dll", SetLastError=true)]
        private static extern bool EnumWindows(EnumProc callback, IntPtr context);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)]
        private static extern int GetClassNameW(IntPtr window, StringBuilder name, int count);
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window, out uint processId);
        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")]
        private static extern IntPtr GetDlgItem(IntPtr window, int controlId);
        [DllImport("user32.dll", SetLastError=true)]
        private static extern bool PostMessageW(IntPtr window, uint message, UIntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll", SetLastError=true)]
        private static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, UIntPtr wParam,
            IntPtr lParam, uint flags, uint timeout, out UIntPtr result);
        private static string ClassName(IntPtr window) {
            var name=new StringBuilder(128);
            return GetClassNameW(window,name,name.Capacity)==0 ? "" : name.ToString();
        }
        private static void Own(IntPtr window,uint processId) {
            uint owner;
            if(window==IntPtr.Zero || GetWindowThreadProcessId(window,out owner)==0 || owner!=processId)
                throw new InvalidOperationException("Window does not belong to the spawned process.");
        }
        public static IntPtr[] List() {
            var windows=new List<IntPtr>();
            if(!EnumWindows(delegate(IntPtr window,IntPtr ignored) {
                string name=ClassName(window);
                if(name=="CleanScrollTrayWindow01" || name=="CleanScrollSettings01") windows.Add(window);
                return true;
            },IntPtr.Zero)) throw new Win32Exception(Marshal.GetLastWin32Error());
            return windows.ToArray();
        }
        public static IntPtr Find(uint processId,string wanted) {
            IntPtr found=IntPtr.Zero;
            foreach(IntPtr window in List()) {
                uint owner; GetWindowThreadProcessId(window,out owner);
                if(owner==processId && ClassName(window)==wanted) {
                    if(found!=IntPtr.Zero) throw new InvalidOperationException("Ambiguous owned window.");
                    found=window;
                }
            }
            return found;
        }
        public static bool Ready(IntPtr window,uint processId) {
            Own(window,processId);
            if(ClassName(window)!="CleanScrollSettings01" || !IsWindowVisible(window)) return false;
            foreach(int id in new int[]{100,101,102,103,105,106,210,211,212,213}) {
                IntPtr child=GetDlgItem(window,id);
                if(child==IntPtr.Zero || !IsWindowVisible(child)) return false;
                Own(child,processId);
            }
            return true;
        }
        public static int Position(IntPtr window,uint processId,int id) {
            Own(window,processId);
            if(ClassName(window)!="CleanScrollSettings01" || (id!=210 && id!=211))
                throw new InvalidOperationException("Not an owned slider request.");
            IntPtr child=GetDlgItem(window,id); Own(child,processId);
            UIntPtr result;
            if(SendMessageTimeoutW(child,0x0400,UIntPtr.Zero,IntPtr.Zero,0x0022,500,out result)==IntPtr.Zero)
                throw new InvalidOperationException("Native position read timed out.");
            return checked((int)result.ToUInt64());
        }
        public static void Close(IntPtr window,uint processId) {
            Own(window,processId);
            if(ClassName(window)!="CleanScrollTrayWindow01") throw new InvalidOperationException("Not an owned tray window.");
            if(!PostMessageW(window,0x0010,UIntPtr.Zero,IntPtr.Zero))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }
    }
}
'@
    $nativeReady = $true
    Assert-NoApp
    $initial = Read-Settings
    $runPresent = Test-RunValuePresent
    $summary.preflight = [ordered]@{ settings=$initial; run_value_present=$runPresent; no_app=$true }
    if ($initial.present -or $runPresent) { throw 'Refusing preexisting Clean Scroll settings or autostart.' }

    foreach ($role in @('candidate', 'baseline')) {
        $path = if ($role -eq 'candidate') { $CandidateExe } else { $BaselineExe }
        if ([string]::IsNullOrWhiteSpace($path)) { continue }
        $fullPath = (Resolve-Path -LiteralPath $path).Path
        $summary.artifacts[$role] = [ordered]@{
            path=$fullPath; sha256=(Get-FileHash -LiteralPath $fullPath -Algorithm SHA256).Hash
            bytes=(Get-Item -LiteralPath $fullPath).Length
        }
    }
    Write-NewJson (Join-Path $outputRoot 'identity.json') $summary.artifacts
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\CleanScroll')
    try {
        if ($key.GetValueNames() -contains 'SettingsV1') { throw 'Settings appeared before fixture creation.' }
        $fixtureOwned = $true
        $key.SetValue('SettingsV1', [byte[]]@(1,0,1,0,100,0,160,0), [Microsoft.Win32.RegistryValueKind]::Binary)
    } finally { $key.Dispose() }

    if ($summary.artifacts.Contains('baseline')) {
        $currentApp = Start-OwnedApp 'baseline' $summary.artifacts.baseline
        Invoke-Capture $currentApp $false
        [void](Invoke-Probe $currentApp 'Managed' $false $false)
        $baselineRead = Invoke-Probe $currentApp 'Registered' $false $true
        if ($baselineRead.values.speed -ne 100 -or $baselineRead.values.smoothing -ne 160) { throw 'Baseline did not read the initial fixture.' }
        [void](Wait-Settings '010001006400A000')
        $closing = $currentApp; $currentApp=$null; Close-Round $closing
    }
    $currentApp = Start-OwnedApp 'candidate' $summary.artifacts.candidate
    Invoke-Capture $currentApp $true
    [void](Invoke-Probe $currentApp 'Managed' $false $false)
    $exercise = Invoke-Probe $currentApp 'Registered' $true $true
    if ($exercise.values.speed -ne 137 -or $exercise.values.smoothing -ne 237 -or
        $exercise.settings_hex -ne '010001008900ED00') { throw 'UIA exercise did not reach its declared final state.' }
    [void](Wait-Settings '010001008900ED00')
    $closing = $currentApp; $currentApp=$null; Close-Round $closing

    $currentApp = Start-OwnedApp 'candidate-reopen' $summary.artifacts.candidate
    Invoke-Capture $currentApp $true
    $reopened = Invoke-Probe $currentApp 'Registered' $false $true
    $nativeSpeed = [CleanScroll.InteropWindows]::Position($currentApp.Window, [uint32]$currentApp.App.Id, 210)
    $nativeSmoothing = [CleanScroll.InteropWindows]::Position($currentApp.Window, [uint32]$currentApp.App.Id, 211)
    $saved = Wait-Settings '010001008900ED00'
    $summary.persistence = [ordered]@{
        expected_speed=137; expected_smoothing=237; uia_speed=$reopened.values.speed
        uia_smoothing=$reopened.values.smoothing; native_speed=$nativeSpeed; native_smoothing=$nativeSmoothing
        settings=$saved; passed=($reopened.values.speed -eq 137 -and $reopened.values.smoothing -eq 237 -and $nativeSpeed -eq 137 -and $nativeSmoothing -eq 237)
    }
    if (-not $summary.persistence.passed) { throw 'The UIA values did not survive a normal process restart.' }
    $closing = $currentApp; $currentApp=$null; Close-Round $closing
} catch { $failures.Add($_.Exception.Message) }
finally {
    if ($null -ne $currentApp) {
        try {
            $closed = Stop-OwnedApp $currentApp
            if (-not $closed.normal_exit -or $closed.forced) { $failures.Add("App cleanup failed: $($closed.error)") }
        } catch { $failures.Add("App cleanup failed: $($_.Exception.Message)") }
        $currentApp = $null
    }
    $cleanup = [ordered]@{ fixture_owned=$fixtureOwned; settings_action='not_owned'; settings=$null; run_value_present=$null; no_app=$null; error=$null }
    try {
        $current = Read-Settings
        if ($fixtureOwned -and $current.present) {
            if ($current.kind -ne 'Binary' -or $knownSettings -notcontains $current.hex) {
                throw 'Settings changed to an unknown value; preserving it rather than deleting an unowned state.'
            }
            $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CleanScroll', $true)
            if ($null -ne $key) {
                try {
                    $value = $key.GetValue('SettingsV1', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
                    if ($value -isnot [byte[]] -or $key.GetValueKind('SettingsV1') -ne [Microsoft.Win32.RegistryValueKind]::Binary -or
                        [BitConverter]::ToString($value).Replace('-', '') -ne $current.hex) {
                        throw 'Settings changed during cleanup; preserving the unexpected value.'
                    }
                    $key.DeleteValue('SettingsV1', $false)
                    $cleanup.settings_action = 'removed_exact_known_test_value'
                } finally { $key.Dispose() }
            }
        } elseif ($fixtureOwned) { $cleanup.settings_action='already_absent' }
    } catch { $cleanup.error=$_.Exception.Message; $failures.Add("Fixture cleanup failed: $($_.Exception.Message)") }
    try {
        $cleanup.settings = Read-Settings
        $cleanup.run_value_present = Test-RunValuePresent
        if ($fixtureOwned -and $cleanup.settings.present) { throw 'A SettingsV1 value remains after test cleanup.' }
        if ($fixtureOwned -and $cleanup.run_value_present) { throw 'An unexpected Run value appeared; it was preserved.' }
        if ($nativeReady) { Assert-NoApp; $cleanup.no_app=$true }
    } catch { $cleanup.error="$($cleanup.error); final check: $($_.Exception.Message)"; $failures.Add("Final state check failed: $($_.Exception.Message)") }
    $summary.cleanup = $cleanup
    $summary.finished_utc = [DateTime]::UtcNow.ToString('o')
    $summary.elapsed_ms = $suiteClock.ElapsedMilliseconds
    $summary.status = if ($failures.Count -eq 0) { 'passed' } else { 'failed' }
    Write-NewJson (Join-Path $outputRoot 'summary.json') $summary
}
if ($failures.Count -ne 0) { throw ($failures -join [Environment]::NewLine) }
Write-Output 'UIA range/invoke, restart persistence and owned-window rendering passed on this hosted Server. Windows client acceptance remains separate.'
