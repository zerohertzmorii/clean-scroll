# Final checklist execution

Base: `9eb4f0433517518db08546d1b4f7215be86f9fe5` (0.27.0 Preview 1). Work remains on the existing
`v0.27-windows` development branch, not main or the release branch.

Physical client acceptance is waived for this development iteration, never recorded as passed. The preceding revision 11b99616 passed both hosted Windows candidate jobs in run 51468821433 (86 regular and 4 isolated tests each, 360 curve scenarios, installer smoke and 100 UI cycles). That evidence does not qualify subsequent code. Current implementation is checked against hosted CI and pure production-model tests.

| ID | Checklist item | Status / next acceptance evidence |
|---|---|---|
| CS-01 | Windows client qualification | WAIVED_CLIENT: hosted Windows compilation/integration substitute; physical Windows 10/11 qualification not claimed. |
| CS-02 | Physical input | PREPARED: receiver compiled on prior hosted runners; physical input waived; model tests substitute. |
| CS-03 | Application compatibility | WAIVED_CLIENT: physical app/device matrix; optional fail-open rules implemented. |
| CS-04 | Hook reliability | IMPLEMENTED: generation-checked admission; silent OS removal remains unobservable. |
| CS-05 | Power/session transitions | IMPLEMENTED: independent pause bits, WTS/power events and epoch guards. |
| CS-06 | Tray recovery | IMPLEMENTED: bounded tray recovery, keyboard protocol and fail-safe stop. |
| CS-07 | Native UI | IMPLEMENTED: preview layout and DPI checks; prior hosted UIA evidence; actual client waived. |
| CS-08 | Installer/autostart | IMPLEMENTED: installer smoke and settings fixture; real sign-in/UAC waived. |
| CS-09 | Compatibility boundaries | DECISION: x64 Windows 10/11 target; ARM64 emulation unqualified; x86 unsupported. |
| CS-10 | Comparative resource benchmarks | PARTIAL: prior hosted idle observations and nominal model cadence; real active comparison waived. |
| CS-11 | Frame scheduling | IMPLEMENTED: nominal cadence comparison; default 12 ms unchanged. |
| CS-12 | Hook hot path | IMPLEMENTED: optional policy cache; no extra process queries without rules; ETW waived. |
| CS-13 | Classic and Fluid | IMPLEMENTED: production curve preview and model checks. |
| CS-14 | Idle optimization | DECISION: retain 1s monitor/5s fallback; previous CPU samples below measurement resolution. |
| CS-15 | Regression tests | IMPLEMENTED: headless production-module regression harness. |
| CS-16 | Long-term stability | IMPLEMENTED: 4096 queue cycles and fixed buffer capacity checks; physical long-run waived. |
| CS-17 | Per-app exclusions | IMPLEMENTED: exact executable exclusions with fail-open ambiguity. |
| CS-18 | Per-app profiles | IMPLEMENTED: per-executable numeric overrides with agreement required. |
| CS-19 | Scroll preview | IMPLEMENTED: event-driven curve preview, no extra timer. |
| CS-20 | Faster operation | IMPLEMENTED: keyboard tray handling and second-launch activation. |
| CS-21 | Local diagnostics | IMPLEMENTED: on-demand local diagnostics, formatting outside queue lock. |
| CS-22 | CI quality | IMPLEMENTED: headless PR/push checks, Windows Clippy and dependency inventory; advisory format report. |
| CS-23 | Build reproducibility | IMPLEMENTED: same-run clean rebuild hash comparison; cross-image reproducibility not claimed. |
| CS-24 | Update/migration | IMPLEMENTED: SettingsV1 fixture plus conservative migration and rollback procedure. |
| CS-25 | Distribution trust | DECISION: unsigned distribution and existing SHA256 verification; no paid signing. |
| CS-26 | Stable release | DEFERRED: stable publication separate from development; existing release unchanged. |

See [client acceptance](windows-client-acceptance.md). Raw client evidence
must stay private. No paid services, driver installation or elevation changes.

Implementation status is not a test result. Current CI must be checked against the exact branch revision before marking any new implementation verified.
