# Clean Scroll

Mouse wheel smoothing targeting Windows 10 and Windows 11 x64.
The `v0.27-windows` branch prepares version 0.27.0 as a preview candidate.
Focused Windows 10 checks have been completed, but full Windows 10/11 client
acceptance is still open. See [preview status](docs/v0.27-preview.md).

A low-level mouse hook captures wheel events and re-sends them as a short series
of smaller steps, so scrolling keeps moving briefly after the wheel stops.

Two profiles:

- **Classic** - cubic ease-out with a nominal tail of three times the smoothing
  setting (160 ms means up to 480 ms for an isolated impulse).
- **Fluid** - experimental cubic ease-out with a nominal tail equal to the
  setting (160 ms means up to 160 ms). This is not a spring simulation.

New impulses restart the remaining curve. A direction reversal combines with
remaining movement. Whole-number output can finish before the nominal tail;
fractional movement is retained for later input. The worker sleeps when that
remainder cannot produce another whole wheel unit. A duration change during
that dormant period is observed at the next processing boundary; subsequent
rounding can land in a different batch without changing the accounted distance.

Settings are stored per user under `HKCU\Software\CleanScroll`.

## Download

Prebuilt packages are on the
[releases page](https://github.com/zerohertzmorii/clean-scroll/releases).
The executable is not code signed, so Windows SmartScreen may warn on the first
launch.

## Build

Validated with Rust `1.100.0-x86_64-pc-windows-gnu` and a MinGW-w64 toolchain
(`gcc`, `dlltool`, `windres`). If `windres` is not in `PATH`, point the
`WINDRES` environment variable at it. The build is set up for the GNU
toolchain; an MSVC build and an older minimum Rust version have not been verified.

```
rustup toolchain install 1.100.0-x86_64-pc-windows-gnu --profile minimal
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --target x86_64-pc-windows-gnu
cargo +1.100.0-x86_64-pc-windows-gnu build --locked --release --target x86_64-pc-windows-gnu
```

## Usage

- Left-click the tray icon to open the settings, right-click for the menu.
  Closing the settings window does not exit the application.
- The redesigned native settings window has separate Classic and Fluid choices,
  live slider values, a clear enable action, and explicit preference states.
  Turn smoothing off before switching profiles. The tray icon uses a distinct
  pause symbol while smoothing is disabled. DPI and system high-contrast
  handling require native Windows client acceptance.
- Only one copy can run at a time.
- Autostart is optional and bound to the exact executable command. A missing
  default 0.26 installation can be repaired after explicit confirmation;
  other paths or unrecognized values are left unchanged. To switch from a
  still-installed older version, disable autostart in that version first.
  Commands longer than the Windows Run limit of 260 UTF-16 code units,
  including quotes, are refused before changing the registry.
- Exit all running Clean Scroll versions before installing or uninstalling.
  The candidate uninstaller removes only its own matching autostart value
  when the installed executable is available. It keeps shared settings and
  foreign values. If cleanup cannot run, it warns; check the startup entry
  manually. Version 0.27 uses a separate installer identity and default folder
  from 0.26. Existing 0.27 registrations, recognized legacy directories and
  existing destinations are refused. No in-place upgrade or automatic autostart
  activation. Installed versions share the settings and single-instance guard.

## Limitations

- Full Windows 10/11 client acceptance is still pending. Server CI is not client testing.
- Touchpads, Firefox and elevated windows are not fully tested. Some
  applications collect small wheel deltas, and elevated windows may reject
  synthetic input.
- Ctrl, Shift and Alt wheel gestures bypass smoothing in the development
  candidate. Pending smoothing is cancelled on detected modifier, focus,
  capture, foreground or hovered-window changes. These checks are best effort:
  Windows does not atomically bind a synthetic wheel event to the sampled
  context, and applications can have multiple scroll areas in one window.
- The development candidate bounds combined queued and in-flight scaled
  motion. An overload passes the triggering wheel input through unscaled and
  cancels the old tail instead of silently clamping accepted input. Stale
  frames and insertion failures also discard pending motion rather than replay it.
- The hook is global and the executable is not signed.
- Windows can remove a low-level hook without a reliable notification. If
  smoothing stops, toggle it off and on again. The enabled indicator describes
  local state; it is not proof of hook registration. Detected worker, wait,
  output and accounting failures disable smoothing and report their cause.

## Validation and resource measurements

The candidate workflow builds and tests on Windows Server 2022 and 2025,
compiles and smoke-tests the installer, and explicitly runs the three isolated
hook lifecycle/idle tests on the hosted desktop. Those tests do not generate or
verify physical mouse input. W7 repeats the model frame-count comparison and collects short
W6/candidate process-resource samples on the same runner, retaining raw data
and exact binary hashes in Actions artifacts. They are review builds, not a
published release or proof of a client performance improvement.

See [implementation and validation](docs/v0.27-validation.md) and
[Windows client acceptance and measurement procedure](docs/windows-client-acceptance.md).

## Privacy and release evidence

The application performs its wheel processing locally and has no telemetry or
network client. Public packages are built on hosted CI from reviewed source
files, not from personal computers. Keep raw client results, system inventories,
local paths, screenshots and registry exports private. Publish only reviewed,
non-identifying technical summaries. The ignore rules reduce accidental staging
but do not prevent a forced commit. Inspect staged changes and author metadata
before publishing.
