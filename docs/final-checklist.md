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
| CS-04 | Hook reliability | PARTIAL: stale sampled generations rejected by CAS admission; silent hook removal remains unobservable. |
| CS-05 | Power/session transitions | IMPLEMENTED/UNVERIFIED: pause bits plus generation-checked admission; physical transitions waived for this development pass. |
| CS-06 | Tray recovery | IMPLEMENTED/UNVERIFIED: bounded recovery, version negotiation and fail-safe stop; physical Explorer restart waived. |
| CS-07 | Native UI | BLOCKED: hosted UIA and 100-cycle base evidence exists; physical DPI, screen reader and high contrast remain untested. |
| CS-08 | Installer/autostart | BLOCKED: previous installer smoke evidence exists; normal-user UAC and real sign-in require a client. |
| CS-09 | Compatibility boundaries | DOCUMENTED: ARM64 emulation is permitted by installer but unqualified; x86 unsupported; client matrix remains open. |
| CS-10 | Comparative resource benchmarks | PREPARED: existing resource collector and new receiver; comparable physical runs not executed. |
| CS-11 | Frame scheduling | IMPLEMENTED/UNVERIFIED: 200-scenario nominal cadence comparison; default 12 ms unchanged without OS timing evidence. |
| CS-12 | Hook hot path | IMPLEMENTED/UNVERIFIED: optional policy has no added process queries on default path; no blocking cache lock or image query inside hook. |
| CS-13 | Classic and Fluid | IMPLEMENTED/UNVERIFIED: cumulative one-notch preview and shared model checks; no subjective display claim. |
| CS-14 | Idle optimization | BLOCKED: no comparable client wakeup/CPU measurements; no timer tuning without evidence. |
| CS-15 | Regression tests | IMPLEMENTED/UNVERIFIED: headless production-module harness plus seeded coverage. |
| CS-16 | Long-term stability | IMPLEMENTED/UNVERIFIED: 4096 context/settlement cycles on actual queue and budget modules; no wall-clock leak claim. |
| CS-17 | Per-app exclusions | IMPLEMENTED/UNVERIFIED: optional bounded exact executable exclusions, fail-open unknown/ambiguous recipients. |
| CS-18 | Per-app profiles | IMPLEMENTED/UNVERIFIED: per-executable speed/smoothing overrides; global Classic/Fluid choice retained. |
| CS-19 | Scroll preview | IMPLEMENTED/UNVERIFIED: event-driven curve updates in settings, production interpolation, no timer or input injection. |
| CS-20 | Faster operation | IMPLEMENTED/UNVERIFIED: version-4 keyboard tray handling, bounded fallback, and second-launch settings activation. |
| CS-21 | Local diagnostics | IMPLEMENTED/UNVERIFIED: on-demand local diagnostics including hook/lifecycle, rules, autostart and signed ledger snapshot; no telemetry. |
| CS-22 | CI quality | PARTIAL: headless PR/push checks, pinned compiler, no Windows or input dependencies. Windows lint and reproducibility remain. |
| CS-23 | Build reproducibility | PARTIAL: existing pinned Rust and artifact identity retained; linker/installer reproducibility not established. |
| CS-24 | Update/migration | OPEN: upgrade/migration mechanism not implemented; existing ownership checks retained. |
| CS-25 | Distribution trust | OPEN: existing unsigned checksum distribution retained; no paid signing or trust claim. |
| CS-26 | Stable release | BLOCKED: client qualification and regression gates unresolved. No stable publication. |

See [client acceptance](windows-client-acceptance.md). Raw client evidence
must stay private. No paid services, driver installation or elevation changes.
