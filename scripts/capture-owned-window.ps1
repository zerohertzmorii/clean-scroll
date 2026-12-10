#requires -Version 5.1
# One disposable, deadline-bounded diagnostic subprocess, never a desktop capture.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][uint32]$TargetProcessId,
    [Parameter(Mandatory=$true)][long]$StartTicks,
    [Parameter(Mandatory=$true)][long]$WindowHandle,
    [Parameter(Mandatory=$true)][string]$OutputPath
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
            if ($target.HasExited) { throw 'Target process exited during capture.' }
            $stream=[IO.File]::Open($OutputPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            try { $bitmap.Save($stream,[Drawing.Imaging.ImageFormat]::Png) }
            finally { $stream.Dispose() }
        } finally { $graphics.Dispose() }
    } finally { $bitmap.Dispose() }
} finally { $target.Dispose() }
