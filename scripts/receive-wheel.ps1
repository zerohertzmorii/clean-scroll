#requires -Version 5.1
# Foreground-only manual wheel receiver. No global hook, input injection,
# device identifiers, window titles, network access or registry writes.
[CmdletBinding()]
param(
    [string]$OutputPath,
    [ValidateRange(5,1800)][int]$DurationSeconds=60,
    [ValidateRange(100,100000)][int]$MaxEvents=20000,
    [switch]$CompileOnly
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
    throw 'Windows is required.'
}
if ($PSVersionTable.PSEdition -ne 'Desktop') {
    throw 'Run this receiver in Windows PowerShell 5.1.'
}
if (-not $CompileOnly) {
    if (-not $OutputPath) { throw 'Specify a new local OutputPath.' }
    $OutputPath=$ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
    if (Test-Path -LiteralPath $OutputPath) { throw 'Output already exists.' }
    if (-not (Test-Path -LiteralPath (Split-Path -Parent $OutputPath) -PathType Container)) {
        throw 'Output directory must already exist.'
    }
}
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
if ($null -eq ('CleanScroll.WheelReceiver' -as [type])) {
    Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;

namespace CleanScroll {
    public sealed class WheelRecord {
        public long ticks;
        public string source;
        public int delta;
        public bool horizontal;
        public bool focused;
    }

    public sealed class WheelReceiver : Form {
        [StructLayout(LayoutKind.Sequential)]
        private struct RawDevice {
            public ushort usagePage, usage;
            public uint flags;
            public IntPtr target;
        }
        [StructLayout(LayoutKind.Sequential)]
        private struct RawHeader {
            public uint type, size;
            public IntPtr device, parameter;
        }
        [DllImport("user32.dll", SetLastError=true)]
        private static extern bool RegisterRawInputDevices(RawDevice[] devices, uint count, uint size);
        [DllImport("user32.dll", SetLastError=true)]
        private static extern uint GetRawInputData(IntPtr raw, uint command, IntPtr data,
            ref uint size, uint headerSize);

        private readonly Stopwatch clock = Stopwatch.StartNew();
        private readonly List<WheelRecord> records = new List<WheelRecord>();
        private readonly Timer timer = new Timer();
        private readonly int limit;
        private IntPtr buffer = IntPtr.Zero;
        public bool RawRegistered { get; private set; }
        public int RawReadErrors { get; private set; }
        public bool LimitReached { get; private set; }
        public long Frequency { get { return Stopwatch.Frequency; } }
        public long ElapsedTicks { get { return clock.ElapsedTicks; } }
        public WheelRecord[] Records { get { return records.ToArray(); } }

        public WheelReceiver(int seconds, int maximum) {
            limit=maximum;
            Text="Clean Scroll - manual wheel receiver";
            ClientSize=new Size(650,300);
            StartPosition=FormStartPosition.CenterScreen;
            buffer=Marshal.AllocHGlobal(1024);
            timer.Interval=checked(seconds*1000);
            timer.Tick += delegate { timer.Stop(); Close(); };
        }
        protected override void OnShown(EventArgs e) {
            base.OnShown(e);
            // No INPUTSINK or EXINPUTSINK: never request background raw input.
            var device=new RawDevice { usagePage=1, usage=2, flags=0, target=Handle };
            RawRegistered=RegisterRawInputDevices(new [] { device },1,(uint)Marshal.SizeOf(typeof(RawDevice)));
            clock.Restart();
            timer.Start();
            Invalidate();
        }
        protected override void OnPaint(PaintEventArgs e) {
            base.OnPaint(e);
            string message="Keep the pointer here and use a physical mouse.\n"
                +"Test isolated notches first, with a pause between gestures.\n"
                +"Raw input: "+(RawRegistered?"registered (foreground only)":"unavailable")+"\n"
                +"The receiver records delivered wheel messages, not pixels.\n"
                +"Close this window to end the capture.";
            e.Graphics.DrawString(message,Font,Brushes.Black,new RectangleF(20,20,610,260));
        }
        private void Record(long ticks, string source, bool horizontal, int delta) {
            if (delta==0 || LimitReached) return;
            if (records.Count>=limit) {
                LimitReached=true;
                timer.Stop();
                BeginInvoke(new MethodInvoker(Close));
                return;
            }
            records.Add(new WheelRecord { ticks=ticks, source=source, horizontal=horizontal,
                delta=delta, focused=ContainsFocus });
        }
        protected override void WndProc(ref Message m) {
            long ticks=clock.ElapsedTicks;
            if (m.Msg==0x020A || m.Msg==0x020E) {
                int delta=unchecked((short)((m.WParam.ToInt64()>>16)&0xffff));
                Record(ticks,"delivered",m.Msg==0x020E,delta);
            } else if (m.Msg==0x00FF && RawRegistered && ContainsFocus
                       && (m.WParam.ToInt64()&0xff)==0 && buffer!=IntPtr.Zero) {
                // RAWINPUTHEADER is pointer-size dependent. RAWMOUSE's
                // button flags/data are at offsets 4/6 after the header.
                uint header=(uint)Marshal.SizeOf(typeof(RawHeader)), size=1024;
                uint bytes=GetRawInputData(m.LParam,0x10000003,buffer,ref size,header);
                if (bytes==uint.MaxValue || bytes<header || bytes>1024) RawReadErrors++;
                else if (Marshal.ReadInt32(buffer)==0 && bytes>=header+24) {
                    int flags=(ushort)Marshal.ReadInt16(buffer,(int)header+4);
                    int delta=Marshal.ReadInt16(buffer,(int)header+6);
                    if ((flags&0x0400)!=0) Record(ticks,"raw",false,delta);
                    if ((flags&0x0800)!=0) Record(ticks,"raw",true,delta);
                }
            }
            // RIM_INPUT requires normal default processing for cleanup.
            base.WndProc(ref m);
        }
        protected override void Dispose(bool disposing) {
            if (disposing) { timer.Stop(); timer.Dispose(); }
            if (buffer!=IntPtr.Zero) { Marshal.FreeHGlobal(buffer); buffer=IntPtr.Zero; }
            base.Dispose(disposing);
        }
    }
}
'@
}
if ($CompileOnly) {
    Write-Output 'Receiver C# compilation succeeded (no capture executed).'
    return
}
$form=New-Object CleanScroll.WheelReceiver($DurationSeconds,$MaxEvents)
try {
    [void]$form.ShowDialog()
    $report=[ordered]@{
        schema=1
        status=if ($form.LimitReached -or -not $form.RawRegistered -or $form.RawReadErrors -ne 0) {'incomplete'} else {'collected'}
        clock='Stopwatch/QPC; message receipt, not sensor or display latency'
        frequency=$form.Frequency
        elapsed_ticks=$form.ElapsedTicks
        raw_registered=$form.RawRegistered
        raw_read_errors=$form.RawReadErrors
        limit_reached=$form.LimitReached
        records=@($form.Records)
    }
    $json=$report | ConvertTo-Json -Depth 5
    $stream=[IO.File]::Open($OutputPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try {
        $writer=New-Object IO.StreamWriter($stream,(New-Object Text.UTF8Encoding($false)))
        try { $writer.WriteLine($json) } finally { $writer.Dispose() }
    } finally { $stream.Dispose() }
    Write-Output "Capture status: $($report.status); records: $($report.records.Count)"
} finally { $form.Dispose() }
