//! WebView2 fixed-version runtime embedded in the executable.
//!
//! Release builds pack the runtime folder into the binary through `build.rs`.
//! On first launch it is unpacked into `%LOCALAPPDATA%\eltdx\webview2\<version>`
//! and pointed at with `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, so a clean Windows
//! install needs no separately installed runtime.

use std::io;
use std::path::Path;

include!(concat!(env!("OUT_DIR"), "/webview2_asset.rs"));

/// Unpack the archive into `dest`. The archive is a trusted build input.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn unpack(bytes: &[u8], dest: &Path) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(io::Cursor::new(bytes)).map_err(damaged)?;
    archive.extract(dest).map_err(damaged)
}

/// Keep the underlying zip error text without leaking its type.
fn damaged(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

/// Runtime folder for this version, unpacking it once if needed.
#[cfg(windows)]
pub fn installed_dir() -> Option<std::path::PathBuf> {
    let bytes = RUNTIME_ZIP?;
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)?;
    let dir = base.join("eltdx").join("webview2").join(RUNTIME_VERSION);
    let marker = dir.join("msedgewebview2.exe");
    if marker.is_file() {
        return Some(dir);
    }
    std::fs::create_dir_all(&dir).ok()?;
    unpack(bytes, &dir).ok()?;
    // Windows 10 needs read access for the app containers used by recent
    // runtimes; Windows 11 works without it. Failure here is not fatal.
    grant_app_container_read(&dir);
    marker.is_file().then_some(dir)
}

#[cfg(windows)]
fn grant_app_container_read(dir: &Path) {
    for sid in ["*S-1-15-2-2", "*S-1-15-2-1"] {
        let _ = std::process::Command::new("icacls")
            .arg(dir)
            .arg("/grant")
            .arg(format!("{sid}:(OI)(CI)(RX)"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn sample_archive() -> io::Result<Vec<u8>> {
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file("msedgewebview2.exe", options)?;
        writer.write_all(b"stub")?;
        writer.start_file("locales/en-US.pak", options)?;
        writer.write_all(b"locale")?;
        Ok(writer.finish()?.into_inner())
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("eltdx-{name}-{}", std::process::id()))
    }

    #[test]
    fn unpacks_nested_entries() -> io::Result<()> {
        let bytes = sample_archive()?;
        let target = scratch("webview2");
        let _ = std::fs::remove_dir_all(&target);
        unpack(&bytes, &target)?;
        assert!(target.join("msedgewebview2.exe").is_file());
        assert!(target.join("locales/en-US.pak").is_file());
        let _ = std::fs::remove_dir_all(&target);
        Ok(())
    }

    #[test]
    fn rejects_non_archive_input() {
        let target = scratch("bad");
        assert!(unpack(b"not a zip", &target).is_err());
    }
}
