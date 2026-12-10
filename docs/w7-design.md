# W7 — Visual and UX refresh (development candidate)

Base: W6 commit 33ae808da882323a5a5ee00fb111b039a69e879a.
Do not merge or publish. Preserve settings, hook, timing, budget, and installer
ownership/activation semantics. Candidate continues using existing 0.26 version
identity until the separately gated release version bump.

## Visual identity
Quiet graphite surfaces, restrained mint accent, clear typographic hierarchy.
Use the Windows system font; one compact utility surface, no decorative charts,
gradients, glowing outlines, glass, continuous animation or new GUI runtime.
The S-shaped mark represents scrolling motion; paused tray state has a distinct
pause silhouette, not merely a color change. Standard desktop, installer and
window icon use the same embedded multi-resolution resource. Provide 16–256 px
icon frames including fractional desktop scaling sizes. Assets are original,
deterministically generated from geometry in scripts/generate-icons.mjs; the SVG
is a scalable brand reference. No runtime image-generation dependency.

## Work packages
1. Identity and icons; verify generation and embedded resources.
2. Layout: main enable action, explicit profile choice, live slider values,
   visible tail explanation, fine input and autostart, separate quit action.
3. Preserve native keyboard controls and focus indications; selected/disabled
   state must not depend on color alone. System contrast support and per-monitor
   DPI are acceptance requirements. Keep UI on demand and event-driven.
4. Verify at 100%, 125%, 150%, 200% including mixed DPI and small work areas.
   Test opening, closing, minimizing, state updates and settings/installer
   compatibility. Test light/dark tray backgrounds, Explorer icons and high
   contrast; use real screenshots for review, not mockups as test evidence.
5. Existing automated W0–W6 checks plus native UI regression checks; compare
   resource use to W6 and record visual review limits. Client acceptance remains
   pending unless tested on actual Windows 10/11 clients.

References: [Windows application icon construction](https://learn.microsoft.com/en-us/windows/apps/design/style/iconography/app-icon-construction),
[WM_DPICHANGED](https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged),
[trackbar controls](https://learn.microsoft.com/en-us/windows/win32/controls/trackbar-controls),
[high contrast](https://learn.microsoft.com/en-us/windows/win32/winauto/high-contrast-parameter).

## W7 implementation notes

The new 432 × 486 logical-pixel layout retains ordinary HWND buttons and
trackbars, including native keyboard navigation. Classic/Fluid choices use
idempotent commands; the existing tray profile toggle remains supported.
There is no animation timer. Explicit state copy and checkmarks supplement
color. The main window uses a dirty-rectangle paint buffer, released after
each paint; four fonts and a correctly sized header icon belong only to the
settings view. System high-contrast colors are observed; caption uses the
system frame if DWM rejects the dark-mode attribute. Native trackbar channel
and thumb rectangles determine the drawing. PerMonitorV2/common-controls v6
manifest and WM_DPICHANGED relayout are new; work-area fitting may reduce the
effective UI scale on unusually small desktops (72 DPI floor). Test mixed-DPI,
high contrast, keyboard focus, tray icon background and native layout at actual
client scales; synthetic geometry and hosted smoke checks are not equivalent.
The hook, preferences, budget, scheduler and installer scripts are unchanged.

W7 CI compares against the exact W6 commit, verifies reproducible ICO assets,
reuses an already-identical reference curve harness, and attempts a diagnostic
PrintWindow capture of each version's own settings HWND during the idle test.
Only the spawned process is eligible; no full desktop capture. An unavailable
capture is recorded as such and is not evidence of visual acceptance. Screenshots
must be inspected; native Windows 10/11, accessibility and mixed DPI remain gates.
