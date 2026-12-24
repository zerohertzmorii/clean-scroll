# Development

Clean Scroll has one Windows executable, built with Rust and windows-sys.
There is no embedded web view or GUI runtime.

## Source layout

| File | Responsibility |
| --- | --- |
| `src/main.rs`, `src/app_events.rs` | Tray, application commands, message queue and lifetime |
| `src/ui.rs` | Native settings controls, layout, drawing and accessibility |
| `src/wheel_hook.rs` | Mouse hook, worker thread, timers and output |
| `src/scroll_context.rs` | Input context, generations and bounded queue |
| `src/scroll_timing.rs`, `src/smoothing.rs` | Impulse timing and interpolation |
| `src/scroll_budget.rs` | Admission budget and distance accounting |
| `src/preferences.rs`, `src/autostart.rs` | Per-user preferences and startup-entry ownership |

## Scrolling

The hook accepts physical wheel events, ignoring injected events. Ctrl, Shift
and Alt, unavailable context and optionally fine deltas pass through. Accepted
input carries a snapshot of the foreground, hovered, focus and capture windows,
plus a generation and timestamp. The queue retains at most 128 impulses. The
hook uses a nonblocking lock; contention invalidates old motion rather than
blocking input.

The worker advances the cubic curve to each impulse's timestamp before adding
new motion. Classic's nominal duration is three times the selected value;
Fluid's is equal to it. Reversals combine with the remaining distance.
Fractional carry is retained. The worker stops scheduling frames once neither
the current nor final remainder can round to a whole unit; the state is aged
on the next event.

The nominal frame interval is 12 ms. A one-shot high-resolution timer is used
when available; delayed wakes do not produce catch-up bursts. Actual cadence
depends on Windows scheduling. Each nonzero frame uses a single SendInput call
with both axes, split into signed 16-bit-compatible pieces.

A per-axis budget of 30,720 scaled wheel units bounds queued and in-flight
motion. An overloaded input is passed through unscaled while the old tail is
cancelled. A frame or queued impulse more than 250 ms late is discarded.
Signed distance accounting tracks accepted, queued, residual, inserted,
cancelled, uncertain and fault amounts. Partial insertion is uncertain and
never replayed. A detected worker/accounting failure disables smoothing.

Power notifications and current-session WTS lock/disconnect notifications
invalidate the motion epoch immediately. Independent suspend, lock and
disconnect bits prevent a resume from accidentally releasing another pause.
The hook passes through while paused; the worker checks the gate before
insertion. This cannot make the final Windows insertion atomic with a
transition. WTS registration failure is shown in the tray tooltip; physical
session/power validation remains required. No synthetic health probe or
periodic hook reinstall is used.

The sampled context is a best-effort guard, not an atomic link between input
and its target. HWND reuse, brief focus changes, multiple scroll regions in
one window and UIPI are limitations. The enabled indicator reflects local
state; Windows can silently remove a timed-out low-level hook.

## Native UI

The tray window procedure queues typed commands. Only the outer message loop
changes application state, even when a modal window pumps messages. The
bounded mailbox coalesces redundant timer/slider events.
If the tray icon cannot be modified or re-added, smoothing is stopped and
registration is retried up to five times at one-second intervals. Persistent
failure exits with a visible error; recovery does not silently re-enable it. Settings views use
UI-thread reference counting so drawing resources survive reentrant callbacks.

The settings window uses owner-drawn buttons, native trackbars and static
labels. It draws on demand and has no animation timer. DPI changes and
work-area changes update the layout and icons. High contrast uses system
colors. A 72 DPI minimum bounds fitting on very small work areas.

The UI Automation regression uses Microsoft's Win32 client providers from
a compiled bootstrap; direct dynamic PowerShell discovery may return generic
panes. Proxy SetValue notifications with a zero lParam re-read only the actual
owned slider positions. No synthetic fallback is counted as a UIA pass.

Icons are generated from geometry in `scripts/generate-icons.mjs`.
Run `node scripts/generate-icons.mjs --check` to verify the committed assets.

## Preferences and installation

`SettingsV1` is an eight-byte REG_BINARY value under HKCU. Existing versions
share the same format and session-local instance guard. Startup is optional.
Only an exact own REG_SZ command is removed; repair applies to the recognized
missing default legacy path after confirmation. The quoted Run command is
limited to 260 UTF-16 code units. Concurrent unrelated registry writes are not
an atomic compare-and-swap.

Build the executable as shown in the README. For setup, copy it to
`release/Clean Scroll.exe` and compile `installer/setup.iss` with Inno Setup 6.
Setup refuses registered duplicate versions and existing or reserved legacy
destinations. It never force-closes the app. Uninstall invokes
`--remove-own-autostart`, which takes the instance lock without starting the
tray or hook. Shared settings stay intact.

## Tests

The Windows workflow pins the compiler and builds the baseline and candidate
on Server 2022 and 2025. It runs the normal Rust tests, then the explicitly
selected native hook/window tests in isolation. Installer smoke tests use
disposable fixtures. The UIA helper checks names, real RangeValue/Invoke calls,
persistence, owned-window rendering and cleanup. Capture is a diagnostic
PrintWindow operation in a separate process with a deadline, not a desktop
screenshot or a complete visual audit.

The curve harness compares deterministic output totals, retained fractions
and frame counts with a pinned reference. Short hosted resource samples
compare CPU time, memory and object counts under the same scenarios. Neither
is a substitute for physical input, active latency or long-running client
tests. See [Windows testing](windows-client-acceptance.md).

The detailed development rationale and prior measurements are preserved in
the [earlier validation notes](https://github.com/zerohertzmorii/clean-scroll/blob/cbab8b2bc0a09cdf50a738f3cf0b702b7f04489b/docs/v0.27-validation.md).

## Hardware-independent model checks

`rustc --edition=2021 --test scripts/model-tests.rs -o model-tests` compiles the actual pure production modules without Win32 or Cargo dependencies. `scripts/model-cadence.rs` compares 200 fixed-interval, single-notch scenarios, with model receipt timing only. No synthetic hook events, physical hardware, OS wakeups or display-latency claim. The settings preview uses the same interpolation; drawing occurs only during paint, with no additional recurring timer. Default cadence stays at 12 ms pending actual scheduler evidence. The read-only GitHub Actions model workflow also runs on pull requests.

## Optional app policy

Rules are parsed only when enabling, with a 16 KiB / 64-rule bound.
The existing UI monitor resolves at most four candidate recipient processes
(foreground, hover, focus, capture) using limited query handles. The bounded
cache retains process handles while cached, not image paths; the hook never
opens processes or reads files. No rules means no extra process lookups or
timer. Unknown recipients, a busy cache, conflicting custom options or any
exclusion fail open and invalidate pending motion. Numeric overrides are
sampled at admission and checked at frames. Window and OS insertion remain
best effort, not an atomic target guarantee. Generation CAS rejects events
sampled before an invalidation, including pause/resume boundaries.

Notification protocol v4 is requested after adding the icon, with legacy fallback. The callback validates icon ID and event type; keyboard and pointer selection open settings. The context menu uses the icon rectangle rather than undefined v4 context-menu coordinates. Second launch only posts the existing open-settings event to a matching 0.27 tray window; no cross-version control or additional IPC server. Diagnostics are a read-only, on-demand snapshot with signed ledger totals, not a proof of hook registration or physical delivery.

## Native capture rendering

Explicit WM_PRINT/WM_PRINTCLIENT control requests use the same drawing functions as on-screen owner-draw notifications; native input and accessibility handling remain unchanged. No externally supplied structure pointer is accepted by the new print path. The parent scene handles WM_PRINTCLIENT, and subclass callbacks are removed on destruction. The hosted native lifetime test checks non-uniform painted pixels on private memory DCs. The capture helper retains rejected full-content images and tries the default PrintWindow mode within the same deadline and criteria. This is not a physical display test.
