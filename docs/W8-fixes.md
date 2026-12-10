# W8 remediation (v0.27 development branch)

The six findings of the W8 audit of W7.5 (68c6429) are addressed by narrow changes to the native settings surface, shell icons and isolated diagnostics. Scroll math, worker, queue accounting, registry schema, installer policy and dependencies other than a windows-sys feature are unchanged.

- Native static text labels immediately before the two trackbars, no additional tab stops. The font lifetime spans the synchronous replacement at layout DPI changes.
- A zero-lParam SB_THUMBPOSITION notification re-reads only the two actual trackbar positions and queues changed values through the existing application mailbox. Other zero-lParam notices and foreign handles are ignored.
- Monitor/work-area changes are detected without polling. The move loop defers same-DPI re-fitting until the move ends; DPI change suggestions remain supported. Reentrant layout is guarded. Tiny work areas below the existing minimum layout DPI remain a limitation.
- Tray icon size uses the system DPI small-icon metric; the settings caption uses its actual window DPI metric. Owned image handles are freed after replacement; shared fallbacks are not destroyed. Explorer decides final tray rendering.
- Autostart unavailable text is neutral; registry protections are unchanged.
- PrintWindow runs in a separate, identity-checked process with a 15-second deadline. Captures remain diagnostic, not pixel or accessibility acceptance tests.

## Acceptance pending

CI must compile both Windows GNU configurations, run tests and the existing installer, hook and curve checks. The new unit tests verify label order and accepted notification sources. A separately selected native desktop test checks actual child-window order/text, the zero-lParam and normal slider notification paths, foreign-source rejection, model refresh, and 100 reopen/close cycles. Closed-window GDI/USER counts at cycles 50 and 100 may not exceed the warmed cycle-10 count by more than two objects. This test exercises native messages, not the actual UI Automation provider, real registry persistence or genuine DPI/theme changes. Real client UI Automation providers/Narrator, physical wheel input, multiple monitors (including equal DPI but different work areas), 100/125/150/200% DPI, High Contrast, tray visual quality, and repeated window/icon lifetimes must still be verified on Windows 10 and Windows 11. The hosted runner is Windows Server, not a client. No release or merge to main is authorized by this patch.
