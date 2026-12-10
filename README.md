# Clean Scroll

Mouse wheel smoothing for Windows 10 x64.

A low-level mouse hook captures wheel events and re-sends them as a short series
of smaller steps, so scrolling keeps moving briefly after the wheel stops.

Two profiles:

- **Classic** - short cubic ease-out tail, about three times the smoothing
  duration.
- **Fluid** - spring-like movement that can reverse direction mid-flight.

Settings are stored per user under `HKCU\Software\CleanScroll`.

## Download

Prebuilt packages are on the
[releases page](https://github.com/zerohertzmorii/clean-scroll/releases).
The executable is not code signed, so Windows SmartScreen may warn on the first
launch.

## Build

Requires Rust stable for `x86_64-pc-windows-gnu` and a MinGW-w64 toolchain
(`gcc`, `dlltool`, `windres`). If `windres` is not in `PATH`, point the
`WINDRES` environment variable at it. The build is set up for the GNU
toolchain; an MSVC build is untested.

```
cargo build --release
```

## Usage

- Left-click the tray icon to open the settings, right-click for the menu.
  Closing the settings window does not exit the application.
- Turn smoothing off before switching between Classic and Fluid.
- Only one copy can run at a time.
- Autostart is optional and bound to the exact executable command. A missing
  default 0.26 installation can be repaired after explicit confirmation;
  other paths or unrecognized values are left unchanged. To switch from a
  still-installed older version, disable autostart in that version first.
- Exit all running Clean Scroll versions before installing or uninstalling.
  The candidate uninstaller removes only its own matching autostart value
  when the installed executable is available. It keeps shared settings and
  foreign values. If cleanup cannot run, it warns; check the startup entry
  manually. No in-place upgrade or automatic autostart activation.

## Limitations

- Windows 11 client acceptance is still pending. Server CI is not client testing.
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
  smoothing stops, toggle it off and on again.
