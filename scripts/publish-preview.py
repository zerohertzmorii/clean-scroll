#!/usr/bin/env python3
"""Publish the reviewed preview from the current successful Windows CI run."""

import hashlib
import json
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import tomllib
import zipfile

REPO = "zerohertzmorii/clean-scroll"
TAG = "v0.27.0-preview.1"
VERSION = "0.27.0"
PREFIX = "Clean-Scroll-0.27"
PORTABLE = PREFIX + "-Portable.zip"
SETUP = PREFIX + "-Setup.exe"
NOTES = "RELEASE-NOTES.md"
SUMS = "SHA256SUMS.txt"
IDENTITY = "RELEASE-IDENTITY.json"
PAYLOAD = {PORTABLE, SETUP, NOTES, SUMS, IDENTITY}
DOCS = {"README.md", "LICENSE", "CHANGELOG.md"}
EXE = "Clean Scroll.exe"
PRIVATE_TEXT = re.compile(
    r"[A-Z]:[\\/]+Users[\\/]+[^\\/\s]+|/(?:home|Users)/[^/\s]+"
    r"|S-1-5-21-(?:\d+-){2}\d+-\d+"
    r"|github_pat_[A-Za-z0-9_]{40,}|gh[pousr]_[A-Za-z0-9]{30,}"
    r"|AKIA[A-Z0-9]{16}|-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----",
    re.IGNORECASE,
)


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def checked_text(data):
    text = data.decode("utf-8-sig").replace("\r\n", "\n")
    require(not PRIVATE_TEXT.search(text), "Unexpected private-data pattern in text")
    return text


def check_pe(data, x64=False):
    require(len(data) >= 64 and data[:2] == b"MZ", "Missing DOS header")
    offset = struct.unpack_from("<I", data, 60)[0]
    require(offset + 24 <= len(data) and data[offset:offset+4] == b"PE\0\0",
            "Invalid PE header")
    machine = struct.unpack_from("<H", data, offset + 4)[0]
    require(machine == 0x8664 if x64 else machine in (0x14C, 0x8664),
            "Unexpected executable architecture")


def verify_payload(folder, source, sha):
    entries = list(folder.iterdir())
    require({p.name for p in entries} == PAYLOAD, "Unexpected artifact contents")
    require(all(p.is_file() and not p.is_symlink() and 0 < p.stat().st_size <= 16_000_000
                for p in entries), "Invalid artifact file")
    data = {p.name: p.read_bytes() for p in entries}
    identity = json.loads(checked_text(data[IDENTITY]))
    require(identity["commit"] == sha and identity["version"] == VERSION,
            "Build identity mismatch")
    require(identity["channel"] == "preview candidate" and identity["signed"] is False
            and identity["full_client_acceptance"] is False, "Unexpected release status")
    assets = identity["assets"]
    require(len(assets) == 4 and {a["name"] for a in assets} == PAYLOAD - {IDENTITY},
            "Incorrect identity asset list")
    for asset in assets:
        name = asset["name"]
        require(asset["bytes"] == len(data[name]) and asset["sha256"].lower() == digest(data[name]),
                f"Identity hash mismatch: {name}")
    hashes = {}
    for line in checked_text(data[SUMS]).splitlines():
        match = re.fullmatch(r"([0-9a-fA-F]{64})  (.+)", line)
        require(match is not None, "Malformed SHA256SUMS")
        value, name = match.groups()
        require(name not in hashes and name in {PORTABLE, SETUP, NOTES}, "Unexpected checksum entry")
        hashes[name] = value.lower()
    require(set(hashes) == {PORTABLE, SETUP, NOTES}, "Missing checksums")
    require(all(digest(data[name]) == value for name, value in hashes.items()), "Checksum mismatch")
    require(checked_text(data[NOTES]) == checked_text((source / "docs/v0.27-preview.md").read_bytes()),
            "Release notes differ from the checkout")
    with zipfile.ZipFile(folder / PORTABLE) as archive:
        entries = archive.infolist()
        require(len(entries) == 4 and {entry.filename for entry in entries} == DOCS | {EXE},
                "Unexpected portable archive contents")
        require(all(not e.is_dir() and 0 < e.file_size <= 4_000_000 for e in entries),
                "Invalid portable entry")
        require(archive.testzip() is None, "Corrupt portable archive")
        for name in DOCS:
            require(checked_text(archive.read(name)) == checked_text((source / name).read_bytes()),
                    f"Portable document differs: {name}")
        exe = archive.read(EXE)
        require(digest(exe) == identity["executable_sha256"].lower(), "Portable executable identity mismatch")
        check_pe(exe, x64=True)
    check_pe(data[SETUP])
    return {name: digest(value) for name, value in data.items()}


def gh(*args):
    return subprocess.check_output(["gh", *args])


def api(endpoint, *args):
    return json.loads(gh("api", "repos/" + REPO + "/" + endpoint, *args))


def require_current_branch(sha):
    current = api("git/ref/heads/release/" + TAG)
    require(current["object"]["sha"] == sha, "Release branch moved")


def require_unused_tag():
    releases = api("releases?per_page=100")
    require(len(releases) < 100 and not any(r["tag_name"] == TAG for r in releases),
            "Release already exists or release list is incomplete")
    refs = api("git/matching-refs/tags/" + TAG)
    require(not any(r["ref"] == "refs/tags/" + TAG for r in refs), "Tag already exists")


def require_tag(sha):
    ref = api("git/ref/tags/" + TAG)
    require(ref["object"]["type"] == "commit" and ref["object"]["sha"] == sha,
            "Tag does not identify the tested commit")


def verify_release(release, hashes, draft):
    require(release["tag_name"] == TAG and release["draft"] is draft and release["prerelease"] is True,
            "Unexpected release status")
    assets = api(f"releases/{release['id']}/assets?per_page=100")
    require(len(assets) == len(hashes) and {a["name"] for a in assets} == set(hashes),
            "Unexpected uploaded assets")
    for asset in assets:
        require(asset["state"] == "uploaded" and asset.get("digest") == "sha256:" + hashes[asset["name"]],
                f"Uploaded asset digest mismatch: {asset['name']}")


def main():
    sha = os.environ["GITHUB_SHA"]
    run = os.environ["GITHUB_RUN_ID"]
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("GITHUB_EVENT_NAME") == "push"
            and os.environ.get("GITHUB_REPOSITORY") == REPO
            and os.environ.get("GITHUB_REF") == "refs/heads/release/" + TAG,
            "Not the authorized preview publication job")
    require(re.fullmatch(r"[0-9a-f]{40}", sha) and run.isdecimal(), "Invalid CI identity")
    source = Path(__file__).resolve().parents[1]
    require(subprocess.check_output(["git", "-C", str(source), "rev-parse", "HEAD"]).decode().strip() == sha,
            "Checkout is not the tested commit")
    require(tomllib.loads((source / "Cargo.toml").read_text())["package"]["version"] == VERSION,
            "Unexpected source version")
    require_current_branch(sha)
    require_unused_tag()
    latest = api("releases/latest")["tag_name"]
    require(latest == "v0.26.0", "Stable release changed; review before publishing")
    with tempfile.TemporaryDirectory(prefix="clean-scroll-preview-") as temp:
        folders = {}
        hashes = {}
        for runner in ("windows-2022", "windows-2025"):
            folder = Path(temp) / runner
            folder.mkdir()
            gh("run", "download", run, "--repo", REPO, "--name",
               f"v0.27.0-preview-{runner}-{sha}", "--dir", str(folder))
            hashes[runner] = verify_payload(folder, source, sha)
            folders[runner] = folder
        # Publish one canonical Windows x64 build, rather than duplicate assets.
        folder = folders["windows-2025"]
        selected = hashes["windows-2025"]
        require_current_branch(sha)
        require_unused_tag()
        require(api("releases/latest")["tag_name"] == latest, "Stable release changed")
        api("git/refs", "--method", "POST", "-f", "ref=refs/tags/" + TAG, "-f", "sha=" + sha)
        require_tag(sha)
        gh("release", "create", TAG, "--repo", REPO, "--verify-tag", "--draft", "--prerelease",
           "--latest=false", "--title", "Clean Scroll 0.27.0 Preview 1", "--notes-file", str(folder / NOTES),
           *(str(folder / name) for name in sorted(PAYLOAD)))
        release = api("releases?per_page=100")
        drafts = [r for r in release if r["tag_name"] == TAG]
        require(len(drafts) == 1, "Expected one preview draft")
        verify_release(drafts[0], selected, draft=True)
        require_current_branch(sha)
        require_tag(sha)
        gh("release", "edit", TAG, "--repo", REPO, "--draft=false", "--prerelease", "--latest=false")
        verify_release(api("releases/tags/" + TAG), selected, draft=False)
        require_tag(sha)
        require(api("releases/latest")["tag_name"] == latest, "Stable release unexpectedly changed")
        print(f"Published {TAG} from {sha}; stable release remains {latest}.")


if __name__ == "__main__":
    main()
