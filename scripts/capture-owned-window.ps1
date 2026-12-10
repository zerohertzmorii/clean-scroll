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
        public static bool Render(IntPtr window, uint processId, IntPtr hdc) {
            Own(window, processId);
            return PrintWindow(window, hdc, 2);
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
            try { if (![CleanScroll.CaptureWindow]::Render($window,$TargetProcessId,$dc)) { throw 'PrintWindow failed.' } }
            finally { $graphics.ReleaseHdc($dc) }
            $colors=[Collections.Generic.HashSet[int]]::new()
            for ($y=0;$y -lt $height;$y+=8) {
                for ($x=0;$x -lt $width;$x+=8) { [void]$colors.Add($bitmap.GetPixel($x,$y).ToArgb()) }
            }
            if ($colors.Count -lt 5) { throw 'Rendered image is uniform or incomplete.' }
            # The Win10 return contained a colorful parent but completely blank
            # labels, trackbars and Exit. Check those actual child rectangles,
            # not a golden image or a ClearType-dependent color threshold.
            $controlIds = if ($LegacyLabels) { @(210,211,103) } else { @(212,210,213,211,103) }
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
                if (!$varied) { throw "Owned control $id is blank in the screenshot." }
                Write-Host "Rendered control $id is nonuniform and inside ${width}x${height}."
            }
            $after=[CleanScroll.CaptureWindow]::Bounds($window,$TargetProcessId)
            if ($after.Left -ne $bounds.Left -or $after.Top -ne $bounds.Top -or
                $after.Right -ne $bounds.Right -or $after.Bottom -ne $bounds.Bottom) {
                throw 'Window geometry changed during capture; no stable image accepted.'
            }
            if ($target.HasExited) { throw 'Target process exited during capture.' }
            $stream=[IO.File]::Open($OutputPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            try { $bitmap.Save($stream,[Drawing.Imaging.ImageFormat]::Png) }
            finally { $stream.Dispose() }
        } finally { $graphics.Dispose() }
    } finally { $bitmap.Dispose() }
    } finally { [void][CleanScroll.CaptureWindow]::SetThreadDpiAwarenessContext($previousDpi) }
} finally { $target.Dispose() }
