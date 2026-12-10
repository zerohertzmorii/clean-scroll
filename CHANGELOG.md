# Changelog

## 0.27.0 — Preview

- New native settings window and tray icons, with clearer controls and
  separate Classic and Fluid profile selection.
- Improved handling of focus changes, modifier keys and fast wheel input.
  Pending scrolling is cancelled when its context changes or the queue is
  overloaded.
- Updated animation scheduling and idle handling. Fractional wheel movement
  is retained without continuing to schedule frames that cannot emit a step.
- Improved settings-window lifetime, keyboard navigation, DPI handling and
  error reporting.
- Safer startup-entry ownership and uninstall cleanup. The 0.27 installer
  uses its own registration and does not replace an existing 0.26 installation.

This is a preview; see [known limitations](docs/v0.27-preview.md).

## 0.26

- Animation timer runs at 12 ms instead of 8 ms, which lowers CPU load while
  scrolling.
- Classic uses a finite cubic ease-out tail. It keeps the starting slope of the
  old curve, reaches the target instead of decaying forever, and carries
  rounding remainders between events.
- Removed the old exponential Classic implementation.
- Settings format and single-instance lock are unchanged.
