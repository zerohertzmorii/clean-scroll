# Final checklist execution

Base: `9eb4f0433517518db08546d1b4f7215be86f9fe5` (0.27.0 Preview 1). Work remains on the existing
`v0.27-windows` development branch, not main or the release branch.

An item is checked only when its acceptance evidence is available for the
relevant artifact. BLOCKED/NOT RUN and IMPLEMENTED/UNVERIFIED are not passes.
Earlier Server CI (83 ordinary + 4 explicitly isolated Rust tests on each
Server 2022 and 2025) applies to the base only, not subsequent commits.

| ID | Checklist item | Status / next acceptance evidence |
|---|---|---|
| CS-01 | Windows client qualification | BLOCKED: no interactive Windows 10/11 client in this execution environment. Use the exact release/candidate hash and client procedure. |
| CS-02 | Physical input | PREPARED: foreground-only receiver added; compile and qualify on Windows before matching real notches and bursts. |
| CS-03 | Application compatibility | BLOCKED: real application/device matrix unavailable; existing client acceptance procedure remains mandatory. |
| CS-04 | Hook reliability | PARTIAL: local-health vs actual registration kept distinct; silent OS removal cannot be detected reliably. Physical high-load and recovery tests remain blocked. |
| CS-05 | Power/session transitions | IMPLEMENTED/UNVERIFIED: separate atomic pause reasons, epoch invalidation, WTS registration and power notifications. Unit tests added; actual suspend/lock/device tests pending. |
| CS-06 | Tray recovery | IMPLEMENTED/UNVERIFIED: modify/add recovery, bounded retry and fail-safe stop/exit. Explorer restart and failure behavior need Windows validation. |
| CS-07 | Native UI | OPEN |
| CS-08 | Installer/autostart | OPEN |
| CS-09 | Compatibility boundaries | OPEN |
| CS-10 | Comparative resource benchmarks | OPEN |
| CS-11 | Frame scheduling | OPEN |
| CS-12 | Hook hot path | OPEN |
| CS-13 | Classic and Fluid | OPEN |
| CS-14 | Idle optimization | OPEN |
| CS-15 | Regression tests | OPEN |
| CS-16 | Long-term stability | OPEN |
| CS-17 | Per-app exclusions | OPEN |
| CS-18 | Per-app profiles | OPEN |
| CS-19 | Scroll preview | OPEN |
| CS-20 | Faster operation | OPEN |
| CS-21 | Local diagnostics | OPEN |
| CS-22 | CI quality | OPEN |
| CS-23 | Build reproducibility | OPEN |
| CS-24 | Update/migration | OPEN |
| CS-25 | Distribution trust | OPEN |
| CS-26 | Stable release | BLOCKED pending all mandatory gates. No publication authorized by this record. |

See [client acceptance](windows-client-acceptance.md). Raw client evidence
must stay private. No paid services, driver installation or elevation changes.
