#requires -Version 5.1
# Disposable CI subprocess: genuine managed UIA, with an explicit Win32-provider
# bootstrap in Registered mode. The supervisor must enforce a process deadline:
# individual managed UIA calls do not expose a caller-controlled timeout.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][uint32]$TargetProcessId,
    [Parameter(Mandatory=$true)][long]$StartTicks,
    [Parameter(Mandatory=$true)][long]$WindowHandle,
    [Parameter(Mandatory=$true)][string]$OutputPath,
    [ValidateSet('Managed','Registered')][string]$ProviderMode = 'Registered',
    [switch]$Exercise
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$report = [ordered]@{
    schema = 1; status = 'failed'; provider_mode = $ProviderMode
    exercise_requested = [bool]$Exercise; pid = $TargetProcessId
    start_ticks = $StartTicks; window_handle = $WindowHandle
    exe_sha256 = $null; powershell = $PSVersionTable.PSVersion.ToString()
    apartment = [Threading.Thread]::CurrentThread.GetApartmentState().ToString()
    provider_assembly = $null; initial_controls = @(); controls = @()
    values = $null; settings_hex = $null; exercises = @(); diagnostics = @()
    error = $null; started_utc = [DateTime]::UtcNow.ToString('o'); finished_utc = $null
}
$target = $null
$window = [IntPtr]::new($WindowHandle)

try {
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
        $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::UserInteractive) {
        throw 'Only the disposable hosted Windows desktop is supported.'
    }
    if ($PSVersionTable.PSVersion.Major -ne 5 -or -not [Environment]::Is64BitProcess -or
        [Threading.Thread]::CurrentThread.GetApartmentState() -ne [Threading.ApartmentState]::MTA) {
        throw 'Launch a fresh 64-bit Windows PowerShell 5.1 process with -MTA.'
    }
    if ($Exercise -and $ProviderMode -ne 'Registered') {
        throw 'Only Registered mode may exercise the disposable application fixture.'
    }
    $target = [Diagnostics.Process]::GetProcessById([int]$TargetProcessId)
    [void]$target.Handle
    if ($target.HasExited -or $target.StartTime.ToUniversalTime().Ticks -ne $StartTicks) {
        throw 'Target process identity changed.'
    }
    $report.exe_sha256 = (Get-FileHash -LiteralPath $target.MainModule.FileName -Algorithm SHA256).Hash

    Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
    $references = @(
        [System.Windows.Automation.AutomationElement].Assembly.Location,
        [System.Windows.Automation.AutomationPattern].Assembly.Location,
        [System.Windows.Rect].Assembly.Location
    ) | Select-Object -Unique
    Add-Type -ReferencedAssemblies $references -TypeDefinition @'
using System;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows.Automation;
namespace CleanScroll {
    public static class AutomationProbeNative {
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
        [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetClassNameW(IntPtr h, StringBuilder s, int count);
        [DllImport("user32.dll")] private static extern IntPtr GetDlgItem(IntPtr h, int id);
        [DllImport("user32.dll")] private static extern int GetDlgCtrlID(IntPtr h);
        [DllImport("user32.dll")] private static extern IntPtr GetParent(IntPtr h);
        [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll", SetLastError=true)]
        private static extern IntPtr SendMessageTimeoutW(IntPtr h, uint msg, UIntPtr wp, IntPtr lp,
            uint flags, uint timeout, out UIntPtr result);

        public static string ClassOf(IntPtr h) {
            var name = new StringBuilder(128);
            if (GetClassNameW(h, name, name.Capacity) == 0) throw new InvalidOperationException("Window class unavailable.");
            return name.ToString();
        }
        public static void OwnSettings(IntPtr h, uint pid) {
            uint owner;
            if (h == IntPtr.Zero || GetWindowThreadProcessId(h, out owner) == 0 || owner != pid ||
                ClassOf(h) != "CleanScrollSettings01" || !IsWindowVisible(h))
                throw new InvalidOperationException("Not the owned visible settings window.");
        }
        public static IntPtr Child(IntPtr settings, uint pid, int id) {
            OwnSettings(settings, pid);
            if (id != 210 && id != 211 && id != 100 && id != 101 && id != 102 && id != 103 && id != 105 && id != 106)
                throw new ArgumentOutOfRangeException("id");
            IntPtr child = GetDlgItem(settings, id);
            uint owner;
            string expectedClass = id == 210 || id == 211 ? "msctls_trackbar32" : "Button";
            if (child == IntPtr.Zero || GetWindowThreadProcessId(child, out owner) == 0 || owner != pid ||
                GetParent(child) != settings || GetDlgCtrlID(child) != id ||
                !String.Equals(ClassOf(child), expectedClass, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Not the owned control.");
            return child;
        }
        public static int Position(IntPtr settings, uint pid, int id) {
            if (id != 210 && id != 211) throw new ArgumentOutOfRangeException("id");
            IntPtr child = Child(settings, pid, id);
            UIntPtr result;
            // Read only: TBM_GETPOS. No native-message fallback for UIA actions.
            if (SendMessageTimeoutW(child, 0x0400, UIntPtr.Zero, IntPtr.Zero, 3, 500, out result) == IntPtr.Zero)
                throw new TimeoutException("Owned trackbar position query failed or timed out.");
            return checked((int)result.ToUInt64());
        }
    }
    public static class AutomationProbeBootstrap {
        // ProxyManager's default-provider discovery walks method.ReflectedType.
        // Keep a normal C# frame ahead of PowerShell's dynamic call sites.
        [MethodImpl(MethodImplOptions.NoInlining)]
        public static string RegisterWin32Providers() {
            AssemblyName name = typeof(AutomationElement).Assembly.GetName();
            name.Name = "UIAutomationClientsideProviders";
            ClientSettings.RegisterClientSideProviderAssembly(name);
            return Assembly.Load(name).FullName;
        }
    }
}
'@

    function Assert-OwnedWindow {
        $target.Refresh()
        if ($target.HasExited -or $target.StartTime.ToUniversalTime().Ticks -ne $StartTicks) {
            throw 'Target process identity changed.'
        }
        [CleanScroll.AutomationProbeNative]::OwnSettings($window,$TargetProcessId)
    }
    function Get-OwnedChild([int]$Id) {
        Assert-OwnedWindow
        return [CleanScroll.AutomationProbeNative]::Child($window,$TargetProcessId,$Id)
    }
    function Get-Element([int]$Id) {
        $child = Get-OwnedChild $Id
        # Deliberately called from PowerShell in both modes. Registered mode's
        # only difference is the explicit compiled provider bootstrap above.
        $element = [System.Windows.Automation.AutomationElement]::FromHandle($child)
        if ($null -eq $element) { throw "UIA returned no element for control $Id." }
        return [pscustomobject]@{ Id=$Id; Handle=$child; Element=$element }
    }
    function Assert-Control($Entry) {
        if ((Get-OwnedChild $Entry.Id) -ne $Entry.Handle) { throw 'Owned control was replaced.' }
    }
    function Read-Property($Entry,$Property) {
        Assert-Control $Entry
        return $Entry.Element.GetCurrentPropertyValue($Property)
    }
    function Get-Pattern($Entry,$Pattern) {
        Assert-Control $Entry
        $value = $null
        if (-not $Entry.Element.TryGetCurrentPattern($Pattern,[ref]$value) -or $null -eq $value) {
            throw "Control $($Entry.Id) lacks $($Pattern.ProgrammaticName)."
        }
        return $value
    }
    function Read-Position([int]$Id) {
        Assert-OwnedWindow
        return [CleanScroll.AutomationProbeNative]::Position($window,$TargetProcessId,$Id)
    }
    function Read-AllControls {
        foreach ($id in @(210,211,100,101,102,103,105,106)) {
            $item = [ordered]@{
                id=$id; class=$null; uia_name=$null; control_type=$null
                enabled=$null; focusable=$null; patterns=@(); native_position=$null
                range=$null; errors=@()
            }
            try {
                $entry = Get-Element $id
                Assert-Control $entry
                $item.class = [CleanScroll.AutomationProbeNative]::ClassOf($entry.Handle)
                $uiaPid = Read-Property $entry ([System.Windows.Automation.AutomationElement]::ProcessIdProperty)
                if ($uiaPid -ne [int]$TargetProcessId) { throw 'UIA element process identity differs.' }
                $item.uia_name = [string](Read-Property $entry ([System.Windows.Automation.AutomationElement]::NameProperty))
                $type = Read-Property $entry ([System.Windows.Automation.AutomationElement]::ControlTypeProperty)
                $item.control_type = $type.ProgrammaticName
                $item.enabled = [bool](Read-Property $entry ([System.Windows.Automation.AutomationElement]::IsEnabledProperty))
                $item.focusable = [bool](Read-Property $entry ([System.Windows.Automation.AutomationElement]::IsKeyboardFocusableProperty))
                Assert-Control $entry
                $item.patterns = @($entry.Element.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })
                if ($id -eq 210 -or $id -eq 211) {
                    $item.native_position = Read-Position $id
                    if ($item.control_type -ne 'ControlType.Slider') { $item.errors += 'Expected genuine UIA Slider.' }
                    $expectedName = if ($id -eq 210) { 'Speed' } else { 'Smoothing' }
                    if ($item.uia_name -ne $expectedName) { $item.errors += "Expected UIA name $expectedName." }
                    $pattern = Get-Pattern $entry ([System.Windows.Automation.RangeValuePattern]::Pattern)
                    Assert-Control $entry
                    $range = $pattern.Current
                    $item.range = [ordered]@{
                        value=$range.Value; minimum=$range.Minimum; maximum=$range.Maximum
                        read_only=$range.IsReadOnly
                    }
                    $minimum = if ($id -eq 210) { 50 } else { 40 }
                    $maximum = if ($id -eq 210) { 200 } else { 400 }
                    if ($item.range.minimum -ne $minimum -or $item.range.maximum -ne $maximum -or
                        $item.range.read_only -or $item.range.value -ne $item.native_position) {
                        $item.errors += 'UIA range/value differs from the native trackbar contract.'
                    }
                } else {
                    if ($item.control_type -ne 'ControlType.Button') { $item.errors += 'Expected genuine UIA Button.' }
                    if ([string]::IsNullOrWhiteSpace($item.uia_name)) { $item.errors += 'UIA button name is empty.' }
                    $null = Get-Pattern $entry ([System.Windows.Automation.InvokePattern]::Pattern)
                }
            } catch { $item.errors += $_.Exception.ToString() }
            [pscustomobject]$item
        }
    }
    function Assert-ControlResults($Controls) {
        if (@($Controls).Count -ne 8) { throw 'Incomplete UIA control collection.' }
        $bad = @($Controls | Where-Object { @($_.errors).Count -ne 0 })
        if ($bad.Count -ne 0) {
            throw ('UIA contract failed for controls: ' + (($bad | ForEach-Object { $_.id }) -join ', '))
        }
    }
    function Read-Settings {
        Assert-OwnedWindow
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Software\CleanScroll',$false)
        if ($null -eq $key) { return [pscustomobject]@{ present=$false; hex=$null } }
        try {
            $bytes = $key.GetValue('SettingsV1',$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if ($null -eq $bytes) { return [pscustomobject]@{ present=$false; hex=$null } }
            if ($key.GetValueKind('SettingsV1') -ne [Microsoft.Win32.RegistryValueKind]::Binary -or
                $bytes -isnot [byte[]] -or $bytes.Length -ne 8) { throw 'Unexpected SettingsV1 encoding.' }
            return [pscustomobject]@{ present=$true; hex=[BitConverter]::ToString($bytes).Replace('-','') }
        } finally { $key.Dispose() }
    }
    function Expected-Hex([int]$Speed,[int]$Smoothing,[bool]$Fine,[bool]$Fluid) {
        [byte[]]$bytes = @(1,0,[int]$Fine,[int]$Fluid,($Speed -band 255),($Speed -shr 8),($Smoothing -band 255),($Smoothing -shr 8))
        return [BitConverter]::ToString($bytes).Replace('-','')
    }
    function Wait-State([int]$Speed,[int]$Smoothing,[bool]$Fine,[bool]$Fluid) {
        $expected = Expected-Hex $Speed $Smoothing $Fine $Fluid
        $clock = [Diagnostics.Stopwatch]::StartNew()
        do {
            $nativeSpeed = Read-Position 210
            $nativeSmoothing = Read-Position 211
            $settings = Read-Settings
            if ($nativeSpeed -eq $Speed -and $nativeSmoothing -eq $Smoothing -and $settings.hex -eq $expected) {
                return [pscustomobject]@{ settings_hex=$settings.hex; speed=$nativeSpeed; smoothing=$nativeSmoothing; waited_ms=$clock.ElapsedMilliseconds }
            }
            Start-Sleep -Milliseconds 75
        } while ($clock.Elapsed.TotalSeconds -lt 6)
        throw "UIA action was not reflected in native positions and SettingsV1 within six seconds; expected $expected."
    }
    function Invoke-OwnedButton([int]$Id) {
        if ($Id -notin @(101,105,106)) { throw 'Only Fine/Classic/Fluid may be exercised.' }
        $entry = Get-Element $Id
        $pattern = Get-Pattern $entry ([System.Windows.Automation.InvokePattern]::Pattern)
        Assert-Control $entry
        $pattern.Invoke()
    }
    function Set-OwnedRange([int]$Id,[double]$Value) {
        if ($Id -notin @(210,211)) { throw 'Only owned trackbars may be changed.' }
        $entry = Get-Element $Id
        $pattern = Get-Pattern $entry ([System.Windows.Automation.RangeValuePattern]::Pattern)
        Assert-Control $entry
        $pattern.SetValue($Value)
    }

    Assert-OwnedWindow
    if ($ProviderMode -eq 'Registered') {
        $report.provider_assembly = [CleanScroll.AutomationProbeBootstrap]::RegisterWin32Providers()
    }
    $report.initial_controls = @(Read-AllControls)
    $report.controls = $report.initial_controls
    Assert-ControlResults $report.initial_controls

    if ($Exercise) {
        $toggle = @($report.initial_controls | Where-Object { $_.id -eq 100 })[0]
        $fine = @($report.initial_controls | Where-Object { $_.id -eq 101 })[0]
        $classic = @($report.initial_controls | Where-Object { $_.id -eq 105 })[0]
        if ($toggle.uia_name -ne 'Enable smoothing' -or $fine.uia_name -ne 'Fine wheel steps: on' -or
            $classic.uia_name -ne 'Classic (selected)') {
            throw 'Exercise requires smoothing off, Fine on, and Classic selected in the disposable fixture.'
        }
        $initialSmoothing = Read-Position 211
        Set-OwnedRange 210 137
        $state = Wait-State 137 $initialSmoothing $true $false
        $report.exercises += [ordered]@{ action='RangeValue.SetValue'; id=210; requested=137; observed=$state }
        Set-OwnedRange 211 237
        $state = Wait-State 137 237 $true $false
        $report.exercises += [ordered]@{ action='RangeValue.SetValue'; id=211; requested=237; observed=$state }
        Invoke-OwnedButton 101
        $state = Wait-State 137 237 $false $false
        $report.exercises += [ordered]@{ action='Invoke'; id=101; expected='Fine off'; observed=$state }
        Invoke-OwnedButton 101
        $state = Wait-State 137 237 $true $false
        $report.exercises += [ordered]@{ action='Invoke'; id=101; expected='Fine on'; observed=$state }
        Invoke-OwnedButton 106
        $state = Wait-State 137 237 $true $true
        $report.exercises += [ordered]@{ action='Invoke'; id=106; expected='Fluid selected'; observed=$state }
        Invoke-OwnedButton 105
        $state = Wait-State 137 237 $true $false
        $report.exercises += [ordered]@{ action='Invoke'; id=105; expected='Classic selected'; observed=$state }
        $report.controls = @(Read-AllControls)
        Assert-ControlResults $report.controls
    }
    $report.values = [ordered]@{ speed=(Read-Position 210); smoothing=(Read-Position 211) }
    $report.settings_hex = (Read-Settings).hex
    Assert-OwnedWindow
    $report.status = 'passed'
} catch {
    $report.error = $_.Exception.ToString()
    $report.diagnostics += [ordered]@{ stage='probe'; message=$_.Exception.Message }
} finally {
    if ($null -ne $target) { $target.Dispose() }
    $report.finished_utc = [DateTime]::UtcNow.ToString('o')
    $json = $report | ConvertTo-Json -Depth 14
    $stream = [IO.File]::Open($OutputPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try {
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json)
        $stream.Write($bytes,0,$bytes.Length)
    } finally { $stream.Dispose() }
}
if ($report.status -ne 'passed') { exit 1 }
