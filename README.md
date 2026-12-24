# Clean Scroll

<img src="assets/clean-scroll.svg" alt="Clean Scroll icon" width="64">

Smooth mouse wheel scrolling for Windows. Clean Scroll runs in the notification
area and turns wheel notches into short, eased scroll animations. Written in
Rust using native Win32 controls.

## Download

- [Stable — 0.26.0](https://github.com/zerohertzmorii/clean-scroll/releases/tag/v0.26.0)
- [Preview — 0.27.0 Preview 1](https://github.com/zerohertzmorii/clean-scroll/releases/tag/v0.27.0-preview.1)

Use the portable ZIP to try it without installing. Extract it and run
`Clean Scroll.exe`. The setup executable installs it for your Windows user
and adds a Start menu shortcut.

The 0.27 preview targets Windows 10 and 11 (x64). Windows 10 testing is partial;
Windows 11 client testing is still pending. The installer also permits x64 emulation on Windows 11 ARM64; ARM64 is not qualified. The application does not support 32-bit Windows. Both packages are unsigned, so
SmartScreen may warn. Download from this repository and check the SHA-256
checksums in the release.

## Usage

Left-click the tray icon to open settings, or right-click for the menu.

- Enable smoothing and adjust speed and smoothing time to taste. The development settings window includes a live one-notch model curve (not measured screen displacement).
- **Classic** has a longer tail (up to three times the smoothing setting).
  **Fluid** is experimental and uses a shorter tail.
- Fine wheel steps can pass through unchanged. Ctrl, Shift and Alt wheel
  gestures also bypass smoothing in 0.27.
- Turn smoothing off before changing profiles.
- Close the window to keep the app running. Choose **Exit** to stop it.
- Enable **Start at sign-in** if you want it to launch with Windows.

Settings are stored in `HKCU\Software\CleanScroll`, including for the portable
build. Only one version can run at a time. Version 0.27 installs separately
from 0.26 and keeps the existing preferences. Close Clean Scroll before
installing or uninstalling. To switch versions, turn off autostart in the old
version first; the new version will not take over a foreign startup entry.

## Known limitations

Scroll delivery depends on the application. Some programs accumulate small
wheel deltas, and elevated windows can reject synthetic input. Touchpads and
high-resolution wheels have not been comprehensively tested. If smoothing
stops working, try turning it off and on again.

See the [preview notes](https://github.com/zerohertzmorii/clean-scroll/blob/v0.27.0-preview.1/docs/v0.27-preview.md) for the current test coverage and
known display issues.

## Build from source

Use Rust's x86-64 Windows GNU toolchain and MinGW-w64 (`gcc`, `dlltool`,
`windres`). The version below is the one used in CI. If needed, set
`WINDRES` to the resource compiler's path.

```powershell
rustup toolchain install 1.100.0-x86_64-pc-windows-gnu --profile minimal
cargo +1.100.0-x86_64-pc-windows-gnu test --locked --target x86_64-pc-windows-gnu
cargo +1.100.0-x86_64-pc-windows-gnu build --locked --release --target x86_64-pc-windows-gnu
```

See [development notes](https://github.com/zerohertzmorii/clean-scroll/blob/v0.27.0-preview.1/docs/development.md) for the source layout, tests and
installer build.

## Feedback

[Open an issue](https://github.com/zerohertzmorii/clean-scroll/issues) with the
Clean Scroll version, Windows version, affected application and steps to
reproduce the problem. Remove personal paths and other private information
from any attachments.

Clean Scroll processes wheel input locally. It has no network client or
telemetry.

[Changelog](CHANGELOG.md) · [MIT license](LICENSE)

## Optional application rules (development branch)

The optional UTF-8 file `%LOCALAPPDATA%\CleanScroll\applications.txt` can
contain up to 64 exact executable-name rules (ASCII, case-insensitive):

```text
# leave this program's wheel input unchanged
game.exe = off
# speed percent, smoothing milliseconds
editor.exe = 125, 180
```

These example executable names are placeholders. Create the directory/file
yourself if needed, then turn smoothing off and on to reload. A missing or
empty file preserves the original behavior. A malformed file prevents
enabling until corrected. Per-app settings override only numeric speed and
smoothing; the chosen Classic/Fluid algorithm is global. All potential
recipient processes must be identified, and exclusions/conflicting rules
pass through. Newly encountered processes may pass through until the
existing one-second monitor resolves them. No process names, paths or wheel
events are recorded or transmitted. The preview represents global settings.

On the development branch, a second launch of 0.27 asks the existing 0.27 instance to open settings. The tray supports keyboard activation where the Shell accepts notification protocol v4. **Local diagnostics** in the tray menu displays signed queue totals and local status on demand; use Ctrl+C to copy the dialog. No logs, window names, process paths or input histories are written.
