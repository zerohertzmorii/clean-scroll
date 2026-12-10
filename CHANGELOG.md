# Changelog

## 0.27.0 (preview candidate)

- Redesigned native settings window and multi-resolution active/paused icons;
  DPI-aware layout, system high-contrast palette and native UI automation checks.
- Isolated message dispatch from reentrant callbacks and bounded the work queue.
- Context-aware cancellation, modifier bypass and bounded per-axis motion
  accounting; no retry of ambiguous partially inserted output.
- Deadline-based worker scheduling and dormant silent-tail handling, preserving
  fractional motion. No unmeasured CPU or latency improvement is claimed.
- Explicit autostart ownership, safe legacy repair and own-only uninstall cleanup.
- Separate 0.27 installer registration and destination; duplicate installation
  and recognized legacy destination refusal; shared preferences retained.
- Focused Windows 10 observations and automated Windows Server validation;
  full client acceptance remains open. See `docs/v0.27-preview.md`.

## 0.26

- Animation timer runs at 12 ms instead of 8 ms, which lowers CPU load while
  scrolling.
- Classic uses a finite cubic ease-out tail. It keeps the starting slope of the
  old curve, reaches the target instead of decaying forever, and carries
  rounding remainders between events.
- Removed the old exponential Classic implementation.
- Settings format and single-instance lock are unchanged.
