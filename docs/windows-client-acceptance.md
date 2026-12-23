# Windows client acceptance and resource measurements

This procedure records Windows client testing for the preview and future stable
release. It is not a passed test report. Linux support is separate.
The original comparison baseline is commit
[`6bd1ffc76657525569c6ba4708b78b70803f7a59`](https://github.com/zerohertzmorii/clean-scroll/commit/6bd1ffc76657525569c6ba4708b78b70803f7a59).

## Evidence boundary

| Environment | What it can establish | What it does not establish |
|---|---|---|
| Windows Server 2022/2025 CI | Build, deterministic regressions, isolated Registry/installer checks, resource-collector smoke, short idle observations | Windows 10/11 client acceptance, normal-user UAC behavior, physical mouse behavior |
| Interactive Windows client | Real UI, lifecycle, package, native process-resource and physical-input observations | Support for an untested OS/device/desktop combination |
| Deterministic scroll model | Timing, rounding, accounting and scheduling invariants for the supplied events | Real hook overhead, application delivery, sensor or display latency |

GitHub documents administrator privileges and disabled UAC on its hosted Windows
VMs. Its Server image results cannot be relabeled as normal-user client results.
See [GitHub runner reference](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)
and the [Windows Server 2025 image inventory](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md).

The CI measurements compare a pinned reference with the candidate
on the **same hosted runner**, in alternating ABBA order. It samples three idle
states: smoothing disabled with settings closed, disabled with settings visible,
and Classic enabled with settings closed. This is a short Server observation,
not an active-scroll benchmark, a ten-minute client idle test, or a release gate
pass. Refer to the corresponding workflow log and JSON artifacts for executed
durations, hashes and results. The design alone is not evidence that a run passed.
The hosted comparison does not quantify the total change from the original
v0.26 baseline; that needs its own comparable client measurements.

`scripts/measure-ci-idle.ps1` performs those 12 short runs (12 seconds sampled
after 2 seconds of warmup). It refuses non-hosted environments, an existing app
window/mutex or existing `SettingsV1`; it seeds only the defined temporary
preferences and removes them only if the value still exactly matches. It starts
each supplied EXE, checks its own settings button before and after collection,
and closes only that process. Unexpected settings changes are preserved and fail
the run. No mouse input is generated. `ci-idle-summary.json` associates each raw
report with the state checks, artifact identity and cleanup/result status. The
button checks establish the application's local enabled state, not continued
Windows hook registration. These observations cannot prove physical input works.

Planned client coverage. Partial observations below refer to earlier development
builds, not an unrestricted acceptance of the packaged preview:

| Target | Function/UI/session | Installer/autostart | Resources and latency |
|---|---|---|---|
| Windows 10 22H2 x64 | Partial | Not executed | Idle only, partial |
| Windows 11 25H2 x64 | Not executed | Not executed | Not executed |
| Windows 11 26H2 x64 | Not executed | Not executed | Not executed |

Record edition, full OS build and update revision, architecture, CPU, RAM,
power plan/AC state, mouse model and driver, display/DPI, target applications,
inactive-window scrolling, privilege level and foreground session. List missing
hardware explicitly. Check current availability of a planned OS before running it;
the table does not substitute for the recorded machine's actual version.

## Artifact and settings identity

Use the exact packaged candidate EXE for functional, resource and package tests.
Record its commit, SHA-256, byte length, Rust/GNU/Inno versions and CI run link.
Rebuilding later creates a new artifact identity and requires the appropriate
rechecks. The published package version is not a unique identifier for this
development branch. Also hash the baseline EXE.

Run reference and candidate **sequentially on the same machine**. They share the
single-instance guard and preferences. For portable tests on an existing account, back up and restore only the app's
preferences. Reserve destructive installation or session tests for a disposable
environment. Keep speed, nominal smoothing, Classic/Fluid, fine-wheel
bypass, enabled state, settings-window visibility, power plan and target workload
the same within each comparison. Test normal-user operation with UAC enabled
first; elevated target applications are a separate case.

## Collect CPU, memory and object counts

`scripts/measure-resources.ps1` attaches to a supplied PID. It does not start or
stop Clean Scroll, alter settings, or generate input. Requires Windows and
PowerShell 5.1 or later. A successful collection does not attest that smoothing
was enabled or that the hook remained installed. Observe and record that state.

Example after starting the selected artifact and setting the required state:

```powershell
$exe = (Resolve-Path '.\candidate\Clean Scroll.exe').Path
$expectedHash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash
$app = Start-Process -FilePath $exe -PassThru
# Configure the app through its normal UI, then leave it in the chosen scenario.
New-Item -ItemType Directory -Path '.\measurements' -ErrorAction SilentlyContinue | Out-Null
.\scripts\measure-resources.ps1 -ProcessId $app.Id `
  -Label 'candidate-run-01' -Scenario 'idle-enabled-settings-closed' `
  -Settings 'Classic; speed=100; nominal=160ms; fine bypass=on; enabled=on' `
  -ExpectedSha256 $expectedHash -WarmupSeconds 30 -DurationSeconds 600 `
  -OutputPath '.\measurements\candidate-idle-closed-01.json'
# Quit this exact app normally through its tray before starting the other build.
```

An existing output file or mismatched expected hash is rejected. The output
directory must already exist. The script holds the process identity and reports
an incomplete collection if it exits. Unreadable counters are `null` with an
explanation in `unavailable`; they are not reported as zero. Check `status`,
`unavailable` and `failure` before using any numbers. The CI smoke tests sampling
with an isolated sleeping PowerShell process, hash rejection and no-overwrite
behavior; its figures are not Clean Scroll performance measurements.

The JSON contains raw timestamped samples and per-counter first/last/min/max/mean.
CPU is **the increase in process CPU milliseconds during the sampled interval**,
not the process lifetime total. `cpu_percent_one_logical_core` is
`100 * cpu_delta_ms / observed_duration_ms`; 100% means one logical core. It is
not Task Manager's machine-normalized percentage. A measured zero can be below
CPU accounting resolution. Working Set includes resident shared and private
pages; Private Bytes are reported separately. Neither alone is a leak diagnosis.
Thread, process-handle, GDI-object and USER-object counts help identify lifetime
growth. Polling is an additional workload, so preserve the same collector and
interval for both versions.

Sources: [CPU time](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.process.totalprocessortime),
[Working Set](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.process.workingset64),
[Private Bytes](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.process.privatememorysize64),
[GUI resources](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getguiresources).

## Comparison procedure

1. Define tolerances and the exact scenario before inspecting candidate results.
   Record what degree of CPU, memory or latency regression is acceptable and why.
2. Warm up each run for 30 seconds. For active scenarios collect five 60-second
   runs per build. Alternate order, for example `A B B A A B B A A B` (five each).
   Keep background activity and power state comparable; note interruptions.
3. Collect a ten-minute idle run with settings closed and another with settings
   visible for each build. Distinguish smoothing off from smoothing enabled but
   idle. Repeat an unexpected result before attributing it to the code.
4. Exercise 100 settings open/close and start/stop cycles. Compare object counts
   at equivalent settled points, not a hidden window against an open window.
   Inspect the raw series for sustained growth; a single end-minus-start delta
   does not establish or disprove a leak.
5. Active scenarios: Classic and Fluid, speed 50/100/200, nominal smoothing
   40/160/400 ms, both axes, reversals, bursts and fine-delta bypass. Distribute
   combinations sensibly across runs rather than claiming an unrun cross-product.
6. Describe how input was produced and counted. Manual mouse runs are useful
   physical checks but are not perfectly repeatable. Keep deterministic core
   traces separate. `SendInput` is not a substitute for physical capture:
   Clean Scroll deliberately bypasses events marked as injected.
7. Report individual runs and their spread before a summary. For each claim name
   the scenario, hardware, sample size and artifact hashes. Do not extrapolate a
   short CI idle run or a pure-core benchmark to overall desktop CPU/RAM savings.

## Wakeups, context switches and delivery latency

The collector does not measure scheduler wakeups or input delivery latency.
For a concrete CPU/scheduling anomaly, use a separate short ETW recording with
Windows Performance Recorder and inspect the target process/thread in WPA.
In an appropriate tracing console, inspect existing recordings first:

```powershell
wpr -status
wpr -profiles
# Start only if no unrelated recording is active and CPU is an available profile.
wpr -start CPU
# Reproduce the bounded scenario, typically 30-60 seconds.
wpr -stop '.\measurements\candidate-cpu.etl' 'Clean Scroll candidate, recorded scenario'
```

Never cancel someone else's recording. Keep Clean Scroll running as the normal
test user even if tracing needs an elevated console. Check lost events and filter
by the target process identity and measured time range. WPA's CPU Usage (Precise)
uses context-switch data and can show wait/ready/running behavior. A context-switch
count is not automatically a count of the application's timer wakeups. Use thread
stacks and timing to identify causes. Trace overhead is another reason to run
resource comparisons both without tracing and, when needed, with identical tracing.

Sources: [WPR command-line options](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/wpr-command-line-options),
[CPU analysis in WPA](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/cpu-analysis).

For input-to-delivery latency, use an instrumented receiving test window and
unambiguously matched physical input events. Record the timestamp basis, event
count, first-delivery latency, output intervals/jitter and intentional tail
duration separately. Report p50/p95/p99 only with enough observed events and the
sample count; a few manual notches do not support a meaningful p99. Sensor latency
and visible display response are different measurements. This receiver/physical
test is still a native acceptance requirement, not provided by the resource
collector. See [injected flags](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-msllhookstruct)
and [SendInput's integrity limits](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput).


### Manual instrumented wheel receiver (candidate tool)

`scripts/receive-wheel.ps1` is a bounded, foreground-only Windows PowerShell
5.1 receiver. It requests normal foreground Raw Input (no background input
sink) and separately records wheel messages delivered to its own window. It
records only axis, signed delta, QPC-derived message-receipt ticks and focus;
no device identifiers, mouse coordinates, other buttons or window titles.
It never injects input or changes Clean Scroll settings. Use a private, new
output path and keep the raw report outside the repository.

```powershell
.\scripts\receive-wheel.ps1 -DurationSeconds 60 -OutputPath '.\measurements\wheel-run-01.json'
```

Start with smoothing disabled and isolated physical notches with long pauses.
Verify Raw Input coverage, signs and sums against delivered messages before
using the receiver with smoothing enabled. Repeat each axis and profile at
identical settings. Only pair clearly isolated, uniquely matched gestures;
Raw Input and wheel-message notification order is not a guaranteed sensor
clock. Negative or ambiguous differences, missing raw observations, focus
changes, truncation or registration/read errors are inconclusive, not passes.
Report first-delivery difference and intervals separately, never sensor or
visible-display latency. Bursts, modifiers and inactive-window behavior need
separate observations; do not infer them from an isolated-notch trace. The
receiver itself requires compilation and Windows client qualification before
its reports can be accepted.

## Functional acceptance record

For each row, record `passed`, `failed`, `not executed` or `out of scope`, with
OS build, exact artifact hash, reproduction steps and observed result.

| Group | Required observations |
|---|---|
| Input and profiles | Correct sign/distance on both axes; nominal versus effective profile duration; fine events and zero-rounded intermediate frames preserve the defined behavior |
| Context and overload | Ctrl/Shift/Alt before/during/after tail; foreground/hover/focus/capture changes; inactive-window scrolling on/off; full budget, reversals and late worker; cancelled distance accounted |
| Failures and status | Start/worker/output failures visible; no claim that a live thread proves a live hook; later physical input passes; no duplicate resend after an ambiguous partial send |
| UI lifetime | Repeated windows and start/stop; modal error/tray-menu activity; queued close/timer events; no hangs or ongoing object-count growth |
| Session and devices | Lock/unlock, suspend/resume, hibernation if available; reconnect mouse; touchpad and multiple devices where available; no stale replay |
| Desktop | Explorer restart/tray recovery; 100/150/200% DPI; multiple monitors and high refresh where available; stop remains accessible |
| Applications | Instrumented receiver, Explorer, Chromium and Gecko; terminal if relevant; normal/elevated target behavior documented |
| Installation | Fresh/repeated install; running-instance and existing-directory refusal; own/foreign/malformed/stale autostart; explicit repair; real sign-in; portable moves; denied writes; own-only cleanup; retained settings |

The three normally ignored global-hook tests remain a separate, serialized
activity. CI explicitly selects them on a disposable hosted interactive desktop;
they do not become part of the ordinary test invocation or run on arbitrary
self-hosted desktops. A full client report, including actual input delivery and comparable resource
results, is required before promoting a preview to a stable Windows release.

## Evidence handling

Keep raw client evidence in a private location outside the repository. Review
reports before sharing: omit account names, home paths, device or monitor IDs,
unrelated window titles, registry exports, machine names and credentials. Do
not upload client RETURN archives as release assets or public CI artifacts.
Publish sanitized technical observations and limitations only; the original
private evidence remains available for authorized review.
