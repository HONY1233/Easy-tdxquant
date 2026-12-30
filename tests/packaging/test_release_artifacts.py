"""Contracts for native release artifact selection and inventory."""

from __future__ import annotations

import os
import tarfile
import zipfile
from pathlib import Path
from types import SimpleNamespace

import pytest

from scripts.verification import verify_wheel_matrix
from scripts.verification.verify_release_artifacts import (
    EXPECTED_PLATFORMS,
    classify_platform,
    verify_artifacts,
)


WHEELS = (
    "easy_tdxquant-3.0.2-cp310-abi3-win_amd64.whl",
    "easy_tdxquant-3.0.2-cp310-abi3-manylinux_2_17_x86_64.manylinux2014_x86_64.whl",
    "easy_tdxquant-3.0.2-cp310-abi3-manylinux_2_17_aarch64.manylinux2014_aarch64.whl",
    "easy_tdxquant-3.0.2-cp310-abi3-macosx_10_12_x86_64.whl",
    "easy_tdxquant-3.0.2-cp310-abi3-macosx_11_0_arm64.whl",
)
ROOT = Path(__file__).resolve().parents[2]


def _artifacts(root: Path) -> None:
    for name in WHEELS:
        with zipfile.ZipFile(root / name, "w") as archive:
            archive.writestr("etdx/__init__.py", b"")
    (root / "easy_tdxquant-3.0.2.tar.gz").write_bytes(b"sdist")


def test_exact_release_artifact_inventory(tmp_path: Path) -> None:
    _artifacts(tmp_path)
    inventory = verify_artifacts(tmp_path, candidate=None)
    assert inventory["version"] == "3.0.2"
    assert set(inventory["platforms"]) == EXPECTED_PLATFORMS
    assert len(inventory["files"]) == 6
    assert all(len(item["sha256"]) == 64 for item in inventory["files"])


@pytest.mark.parametrize(
    ("tag", "expected"),
    [
        ("win_amd64", "windows-x86_64"),
        ("manylinux_2_17_x86_64.manylinux2014_x86_64", "linux-x86_64"),
        ("manylinux_2_17_aarch64.manylinux2014_aarch64", "linux-aarch64"),
        ("macosx_10_12_x86_64", "macos-x86_64"),
        ("macosx_11_0_arm64", "macos-arm64"),
    ],
)
def test_platform_classification(tag: str, expected: str) -> None:
    assert classify_platform(tag) == expected


@pytest.mark.parametrize(
    "tag",
    [
        "musllinux_1_2_x86_64",
        "macosx_11_0_universal2",
        "macosx_10_9_x86_64",
        "macosx_10_15_arm64",
        "manylinux_2_28_x86_64",
    ],
)
def test_unsupported_platform_tags_are_rejected(tag: str) -> None:
    with pytest.raises(ValueError):
        classify_platform(tag)


def test_inventory_rejects_extra_or_missing_distributions(tmp_path: Path) -> None:
    _artifacts(tmp_path)
    (tmp_path / "notes.txt").write_text("unexpected", encoding="utf-8")
    with pytest.raises(ValueError, match="unexpected files"):
        verify_artifacts(tmp_path, candidate=None)
    (tmp_path / "notes.txt").unlink()
    (tmp_path / WHEELS[0]).unlink()
    with pytest.raises(ValueError, match="exactly 5 wheels"):
        verify_artifacts(tmp_path, candidate=None)


def test_inventory_rejects_wheel_bytecode(tmp_path: Path) -> None:
    _artifacts(tmp_path)
    with zipfile.ZipFile(tmp_path / WHEELS[0], "a") as archive:
        archive.writestr("etdx/__pycache__/client.cpython-314.pyc", b"bytecode")
    with pytest.raises(ValueError, match="wheel contains Python bytecode"):
        verify_artifacts(tmp_path, candidate=None)


def test_wheel_matrix_cli_defaults_to_current_runner(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    calls: list[tuple[Path, str, str]] = []
    monkeypatch.setattr(
        verify_wheel_matrix,
        "verify_wheel",
        lambda artifact_dir, *, platform, python_version: calls.append(
            (artifact_dir, platform, python_version)
        ),
    )

    assert verify_wheel_matrix.main(["--artifact-dir", str(tmp_path)]) == 0
    version_info = verify_wheel_matrix.sys.version_info
    assert calls == [
        (
            tmp_path,
            verify_wheel_matrix._current_platform(),
            f"{version_info.major}.{version_info.minor}",
        )
    ]

    calls.clear()
    assert (
        verify_wheel_matrix.main(
            [
                "--artifact-dir",
                str(tmp_path),
                "--platform",
                "linux-x86_64",
                "--python-version",
                "3.14",
            ]
        )
        == 0
    )
    assert calls == [(tmp_path, "linux-x86_64", "3.14")]


def test_single_wheel_cli_dispatches_to_single_wheel_verifier(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    calls: list[tuple[Path, str, str]] = []
    monkeypatch.setattr(
        verify_wheel_matrix,
        "verify_single_built_wheel",
        lambda artifact_dir, *, platform, python_version: calls.append(
            (artifact_dir, platform, python_version)
        ),
    )

    assert (
        verify_wheel_matrix.main(
            [
                "--artifact-dir",
                str(tmp_path),
                "--platform",
                "macos-arm64",
                "--python-version",
                "3.10",
                "--single-wheel",
            ]
        )
        == 0
    )
    assert calls == [(tmp_path, "macos-arm64", "3.10")]


def test_single_wheel_verifier_accepts_exact_matching_wheel(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    wheel = tmp_path / WHEELS[4]
    with zipfile.ZipFile(wheel, "w") as archive:
        archive.writestr("etdx/__init__.py", b"")
    calls: list[tuple[Path, str, str, str]] = []
    monkeypatch.setattr(
        verify_wheel_matrix,
        "_smoke_wheel",
        lambda path, *, expected_version, platform, python_version: calls.append(
            (path, expected_version, platform, python_version)
        ),
    )

    verify_wheel_matrix.verify_single_built_wheel(
        tmp_path,
        platform="macos-arm64",
        python_version="3.14",
    )

    assert calls == [(wheel, "3.0.2", "macos-arm64", "3.14")]


def test_single_wheel_verifier_rejects_extra_files(tmp_path: Path) -> None:
    with zipfile.ZipFile(tmp_path / WHEELS[0], "w") as archive:
        archive.writestr("etdx/__init__.py", b"")
    (tmp_path / "notes.txt").write_text("unexpected", encoding="utf-8")

    with pytest.raises(ValueError, match="exactly one wheel"):
        verify_wheel_matrix.verify_single_built_wheel(
            tmp_path,
            platform="windows-x86_64",
            python_version="3.10",
        )


def test_single_wheel_verifier_rejects_platform_mismatch(tmp_path: Path) -> None:
    with zipfile.ZipFile(tmp_path / WHEELS[0], "w") as archive:
        archive.writestr("etdx/__init__.py", b"")

    with pytest.raises(ValueError, match="does not match requested linux-x86_64"):
        verify_wheel_matrix.verify_single_built_wheel(
            tmp_path,
            platform="linux-x86_64",
            python_version="3.10",
        )


def test_native_wheels_smoke_before_upload_without_followup_matrix() -> None:
    workflow = (ROOT / ".github/workflows/native-wheels.yml").read_text(encoding="utf-8")

    assert "  wheel-smoke:" not in workflow
    assert workflow.count("--single-wheel") == 6
    for job, next_job in (
        ("wheel-windows", "wheel-linux"),
        ("wheel-linux", "wheel-macos"),
        ("wheel-macos", "sdist"),
    ):
        block = workflow.split(f"  {job}:", maxsplit=1)[1].split(
            f"  {next_job}:", maxsplit=1
        )[0]
        assert block.count("--python-version 3.10") == 1
        assert block.count("--python-version 3.14") == 1
        assert block.index("--python-version 3.10") < block.index("--python-version 3.14")
        assert block.index("--python-version 3.14") < block.index("- name: Upload wheel")


def test_full_native_distribution_only_runs_in_publish_workflow() -> None:
    ci = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    publish = (ROOT / ".github/workflows/publish.yml").read_text(encoding="utf-8")

    assert "uses: ./.github/workflows/native-wheels.yml" not in ci
    assert "uses: ./.github/workflows/native-wheels.yml" in publish
    assert "needs: preflight" in publish.split("  native-dist:", maxsplit=1)[1]


def test_ubuntu_console_package_replaces_windows_exe_release() -> None:
    publish = (ROOT / ".github/workflows/publish.yml").read_text(encoding="utf-8")

    assert not (ROOT / ".github/workflows/windows-unified-exe.yml").exists()
    assert not (ROOT / "scripts/release/build_windows_exe.py").exists()
    assert not (ROOT / "scripts/release/sign_windows.ps1").exists()
    assert "windows-exe:" not in publish
    assert "windows-x86_64" not in publish
    assert "WebView2" not in publish
    assert "actions/setup-go" not in publish

    console = publish.split("  linux-console:\n", 1)[1].split("  release:\n", 1)[0]
    for needle in (
        "runs-on: ubuntu-24.04",
        "actions/setup-node@v4",
        "crates/etdx-console/web-src/package-lock.json",
        "scripts/release/build_console.py",
        "scripts/release/package_console.py --output-dir dist/linux-console",
        "sha256sum -c SHA256SUMS-console.txt",
        "--bind 127.0.0.1",
        "/api/health",
        "name: linux-console",
    ):
        assert needle in console

    release = publish.split("  release:\n", 1)[1]
    assert "needs: [native-dist, verify-release, linux-console]" in release
    assert "name: linux-console" in release
    assert "path: dist/linux-console" in release
    assert "assets=(dist/packages/* dist/SHA256SUMS dist/linux-console/*)" in release


def test_ubuntu_console_package_layout_is_stable(tmp_path: Path) -> None:
    from scripts.release import package_console

    root = tmp_path / "repo"
    source = root / "crates" / "etdx-console" / "src"
    source.mkdir(parents=True)
    source_file = source / "main.rs"
    source_file.write_text("fn main() {}\n", encoding="utf-8")
    old = 1_700_000_000
    os.utime(source_file, (old, old))
    (root / "Cargo.toml").write_text(
        '[workspace.package]\nversion = "9.9.9"\n',
        encoding="utf-8",
    )
    binary_dir = tmp_path / "bin"
    binary_dir.mkdir()
    payloads = {"etdx-console": b"console-binary", "etdx-maintain": b"maintain-binary"}
    for name, payload in payloads.items():
        binary = binary_dir / name
        binary.write_bytes(payload)
        binary.chmod(0o755)
        os.utime(binary, (old + 100, old + 100))

    first_dir = tmp_path / "first"
    second_dir = tmp_path / "second"
    archive, checksum = package_console.package(
        first_dir,
        root=root,
        binary_dir=binary_dir,
    )
    archive_again, checksum_again = package_console.package(
        second_dir,
        root=root,
        binary_dir=binary_dir,
    )

    assert archive.name == "etdx-console-9.9.9-linux-x86_64.tar.gz"
    assert archive.read_bytes() == archive_again.read_bytes()
    assert checksum.name == checksum_again.name == "SHA256SUMS-console.txt"
    digest = checksum.read_text(encoding="ascii")
    assert digest == f"{package_console._sha256(archive)}  {archive.name}\n"

    top = "etdx-console-9.9.9-linux-x86_64"
    with tarfile.open(archive) as tar:
        members = {member.name: member for member in tar.getmembers()}
        assert set(members) == {
            top,
            f"{top}/RUNNING.txt",
            f"{top}/etdx-console",
            f"{top}/etdx-maintain",
        }
        assert members[top].isdir()
        for name, payload in payloads.items():
            member = members[f"{top}/{name}"]
            assert member.isfile() and member.mode == 0o755
            extracted = tar.extractfile(member)
            assert extracted is not None
            assert extracted.read() == payload
        running = tar.extractfile(members[f"{top}/RUNNING.txt"])
        assert running is not None
        running_text = running.read().decode("utf-8")
        assert "--bind 127.0.0.1 --port 8787" in running_text
        assert "Easy-tdxquant 9.9.9" in running_text
        assert "linux-x86_64" in running_text
        assert "glibc 2.34" in running_text

    os.utime(source_file, (old + 200, old + 200))
    with pytest.raises(ValueError, match="older than"):
        package_console.check_binaries(root, binary_dir)


def test_console_package_rejects_newer_glibc_requirement(
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    from scripts.release import package_console

    binary_dir = tmp_path / "bin"
    binary_dir.mkdir()
    for name in package_console.BINARIES:
        (binary_dir / name).write_bytes(b"elf")

    def fake_objdump(*args: object, **kwargs: object) -> SimpleNamespace:
        return SimpleNamespace(
            returncode=0,
            stdout="GLIBC_2.17 GLIBC_2.34\\n",
            stderr="",
        )

    monkeypatch.setattr(package_console.subprocess, "run", fake_objdump)
    package_console.check_glibc_compatibility(binary_dir)

    def newer_objdump(*args: object, **kwargs: object) -> SimpleNamespace:
        return SimpleNamespace(returncode=0, stdout="GLIBC_2.35\\n", stderr="")

    monkeypatch.setattr(package_console.subprocess, "run", newer_objdump)
    with pytest.raises(ValueError, match="requires GLIBC 2.35"):
        package_console.check_glibc_compatibility(binary_dir)
