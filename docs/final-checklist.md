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
| CS-07 | Native UI | BLOCKED: hosted UIA and 100-cycle base evidence exists; physical DPI, screen reader and high contrast remain untested. |
| CS-08 | Installer/autostart | BLOCKED: previous installer smoke evidence exists; normal-user UAC and real sign-in require a client. |
| CS-09 | Compatibility boundaries | DOCUMENTED: ARM64 emulation is permitted by installer but unqualified; x86 unsupported; client matrix remains open. |
| CS-10 | Comparative resource benchmarks | PREPARED: existing resource collector and new receiver; comparable physical runs not executed. |
| CS-11 | Frame scheduling | DEFERRED pending measured first-delivery/jitter; existing 8/12/17 ms model comparison retained. |
| CS-12 | Hook hot path | BLOCKED: ETW traces of active physical input required; no speculative hot-path rewrite. |
| CS-13 | Classic and Fluid | PARTIAL: deterministic curve harness retained; perception and real delivery untested. |
| CS-14 | Idle optimization | BLOCKED: no comparable client wakeup/CPU measurements; no timer tuning without evidence. |
| CS-15 | Regression tests | IMPLEMENTED/UNVERIFIED: seeded mixed-axis, speed, smoothing and interval distance regression added. |
| CS-16 | Long-term stability | BLOCKED: multi-hour client and equivalent lifecycle measurements not executed. |
| CS-17 | Per-app exclusions | OPEN: real compatibility matrix needed to establish exclusion requirements; no feature implemented. |
| CS-18 | Per-app profiles | DEFERRED: dependent on CS-17 and demonstrated demand. |
| CS-19 | Scroll preview | OPEN: no interactive preview implemented. |
| CS-20 | Faster operation | PARTIAL: tray recovery improved; second-launch activation and keyboard tray protocol not implemented. |
| CS-21 | Local diagnostics | PARTIAL: local foreground receiver and session-registration status; no general diagnostic export. |
| CS-22 | CI quality | PARTIAL: receiver compilation added to existing Windows workflow; Clippy, format, dependency and PR gates remain open. |
| CS-23 | Build reproducibility | PARTIAL: existing pinned Rust and artifact identity retained; linker/installer reproducibility not established. |
| CS-24 | Update/migration | OPEN: upgrade/migration mechanism not implemented; existing ownership checks retained. |
| CS-25 | Distribution trust | OPEN: existing unsigned checksum distribution retained; no paid signing or trust claim. |
| CS-26 | Stable release | BLOCKED: client qualification and regression gates unresolved. No stable publication. |

See [client acceptance](windows-client-acceptance.md). Raw client evidence
must stay private. No paid services, driver installation or elevation changes.
