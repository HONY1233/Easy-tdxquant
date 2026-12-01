"""Build every binary the console ships, and prove none of them is stale.

`eltdx-console` produces two binaries — `eltdx-console` and `eltdx-maintain` —
and building only the one you happen to be working on leaves the other silently
behind. That is not hypothetical: a maintain binary compiled before schema v12
refused to open a v12 database, and the failure read as a schema problem rather
than a stale build. It then happened again inside the same session, because
nothing enforced the pair.

Two ordering rules are baked in here:

1. the web bundle is embedded at compile time, so vite has to run first or the
   binary ships the previous UI without any warning;
2. both binaries come from one `--bins` invocation, so they can never be built
   from different revisions.

The drift check at the end is the actual guard: it fails when any `.rs` file is
newer than either binary, which is exactly the state that produced the bad
maintain binary.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WEB = ROOT / "crates" / "eltdx-console" / "web-src"
BINARIES = (
    ROOT / "target" / "release" / "eltdx-console",
    ROOT / "target" / "release" / "eltdx-maintain",
)


def build_env() -> dict[str, str]:
    """PATH that finds cargo and node without relying on the caller's shell.

    Neither tool is on PATH in a non-interactive WSL shell, and the versions
    matter (the toolchain is pinned), so they are prepended explicitly.
    """
    env = dict(os.environ)
    extra = [
        Path.home() / ".rustup" / "toolchains" / "1.89.0-x86_64-unknown-linux-gnu" / "bin",
        Path.home() / ".local" / "opt" / "node22" / "bin",
    ]
    env["PATH"] = os.pathsep.join([str(path) for path in extra if path.is_dir()] + [env.get("PATH", "")])
    return env


def run(command: list[str], cwd: Path) -> None:
    print(f"$ {' '.join(command)}  (cwd={cwd.relative_to(ROOT)})", flush=True)
    result = subprocess.run(command, cwd=cwd, env=build_env())
    if result.returncode != 0:
        raise SystemExit(f"failed: {' '.join(command)}")


def build_web() -> None:
    tsc = WEB / "node_modules" / ".bin" / "tsc"
    vite = WEB / "node_modules" / ".bin" / "vite"
    if not tsc.is_file() or not vite.is_file():
        raise SystemExit(f"web dependencies missing; run `npm install` in {WEB.relative_to(ROOT)}")
    run([str(tsc), "--noEmit"], WEB)
    run([str(vite), "build"], WEB)


def build_rust() -> None:
    # `--bins` is the whole point: one invocation, one revision, both binaries.
    run(["cargo", "build", "--release", "-p", "eltdx-console", "--bins"], ROOT)


def check_drift() -> None:
    missing = [str(path.relative_to(ROOT)) for path in BINARIES if not path.is_file()]
    if missing:
        raise SystemExit(f"missing binary: {', '.join(missing)}")
    for binary in BINARIES:
        stale = [
            path
            for path in (ROOT / "crates").rglob("*.rs")
            if path.stat().st_mtime > binary.stat().st_mtime
        ]
        if stale:
            newest = max(stale, key=lambda path: path.stat().st_mtime)
            raise SystemExit(
                f"{binary.relative_to(ROOT)} is older than {newest.relative_to(ROOT)}; "
                "the build did not pick it up"
            )
    print("drift check: both binaries are newer than every source file", flush=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--skip-web",
        action="store_true",
        help="reuse the existing web bundle instead of rebuilding it",
    )
    args = parser.parse_args()

    if not args.skip_web:
        build_web()
    build_rust()
    check_drift()
    print("ok", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
