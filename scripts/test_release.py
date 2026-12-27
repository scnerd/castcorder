"""Tests for scripts/release.py's beta track: task release:test."""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release  # noqa: E402


def test_the_beta_is_of_the_next_patch_release(monkeypatch):
    monkeypatch.setattr(release, "workspace_version", lambda: "0.1.3")
    assert release.beta_version("202612061630") == "0.1.4-beta.202612061630"


def test_beta_versions_are_strict():
    assert release.parse_beta("0.1.4-beta.202612061630") == (0, 1, 4, 202612061630)
    for bad in ["0.1.4", "0.1.4-beta", "0.1.4-beta.01", "0.1.4-rc.1", "v0.1.4-beta.1", "0.1.4-beta.1.2"]:
        with pytest.raises(release.ReleaseError):
            release.parse_beta(bad)
    # A beta tag is never taken for a release (last_release skips it).
    with pytest.raises(release.ReleaseError):
        release.parse_version("0.1.4-beta.1")


def signed(tmp_path: Path, names: list[str]) -> Path:
    for n in names:
        (tmp_path / n).write_text("bytes")
        (tmp_path / (n + ".sig")).write_text(f"sig of {n}\n")
    return tmp_path


def test_an_update_never_brings_the_full_installer(tmp_path):
    d = signed(tmp_path, ["C_1_x64-setup.exe", "C_1.msi", "C_1.app.tar.gz", "C_1.AppImage"])
    # Even one that was signed by mistake.
    signed(tmp_path, ["C_1_x64-setup-full.exe", "C_1_universal-full.dmg", "C_1_amd64-full.deb"])
    m = release.updater_manifest(d, "0.1.4", "https://example.org/dl", "notes")
    assert not [p["url"] for p in m["platforms"].values() if "-full" in p["url"]]


def test_a_beta_manifest_has_every_platform_but_the_msi(tmp_path):
    d = signed(
        tmp_path,
        ["Castcorder_0.1.4-beta.1_x64-setup.exe", "Castcorder.app.tar.gz", "castcorder_0.1.4-beta.1_amd64.AppImage"],
    )
    m = release.updater_manifest(d, "0.1.4-beta.1", "https://example.org/dl/", "notes", beta=True)
    assert m["version"] == "0.1.4-beta.1"
    assert set(m["platforms"]) == set(release.UPDATER_ARTIFACTS) - {"windows-x86_64-msi"}
    assert m["platforms"]["windows-x86_64"]["url"] == "https://example.org/dl/Castcorder_0.1.4-beta.1_x64-setup.exe"
    assert m["platforms"]["windows-x86_64-nsis"]["signature"] == "sig of Castcorder_0.1.4-beta.1_x64-setup.exe"
    json.dumps(m)
    # A release's manifest still needs the .msi.
    with pytest.raises(release.ReleaseError, match="msi"):
        release.updater_manifest(d, "0.1.4", "https://example.org/dl/", "notes")


def git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, text=True).stdout


def commit(repo: Path, files: dict[str, str], message: str) -> None:
    for name, text in files.items():
        (repo / name).parent.mkdir(parents=True, exist_ok=True)
        (repo / name).write_text(text)
    git(repo, "add", "-A")
    git(repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-q", "-m", message)


def test_a_release_promotes_the_newest_beta_when_only_release_files_changed(tmp_path, monkeypatch):
    repo = tmp_path
    git(repo, "init", "-q")
    monkeypatch.setattr(release, "ROOT", repo)
    commit(repo, {"src/a.rs": "1", "CHANGELOG.md": "x"}, "start")
    assert release.promoted_beta() == (None, [])
    git(repo, "tag", "v0.1.4-beta.202612050300")
    commit(repo, {"src/a.rs": "2"}, "a fix")
    git(repo, "tag", "v0.1.4-beta.202612060300")
    # The release pull request: version copies and the changelog only.
    commit(repo, {"CHANGELOG.md": "y", "castcorder/Cargo.toml": "v", "castcorder/Cargo.lock": "l"}, "Release 0.1.4")
    assert release.promoted_beta() == ("v0.1.4-beta.202612060300", [])
    # Anything else since the beta: not a promotion.
    commit(repo, {"src/b.rs": "new"}, "late change")
    assert release.promoted_beta() == ("v0.1.4-beta.202612060300", ["src/b.rs"])


def test_only_betas_a_release_has_passed_are_deleted():
    tags = [
        "v0.1.3",
        "v0.1.4-beta.202612010300",
        "v0.1.4-beta.202612020300",
        "v0.1.4-beta.202612030300",
        "v0.1.5-beta.202612050300",
        "v0.1.5-beta.202612060300",
        "v0.1.4",
        "nonsense",
    ]
    # 0.1.4 passed every 0.1.4 beta (not the 0.1.5 ones); the newest are kept anyway.
    assert release.stale_betas(tags, keep=2) == [
        "v0.1.4-beta.202612030300",
        "v0.1.4-beta.202612020300",
        "v0.1.4-beta.202612010300",
    ]
    assert release.stale_betas(tags, keep=4) == ["v0.1.4-beta.202612010300"]
    # Without the 0.1.4 release, an app may still be on any of them.
    assert release.stale_betas([t for t in tags if t != "v0.1.4"], keep=0) == []
