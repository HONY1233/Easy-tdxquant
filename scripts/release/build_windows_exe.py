"""Build the Windows executable from WSL, cross-compiled, with no Windows toolchain.

Three things this pins down that a hand-typed command line did not:

1. the web bundle is embedded at compile time, so vite runs first and the presence
   of `dist/index.html` is asserted — `build.rs` falls back to the legacy page
   when it is missing, and an executable carrying the old console looks healthy
   until someone opens 行情;
2. the Go Wails v3 desktop shell is built first and embedded through
   `ETDX_WAILS_SHELL_EXE`, so the shipped executable still presents the console
   in an embedded WebView2 window without shipping an extra file (requires Go
   1.26+);
3. `--jobs 1`. `include_bytes!` of the ~380 MB runtime payload pushes a single
   rustc to roughly 7.5 GB RSS, and `etdx-console` compiles alongside
   `etdx-app`; on an 8 GB WSL the pair is killed by the OOM reaper. Serialising
   keeps the peak at one compiler's worth. It is a workaround for the payload
   passing through rustc's memory, not a fix for it.

`--no-embed` produces the small build that leans on the system WebView2 instead.

The WebView2 pruning below mirrors `.github/workflows/publish.yml`; keep the two
in step, or the local package and the released one stop being the same thing.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WEB = ROOT / "crates" / "etdx-console" / "web-src"
PAYLOAD = ROOT / "target" / "webview2-payload"
EXE = ROOT / "target" / "x86_64-pc-windows-msvc" / "release" / "etdx.exe"
WAILS = ROOT / "crates" / "etdx-app" / "wails"
WAILS_SHELL = ROOT / "target" / "wails-shell" / "etdx-wails-shell.exe"
TARGET = "x86_64-pc-windows-msvc"

# Mirrors the $drop list in publish.yml.
DROP = (
    "ResiliencyLinks",
    "Installer",
    "BHO",
    "identity_proxy",
    "edge_game_assist",
    "Extensions",
    "edge_feedback",
    "VisualElements",
    "Trust Protection Lists",
    "AdSelectionAttestationsPreloaded",
    "MEIPreload",
    "onnxruntime.dll",
    "notification_helper.exe",
    "elevation_service.exe",
)
KEEP_LOCALES = {"en-US.pak", "zh-CN.pak"}
# A trimmed runtime that loses any of these still boots, so the gap only shows up
# later as a blank PDF pane or silent DRM failure. publish.yml refuses to ship it.
REQUIRED = (
    "msedgewebview2.exe",
    "msedge.dll",
    "mspdf.dll",
    "PdfPreview/PdfPreviewHandler.dll",
    "WidevineCdm/_platform_specific/win_x64/widevinecdm.dll",
)

RUNTIME_ROOTS = (
    Path("/mnt/c/Program Files (x86)/Microsoft/EdgeWebView/Application"),
    Path("/mnt/c/Program Files/Microsoft/EdgeWebView/Application"),
)


def build_env(embed: bool, zip_path: Path | None, version: str | None) -> dict[str, str]:
    """PATH plus the embedding inputs, independent of the caller's shell.

    The cross toolchain lives under the home directory because installing it
    needs no root, and `cargo-xwin` is a cargo subcommand rather than a binary
    on a default PATH.
    """
    env = dict(os.environ)
    llvm_bins = sorted((Path.home() / ".local" / "opt" / "llvm-root" / "usr" / "lib").glob("llvm-*"))
    extra = [bin / "bin" for bin in llvm_bins]
    extra += [
        Path.home() / ".agent" / "tools" / "go" / "bin",
        Path.home() / ".rustup" / "toolchains" / "1.89.0-x86_64-unknown-linux-gnu" / "bin",
        Path.home() / ".cargo" / "bin",
        Path.home() / ".local" / "opt" / "node22" / "bin",
    ]
    env["PATH"] = os.pathsep.join([str(p) for p in extra if p.is_dir()] + [env.get("PATH", "")])
    if embed and zip_path is not None and version is not None:
        env["ETDX_WEBVIEW2_ZIP"] = str(zip_path)
        env["ETDX_WEBVIEW2_VERSION"] = version
    else:
        # Without these the build silently produces the system-runtime variant.
        env.pop("ETDX_WEBVIEW2_ZIP", None)
        env.pop("ETDX_WEBVIEW2_VERSION", None)
    return env


def run(command: list[str], cwd: Path, env: dict[str, str]) -> None:
    print(f"$ {' '.join(command)}  (cwd={cwd.relative_to(ROOT)})", flush=True)
    if subprocess.run(command, cwd=cwd, env=env).returncode != 0:
        raise SystemExit(f"failed: {' '.join(command)}")


def build_wails_shell(env: dict[str, str]) -> Path:
    """Build the Go Wails v3 desktop shell that gets embedded into etdx.exe."""
    WAILS_SHELL.parent.mkdir(parents=True, exist_ok=True)
    go_env = dict(env)
    go_env["GOOS"] = "windows"
    go_env["GOARCH"] = "amd64"
    go_env["CGO_ENABLED"] = "0"
    run(
        [
            "go",
            "build",
            "-tags",
            "production",
            "-trimpath",
            "-buildvcs=false",
            "-ldflags=-s -w -H windowsgui",
            "-o",
            str(WAILS_SHELL),
            ".",
        ],
        WAILS,
        go_env,
    )
    if not WAILS_SHELL.is_file():
        raise SystemExit(f"missing Wails shell: {WAILS_SHELL.relative_to(ROOT)}")
    return WAILS_SHELL


def build_web(env: dict[str, str]) -> None:
    tsc = WEB / "node_modules" / ".bin" / "tsc"
    vite = WEB / "node_modules" / ".bin" / "vite"
    if not tsc.is_file() or not vite.is_file():
        raise SystemExit(f"web dependencies missing; run `npm install` in {WEB.relative_to(ROOT)}")
    run([str(tsc), "--noEmit"], WEB, env)
    run([str(vite), "build"], WEB, env)
    if not (WEB / "dist" / "index.html").is_file():
        raise SystemExit("vite produced no dist/index.html")


def resolve_runtime() -> tuple[Path, str]:
    """Newest installed WebView2 runtime, mirroring how publish.yml picks one."""
    override = os.environ.get("ETDX_WEBVIEW2_ROOT")
    roots = [Path(override)] if override else list(RUNTIME_ROOTS)
    candidates: list[tuple[tuple[int, ...], Path]] = []
    for root in roots:
        if not root.is_dir():
            continue
        for entry in root.iterdir():
            if not entry.is_dir() or not (entry / "msedgewebview2.exe").is_file():
                continue
            key = tuple(int(part) for part in entry.name.split(".") if part.isdigit())
            if key:
                candidates.append((key, entry))
    if not candidates:
        raise SystemExit(
            "no WebView2 runtime found; install one, or pass ETDX_WEBVIEW2_ROOT, "
            "or build with --no-embed"
        )
    _key, newest = max(candidates)
    return newest, f"{newest.name}-full"


def stage_runtime(source: Path, version: str) -> Path:
    stage = PAYLOAD / "stage"
    archive = PAYLOAD / f"webview2-{version}.zip"
    if stage.exists():
        relax(stage)
        shutil.rmtree(stage)
    PAYLOAD.mkdir(parents=True, exist_ok=True)
    stage.mkdir()

    print(f"staging {source} ...", flush=True)
    # copy_function=copyfile skips metadata: the drvfs source directory is
    # read-only, and copytree's trailing copystat would copy that mode onto our
    # directory, leaving everything inside undeletable.
    shutil.copytree(source, stage, dirs_exist_ok=True, copy_function=shutil.copyfile)
    relax(stage)

    for item in DROP:
        target = stage / item
        if target.is_dir():
            shutil.rmtree(target, ignore_errors=True)
        elif target.is_file():
            target.unlink()

    locales = stage / "Locales"
    if locales.is_dir():
        for entry in locales.iterdir():
            if entry.is_file() and entry.name not in KEEP_LOCALES:
                entry.unlink()

    for path in list(stage.rglob("*.pdb")):
        path.unlink()

    missing = [name for name in REQUIRED if not (stage / name).exists()]
    if missing:
        raise SystemExit(f"staged runtime is missing {', '.join(missing)}")

    raw = sum(p.stat().st_size for p in stage.rglob("*") if p.is_file())
    if archive.exists():
        archive.unlink()
    entries = 0
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as payload:
        for path in sorted(stage.rglob("*")):
            if path.is_file():
                # Entries go at the archive root: the app extracts with
                # ZipArchive::extract into the version directory directly.
                payload.write(path, path.relative_to(stage))
                entries += 1
    print(
        f"payload {raw / 1048576:.1f} MB raw -> {archive.stat().st_size / 1048576:.1f} MB zip "
        f"({entries} entries)",
        flush=True,
    )
    print(f"payload sha256={verify_payload(archive, entries)}", flush=True)
    return archive


def verify_payload(archive: Path, expected_entries: int) -> str:
    """Check the staged zip before rustc embeds it and return its SHA-256."""
    with zipfile.ZipFile(archive) as payload:
        bad = payload.testzip()
        if bad is not None:
            raise SystemExit(f"payload zip is corrupt at {bad}")
        actual_entries = len(payload.infolist())
        if actual_entries != expected_entries:
            raise SystemExit(
                f"payload zip has {actual_entries} entries, expected {expected_entries}"
            )
    digest = hashlib.sha256()
    with archive.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def relax(root: Path) -> None:
    for path in [root, *root.rglob("*")]:
        try:
            os.chmod(path, 0o755 if path.is_dir() else 0o644)
        except OSError:
            pass


def check_result(embed: bool) -> None:
    if not EXE.is_file():
        raise SystemExit(f"missing executable: {EXE.relative_to(ROOT)}")
    size = EXE.stat().st_size
    # The two variants differ by an order of magnitude, so a wrong one is a
    # confused build rather than a slow one: catching it here beats shipping a
    # "self-contained" package that quietly needs the system runtime.
    if embed and size < 100 * 1024 * 1024:
        raise SystemExit(
            f"{EXE.relative_to(ROOT)} is only {size / 1048576:.1f} MB; "
            "the runtime payload was not embedded"
        )
    if not embed and size > 80 * 1024 * 1024:
        raise SystemExit(
            f"{EXE.relative_to(ROOT)} is {size / 1048576:.1f} MB; "
            "expected the small build but a payload was embedded"
        )
    stale = [p for p in (ROOT / "crates").rglob("*.rs") if p.stat().st_mtime > EXE.stat().st_mtime]
    if stale:
        newest = max(stale, key=lambda p: p.stat().st_mtime)
        raise SystemExit(
            f"{EXE.relative_to(ROOT)} is older than {newest.relative_to(ROOT)}; "
            "the build did not pick it up"
        )
    digest = hashlib.sha256(EXE.read_bytes()).hexdigest()
    print(f"{EXE.relative_to(ROOT)}: {size / 1048576:.1f} MB", flush=True)
    print(f"sha256 {digest}", flush=True)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--no-embed",
        action="store_true",
        help="build the small binary that uses the system WebView2 runtime",
    )
    parser.add_argument(
        "--skip-web",
        action="store_true",
        help="reuse the existing web bundle instead of rebuilding it",
    )
    parser.add_argument(
        "--reuse-payload",
        action="store_true",
        help="reuse the staged zip instead of re-staging the runtime",
    )
    args = parser.parse_args()

    embed = not args.no_embed
    env = build_env(False, None, None)
    if not args.skip_web:
        build_web(env)
    wails_shell = build_wails_shell(env)

    archive: Path | None = None
    version: str | None = None
    if embed:
        source, version = resolve_runtime()
        cached = PAYLOAD / f"webview2-{version}.zip"
        archive = cached if args.reuse_payload and cached.is_file() else stage_runtime(source, version)
        print(f"embedding {archive.name}", flush=True)

    env = build_env(embed, archive, version)
    env["ETDX_WAILS_SHELL_EXE"] = str(wails_shell)
    run(
        [
            "cargo",
            "xwin",
            "build",
            "--release",
            # Serial: two concurrent rustc peaks exceed an 8 GB WSL when the
            # payload is several hundred megabytes.
            "--jobs",
            "1",
            "--target",
            TARGET,
            "-p",
            "etdx-app",
            "--bin",
            "etdx",
        ],
        ROOT,
        env,
    )
    check_result(embed)
    print("ok", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
