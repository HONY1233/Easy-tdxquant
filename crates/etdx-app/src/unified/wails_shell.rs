//! Embedded Wails v3 desktop shell.
//!
//! The release pipeline builds the Go shell in `crates/etdx-app/wails` and
//! passes it through `ETDX_WAILS_SHELL_EXE`; `build.rs` embeds the bytes so
//! the shipped `etdx.exe` stays a single file. On first launch the shell is
//! unpacked next to the WebView2 runtime under `%LOCALAPPDATA%\etdx\shell`.

use sha2::{Digest, Sha256};
use std::io;
use std::path::Path;
use std::time::Duration;

include!(concat!(env!("OUT_DIR"), "/wails_shell_asset.rs"));

#[cfg_attr(not(windows), allow(dead_code))]
const STALE_PARTIAL: Duration = Duration::from_secs(3600);

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn matches_bytes(path: &Path, bytes: &[u8], expected: &[u8; 32]) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() != bytes.len() as u64 {
        return false;
    }
    std::fs::read(path).is_ok_and(|existing| digest(&existing) == *expected)
}

/// Write `bytes` as an executable file at `target`, replacing any stale copy.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn extract_exe(bytes: &[u8], target: &Path) -> io::Result<()> {
    let Some(parent) = target.parent() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Wails shell path has no parent directory",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let expected = digest(bytes);
    if matches_bytes(target, bytes, &expected) {
        return Ok(());
    }
    let _ = std::fs::remove_file(target);
    let staging = parent.join(format!(
        "{}.partial-{}",
        target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("etdx-wails-shell.exe"),
        std::process::id()
    ));
    if let Err(error) = std::fs::write(&staging, bytes) {
        let _ = std::fs::remove_file(&staging);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&staging, target) {
        let _ = std::fs::remove_file(&staging);
        // Another instance may have published the same bytes first.
        if matches_bytes(target, bytes, &expected) {
            return Ok(());
        }
        return Err(error);
    }
    Ok(())
}

/// The Wails shell executable for this build, unpacking it once if needed.
#[cfg(windows)]
pub fn installed_shell() -> io::Result<std::path::PathBuf> {
    let bytes = SHELL_EXE.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "此构建未内嵌 Wails 3 桌面外壳；请构建 crates/etdx-app/wails 并设置 ETDX_WAILS_SHELL_EXE",
        )
    })?;
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = base.join("etdx").join("shell");
    let dir = root.join(env!("CARGO_PKG_VERSION"));
    let target = dir.join("etdx-wails-shell.exe");
    extract_exe(bytes, &target)?;
    crate::cache::prune_version_dirs(&root, env!("CARGO_PKG_VERSION"), STALE_PARTIAL);
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_shell_once_and_replaces_stale_bytes() -> io::Result<()> {
        let root =
            std::env::temp_dir().join(format!("etdx-wails-shell-test-{}", std::process::id()));
        let target = root.join("etdx-wails-shell.exe");
        let _ = std::fs::remove_dir_all(&root);
        extract_exe(b"shell-bytes", &target)?;
        assert_eq!(std::fs::read(&target)?, b"shell-bytes");
        std::fs::write(&target, b"stale")?;
        extract_exe(b"shell-bytes", &target)?;
        assert_eq!(std::fs::read(&target)?, b"shell-bytes");
        assert_eq!(b"shell-bytes".len(), b"shell-bytez".len());
        std::fs::write(&target, b"shell-bytez")?;
        extract_exe(b"shell-bytes", &target)?;
        assert_eq!(std::fs::read(&target)?, b"shell-bytes");
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
