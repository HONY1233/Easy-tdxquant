"""Package the native Linux x86_64 console release artifact.

The release format is one tarball with both `etdx-console` and `etdx-maintain`
plus a short `RUNNING.txt`. It targets glibc-based Linux x86_64 with a verified
glibc 2.34 symbol floor, independent of a specific distribution.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import io
import os
import re
import subprocess
import sys
import tarfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY_DIR = ROOT / "target" / "release"
BINARIES = ("etdx-console", "etdx-maintain")
TARGET = "linux-x86_64"
PACKAGE_PREFIX = "etdx-console"
MAX_GLIBC = (2, 34)
GLIBC_VERSION_PATTERN = re.compile(r"GLIBC_(\d+)\.(\d+)")

RUNNING_TEMPLATE = """Easy-tdxquant {version} 本地控制台（{target}）

运行要求：Linux x86_64，glibc 2.34 或更新版本（如 Ubuntu 22.04+、Debian 12+、RHEL 9+）。

启动：
  mkdir -p "$HOME/.local/share/easy-tdxquant"
  ./etdx-console --bind 127.0.0.1 --port 8787 \\
    --db "$HOME/.local/share/easy-tdxquant/console.db"

然后在本机浏览器打开终端打印的地址：
  http://127.0.0.1:8787/

说明：
- 控制台只允许绑定回环地址 127.0.0.1 / ::1，不是公网多租户后台。
- 界面与全部前端资源已嵌入 etdx-console，无需 Node、Python 或桌面运行时。
- 采集库保存在 --db 指定的 SQLite 文件；维护前先停止控制台，再用：
  ./etdx-maintain report --db "$HOME/.local/share/easy-tdxquant/console.db"

可选参数：
  --pool-size <N>      网关连接数（默认 8）
  --stream-conns <N>   预留行情连接数（默认 0）
"""


def workspace_version(root: Path = ROOT) -> str:
    text = (root / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(
        r'(?ms)^\[workspace\.package\]\s*.*?^version\s*=\s*"([^"]+)"',
        text,
    )
    if match is None:
        raise ValueError("Cargo workspace version is missing")
    return match.group(1)


def check_binaries(root: Path = ROOT, binary_dir: Path = BINARY_DIR) -> None:
    missing = [name for name in BINARIES if not (binary_dir / name).is_file()]
    if missing:
        raise ValueError(f"missing release binary: {', '.join(missing)}")
    for name in BINARIES:
        binary = binary_dir / name
        stale = [
            path
            for path in (root / "crates").rglob("*.rs")
            if path.stat().st_mtime > binary.stat().st_mtime
        ]
        if stale:
            newest = max(stale, key=lambda path: path.stat().st_mtime)
            raise ValueError(
                f"{binary.name} is older than {newest.relative_to(root)}; "
                "rebuild the console binaries first"
            )


def archive_stem(version: str) -> str:
    return f"{PACKAGE_PREFIX}-{version}-{TARGET}"


def check_glibc_compatibility(binary_dir: Path = BINARY_DIR) -> None:
    """Reject binaries that would silently require a newer glibc than promised."""
    for name in BINARIES:
        result = subprocess.run(
            ["objdump", "-T", str(binary_dir / name)],
            capture_output=True,
            text=True,
            check=False,
        )
        if result.returncode != 0:
            raise ValueError(f"cannot inspect {name} with objdump: {result.stderr.strip()}")
        versions = sorted(
            {
                (int(major), int(minor))
                for major, minor in GLIBC_VERSION_PATTERN.findall(result.stdout)
            }
        )
        if not versions:
            raise ValueError(f"{name} has no GLIBC symbol versions to verify")
        highest = versions[-1]
        if highest > MAX_GLIBC:
            raise ValueError(
                f"{name} requires GLIBC {highest[0]}.{highest[1]}; "
                f"supported baseline is {MAX_GLIBC[0]}.{MAX_GLIBC[1]}"
            )


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _add_directory(archive: tarfile.TarFile, arcname: str) -> None:
    info = tarfile.TarInfo(arcname)
    info.type = tarfile.DIRTYPE
    info.mode = 0o755
    info.mtime = 0
    info.uid = 0
    info.gid = 0
    info.uname = "root"
    info.gname = "root"
    archive.addfile(info)


def _add_file(archive: tarfile.TarFile, arcname: str, data: bytes, mode: int) -> None:
    info = tarfile.TarInfo(arcname)
    info.size = len(data)
    info.mode = mode
    info.mtime = 0
    info.uid = 0
    info.gid = 0
    info.uname = "root"
    info.gname = "root"
    archive.addfile(info, io.BytesIO(data))


def write_archive(
    output: Path,
    *,
    version: str,
    binary_dir: Path = BINARY_DIR,
) -> Path:
    stem = archive_stem(version)
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_name(f".{output.name}.tmp-{os.getpid()}")
    try:
        with temporary.open("wb") as raw:
            with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
                with tarfile.open(
                    fileobj=compressed,
                    mode="w",
                    format=tarfile.USTAR_FORMAT,
                ) as archive:
                    _add_directory(archive, stem)
                    _add_file(
                        archive,
                        f"{stem}/RUNNING.txt",
                        RUNNING_TEMPLATE.format(version=version, target=TARGET).encode("utf-8"),
                        0o644,
                    )
                    for name in BINARIES:
                        _add_file(
                            archive,
                            f"{stem}/{name}",
                            (binary_dir / name).read_bytes(),
                            0o755,
                        )
        temporary.replace(output)
    finally:
        if temporary.exists():
            temporary.unlink()
    return output


def write_checksum(archive: Path, checksum_file: Path) -> str:
    digest = _sha256(archive)
    checksum_file.write_text(f"{digest}  {archive.name}\n", encoding="ascii")
    return digest


def package(
    output_dir: Path = ROOT / "dist",
    *,
    root: Path = ROOT,
    binary_dir: Path = BINARY_DIR,
) -> tuple[Path, Path]:
    check_binaries(root, binary_dir)
    version = workspace_version(root)
    stem = archive_stem(version)
    archive = write_archive(
        output_dir / f"{stem}.tar.gz",
        version=version,
        binary_dir=binary_dir,
    )
    checksum = output_dir / "SHA256SUMS-console.txt"
    digest = write_checksum(archive, checksum)
    print(f"{archive} ({archive.stat().st_size} bytes)")
    print(f"{digest}  {archive.name}")
    return archive, checksum


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    try:
        check_glibc_compatibility()
        package(args.output_dir.resolve())
    except (OSError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
