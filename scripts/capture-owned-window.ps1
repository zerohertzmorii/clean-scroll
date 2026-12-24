#requires -Version 5.1
# One disposable, deadline-bounded diagnostic subprocess, never a desktop capture.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][uint32]$TargetProcessId,
    [Parameter(Mandatory=$true)][long]$StartTicks,
    [Parameter(Mandatory=$true)][long]$WindowHandle,
    [Parameter(Mandatory=$true)][string]$OutputPath,
    [switch]$LegacyLabels
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::UserInteractive) {
    throw 'Only the disposable hosted Windows desktop is supported.'
}
$target=[Diagnostics.Process]::GetProcessById([int]$TargetProcessId)
try {
    [void]$target.Handle
    if ($target.HasExited -or $target.StartTime.ToUniversalTime().Ticks -ne $StartTicks) { throw 'Target process identity changed.' }
    Add-Type -AssemblyName System.Drawing
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
namespace CleanScroll {
    public static class CaptureWindow {
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window,out uint processId);
        [DllImport("user32.dll",CharSet=CharSet.Unicode)]
        private static extern int GetClassNameW(IntPtr window,StringBuilder name,int length);
        private static void Own(IntPtr window,uint processId) {
            uint owner;
            var name=new StringBuilder(128);
            if(window==IntPtr.Zero || GetWindowThreadProcessId(window,out owner)==0 || owner!=processId ||
                GetClassNameW(window,name,name.Capacity)==0 || name.ToString()!="CleanScrollSettings01")
                throw new InvalidOperationException("Not the owned settings window.");
        }
        [StructLayout(LayoutKind.Sequential)]
        public struct Rect { public int Left, Top, Right, Bottom; }
        [DllImport("user32.dll")]
        private static extern bool GetWindowRect(IntPtr window, out Rect rect);
        [DllImport("user32.dll")]
        private static extern bool PrintWindow(IntPtr window, IntPtr hdc, uint flags);
        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")]
        private static extern IntPtr GetDlgItem(IntPtr window,int id);
        [DllImport("user32.dll")]
        private static extern IntPtr GetParent(IntPtr window);
        [DllImport("user32.dll",SetLastError=true)]
        public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
        public static Rect ChildBounds(IntPtr window,uint processId,int id) {
            Own(window,processId);
            var child=GetDlgItem(window,id);
            uint owner;
            Rect r;
            if(child==IntPtr.Zero || GetParent(child)!=window ||
                GetWindowThreadProcessId(child,out owner)==0 || owner!=processId ||
                !IsWindowVisible(child) || !GetWindowRect(child,out r))
                throw new InvalidOperationException("Missing owned control: "+id);
            return r;
        }
        public static Rect Bounds(IntPtr window, uint processId) {
            Own(window, processId);
            Rect r;
            if (!IsWindowVisible(window) || !GetWindowRect(window, out r)) throw new InvalidOperationException("Window is not visible.");
            return r;
        }
        public static bool Render(IntPtr window, uint processId, IntPtr hdc, uint flags) {
            Own(window, processId);
            return PrintWindow(window, hdc, flags);
        }

    }
}
'@
    $window=[IntPtr]::new($WindowHandle)
    # HWND existence alone is not a completed first frame. This waits for the
    # owned GUI process to finish startup; it does not change desktop settings.
    if (!$target.WaitForInputIdle(3000)) { throw 'Owned GUI did not become input-idle within three seconds.' }
    $previousDpi=[CleanScroll.CaptureWindow]::SetThreadDpiAwarenessContext([IntPtr]::new(-4))
    if ($previousDpi -eq [IntPtr]::Zero) { throw 'Could not establish physical, per-monitor screenshot coordinates.' }
    try {
        # Retain rejected captures. Try the full-content request first, then
        # the documented default PrintWindow mode. Both must meet the same
        # owned-window geometry and non-uniform-control criteria.
        for ($attempt=1; $attempt -le 2; $attempt++) {
            $bounds=[CleanScroll.CaptureWindow]::Bounds($window,$TargetProcessId)
            $width=$bounds.Right-$bounds.Left
            $height=$bounds.Bottom-$bounds.Top
            if ($width -lt 100 -or $height -lt 100 -or $width -gt 4096 -or $height -gt 4096) { throw "Invalid screenshot dimensions: ${width}x${height}" }
            $bitmap=[Drawing.Bitmap]::new($width,$height)
            try {
                $graphics=[Drawing.Graphics]::FromImage($bitmap)
                try {
                    $graphics.Clear([Drawing.Color]::FromArgb(219,17,212))
                    $dc=$graphics.GetHdc()
                    $flags = if ($attempt -eq 1) { [uint32]2 } else { [uint32]0 }
                    try { if (![CleanScroll.CaptureWindow]::Render($window,$TargetProcessId,$dc,$flags)) { throw "PrintWindow failed (flags=$flags)." } }
                    finally { $graphics.ReleaseHdc($dc) }
                    $colors=[Collections.Generic.HashSet[int]]::new()
                    for ($y=0;$y -lt $height;$y+=8) {
                        for ($x=0;$x -lt $width;$x+=8) { [void]$colors.Add($bitmap.GetPixel($x,$y).ToArgb()) }
                    }
                    $blank=[Collections.Generic.List[int]]::new()
                    # The older reference uses a different layout. Current candidates
                    # must render all ten native controls, including autostart.
                    $controlIds = if ($LegacyLabels) { @(210,211,103) } else { @(100,105,106,212,210,213,211,101,102,103) }
                    foreach ($id in $controlIds) {
                        $r=[CleanScroll.CaptureWindow]::ChildBounds($window,$TargetProcessId,$id)
                        $left=$r.Left-$bounds.Left
                        $top=$r.Top-$bounds.Top
                        $right=$r.Right-$bounds.Left
                        $bottom=$r.Bottom-$bounds.Top
                        if ($left -lt 0 -or $top -lt 0 -or $right -gt $width -or $bottom -gt $height -or
                            $right-$left -le 4 -or $bottom-$top -le 4) {
                            throw "Owned control $id is missing or clipped in the screenshot."
                        }
                        $first=$bitmap.GetPixel($left+2,$top+2).ToArgb()
                        $varied=$false
                        for ($y=$top+2;$y -lt $bottom-2 -and !$varied;$y++) {
                            for ($x=$left+2;$x -lt $right-2;$x++) {
                                if ($bitmap.GetPixel($x,$y).ToArgb() -ne $first) { $varied=$true; break }
                            }
                        }
                        if (!$varied) { $blank.Add($id) }
                    }
                    $after=[CleanScroll.CaptureWindow]::Bounds($window,$TargetProcessId)
                    if ($after.Left -ne $bounds.Left -or $after.Top -ne $bounds.Top -or
                        $after.Right -ne $bounds.Right -or $after.Bottom -ne $bounds.Bottom) {
                        throw 'Window geometry changed during capture; no stable image accepted.'
                    }
                    if ($target.HasExited) { throw 'Target process exited during capture.' }
                    $valid=$colors.Count -ge 5 -and $blank.Count -eq 0
                    $destination=if ($valid) { $OutputPath } else { $OutputPath + ".rejected-$attempt.png" }
                    $stream=[IO.File]::Open($destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
                    try { $bitmap.Save($stream,[Drawing.Imaging.ImageFormat]::Png) }
                    finally { $stream.Dispose() }
                    if ($valid) {
                        Write-Host "Capture attempt $attempt passed (flags=$flags): $($controlIds.Count) controls inside $($width)x$($height)."
                        break
                    }
                    Write-Warning "Capture attempt $attempt incomplete (flags=$flags). Uniform controls: $($blank -join ','); sampled colors: $($colors.Count)."
                    if ($attempt -eq 2) { throw 'Both owned-window capture attempts were incomplete.' }
                } finally { $graphics.Dispose() }
            } finally { $bitmap.Dispose() }
            Start-Sleep -Milliseconds 300
        }
    } finally { [void][CleanScroll.CaptureWindow]::SetThreadDpiAwarenessContext($previousDpi) }
} finally { $target.Dispose() }
