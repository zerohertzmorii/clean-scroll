# Releasing

The Windows workflow builds and tests both Server 2022 and Server 2025.
The release payload is made from the same candidate executable and installer
that passed those jobs. A separate artifact contains the portable archive,
installer, release notes, checksums and build identity.

Review the source, changelog, version resources, installer identity and release
notes before publishing. The current workflow authorizes only the branch
`release/v0.27.0-preview.1` in this repository. For a subsequent preview, update
the explicit tag, version and branch guards after review. All matrix jobs must
succeed before publication.
It verifies the source identity, file list and hashes, stages a draft, checks
the uploaded assets, and publishes it as a prerelease without replacing the
latest stable release. Existing tags and releases are never overwritten.
A failed upload or publication can leave the new tag or a draft behind. Inspect
and verify that state before resuming manually; reruns never overwrite it.

Normal pushes to main or the development branch only run validation.
A stable release is a separate maintainer decision after client testing.

Keep raw client logs, registry exports, screenshots, device IDs and unrelated
window titles outside the repository. Hosted CI may save its own test
diagnostics; these are not part of the release payload. Never put personal
access tokens or local test archives in source control or release assets.

## Development candidate verification and migration

For development, physical Windows client tests are waived, not recorded as
passed. The Linux model harness and isolated Windows CI verify the available
scope. Main, stable releases and existing preview tags remain unchanged.

The candidate workflow records locked dependencies, runs Clippy, saves an
advisory formatting report and compares separate clean executable builds on
the same runner. Matching hashes establish only that limited reproducibility
scope; cross-image and installer reproducibility are not implied.

For 0.26 to 0.27, exit the running instance, disable autostart in its owning
version, and install to a separate empty directory. To replace 0.27, uninstall
the previous 0.27 first; shared SettingsV1 and optional app rules remain.
Reinstall, verify preferences and explicitly enable autostart if desired.
Rollback uses the old installer after disabling the current owner's autostart
and exiting. Do not overwrite files or automatically transfer ownership.
The disposable hosted installer smoke test now checks the exact SettingsV1
fixture through installation, refusals and uninstallation.

Distribution remains unsigned. Verify release checksums against the exact
published artifacts. GitHub artifact attestations can supplement provenance
for public repositories, but are not Authenticode or a SmartScreen guarantee.
No signing purchase or stable publication is part of development verification.
