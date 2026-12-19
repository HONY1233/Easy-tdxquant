"""Contracts for the native source distribution archive."""

from __future__ import annotations

import io
import tarfile
from pathlib import Path

import pytest

from scripts.verification.verify_sdist import REQUIRED_FILES, REQUIRED_PREFIXES, inspect_sdist


ROOT = Path(__file__).resolve().parents[2]


def _write_sdist(
    path: Path,
    *,
    mirror_matches: bool = True,
    unsafe: bool = False,
    bytecode: bool = False,
) -> None:
    files = {name: name.encode("utf-8") for name in REQUIRED_FILES}
    for prefix in REQUIRED_PREFIXES:
        files[f"{prefix}sentinel.txt"] = prefix.encode("utf-8")
    files["docs/index.md"] = b"# docs\n"
    for name, content in tuple(files.items()):
        if name.startswith("docs/"):
            files[f"src/etdx/{name}"] = content
    if not mirror_matches:
        files["src/etdx/docs/index.md"] = b"different\n"
    if unsafe:
        files["../escape.txt"] = b"escape"
    if bytecode:
        files["src/etdx/__pycache__/client.cpython-314.pyc"] = b"bytecode"

    with tarfile.open(path, "w:gz") as archive:
        for relative, content in sorted(files.items()):
            info = tarfile.TarInfo(f"easy_tdxquant-3.0.2/{relative}")
            info.size = len(content)
            archive.addfile(info, io.BytesIO(content))


def test_sdist_inventory_requires_all_trees_and_identical_docs(tmp_path: Path) -> None:
    sdist = tmp_path / "easy_tdxquant-3.0.2.tar.gz"
    _write_sdist(sdist)
    inventory = inspect_sdist(sdist)
    assert inventory["root"] == "easy_tdxquant-3.0.2"
    assert inventory["docs"] >= 1


def test_sdist_rejects_docs_mirror_drift(tmp_path: Path) -> None:
    sdist = tmp_path / "easy_tdxquant-3.0.2.tar.gz"
    _write_sdist(sdist, mirror_matches=False)
    with pytest.raises(ValueError, match="mirror differs"):
        inspect_sdist(sdist)


def test_sdist_rejects_path_traversal(tmp_path: Path) -> None:
    sdist = tmp_path / "easy_tdxquant-3.0.2.tar.gz"
    _write_sdist(sdist, unsafe=True)
    with pytest.raises(ValueError, match="unsafe sdist path"):
        inspect_sdist(sdist)


def test_sdist_rejects_python_bytecode(tmp_path: Path) -> None:
    sdist = tmp_path / "easy_tdxquant-3.0.2.tar.gz"
    _write_sdist(sdist, bytecode=True)
    with pytest.raises(ValueError, match="contains Python bytecode"):
        inspect_sdist(sdist)


def test_native_workflow_locks_release_wheels_without_locking_sdist_consumers() -> None:
    workflow = (ROOT / ".github/workflows/native-wheels.yml").read_text(encoding="utf-8")
    pyproject = (ROOT / "pyproject.toml").read_text(encoding="utf-8")
    assert "python -m maturin sdist --out dist" in workflow
    assert "maturin sdist --locked" not in workflow
    assert "args: --release --locked --out dist" in workflow
    assert "locked = true" not in pyproject
