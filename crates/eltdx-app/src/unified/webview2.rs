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

/// How old an abandoned staging directory has to be before it is swept. Long
/// enough that a slow first launch on a cold disk is never mistaken for debris.
#[cfg(windows)]
const STALE_STAGING: std::time::Duration = std::time::Duration::from_secs(3600);

/// Written into a runtime directory only after every entry has been extracted.
///
/// The entry point alone cannot answer "is this complete?": `unpack` extracts in
/// archive order and `msedgewebview2.exe` sits about halfway through, so an
/// interrupted launch leaves a directory that has the marker but not most of the
/// files behind it. A stamp written last is the only cheap proof of completeness.
#[cfg(windows)]
const COMPLETE: &str = ".complete";

/// Runtime folder for this version, unpacking it once if needed.
///
/// The versioned directory is published by rename out of a staging directory, so
/// it only ever exists complete, and the completeness stamp is what the fast
/// path trusts. Both halves matter: rename stops a partial tree from being
/// published, the stamp stops a partial tree left by an older build from being
/// reused forever.
#[cfg(windows)]
pub fn installed_dir() -> Option<std::path::PathBuf> {
    let bytes = RUNTIME_ZIP?;
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)?;
    let root = base.join("eltdx").join("webview2");
    let dir = root.join(RUNTIME_VERSION);
    let marker = dir.join("msedgewebview2.exe");
    let stamp = dir.join(COMPLETE);
    if stamp.is_file() && marker.is_file() {
        return Some(dir);
    }

    // A directory without the stamp cannot be trusted at any level: it is debris
    // from an interrupted unpack, a half-deleted tree, or an install written by
    // a build that predates the stamp. All of those are cheaper to rebuild than
    // to diagnose later as a blank window.
    if dir.exists() && std::fs::remove_dir_all(&dir).is_err() {
        return None;
    }

    sweep_stale_staging(&root);

    let staging = root.join(format!("{RUNTIME_VERSION}.partial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).ok()?;
    let extracted = unpack(bytes, &staging)
        .ok()
        .filter(|()| staging.join("msedgewebview2.exe").is_file())
        .and_then(|()| std::fs::write(staging.join(COMPLETE), VERSION_STAMP.as_bytes()).ok());
    if extracted.is_none() {
        let _ = std::fs::remove_dir_all(&staging);
        return None;
    }
    if std::fs::rename(&staging, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&staging);
        // Another instance may have published the same version first.
        if !(stamp.is_file() && marker.is_file()) {
            return None;
        }
    }
    // Windows 10 needs read access for the app containers used by recent
    // runtimes; Windows 11 works without it. Failure here is not fatal.
    grant_app_container_read(&dir);
    (stamp.is_file() && marker.is_file()).then_some(dir)
}

/// Recorded in the stamp so a future format change can invalidate old trees.
#[cfg(windows)]
const VERSION_STAMP: &str = "1\n";

/// Remove staging directories abandoned by earlier interrupted launches.
///
/// Only directories old enough to be certain no live instance owns them are
/// touched: a launch that is still unpacking would otherwise have its staging
/// area deleted from underneath it.
#[cfg(windows)]
fn sweep_stale_staging(root: &Path) {
    let prefix = format!("{RUNTIME_VERSION}.partial-");
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(&prefix) {
            continue;
        }
        let abandoned = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|stamp| stamp.elapsed().ok())
            .is_some_and(|age| age >= STALE_STAGING);
        if abandoned {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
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

/// Optional payloads that a trimmed runtime can silently lose.
///
/// PDF viewing needs the renderer (`mspdf.dll`) plus the preview handler, and
/// protected playback needs the Widevine CDM. Release builds keep all three so
/// the single executable opens local PDF reports and plays DRM media without the
/// system runtime; this probe keeps a regression from shipping unnoticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Components {
    pub pdf: bool,
    pub widevine: bool,
}

impl Components {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn of(dir: &Path) -> Self {
        Self {
            pdf: dir.join("mspdf.dll").is_file()
                && dir
                    .join("PdfPreview")
                    .join("PdfPreviewHandler.dll")
                    .is_file(),
            widevine: dir
                .join("WidevineCdm")
                .join("_platform_specific")
                .join("win_x64")
                .join("widevinecdm.dll")
                .is_file(),
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn describe(&self) -> String {
        let flag = |present: bool| if present { "ok" } else { "missing" };
        format!("pdf={} widevine={}", flag(self.pdf), flag(self.widevine))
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

    #[test]
    fn detects_pdf_and_widevine_payloads() -> io::Result<()> {
        let dir = scratch("components");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("PdfPreview"))?;
        std::fs::create_dir_all(
            dir.join("WidevineCdm")
                .join("_platform_specific")
                .join("win_x64"),
        )?;
        assert_eq!(
            Components::of(&dir),
            Components {
                pdf: false,
                widevine: false
            }
        );
        assert_eq!(
            Components::of(&dir).describe(),
            "pdf=missing widevine=missing"
        );

        std::fs::write(dir.join("mspdf.dll"), b"pdf")?;
        assert!(
            !Components::of(&dir).pdf,
            "the preview handler is still missing"
        );
        std::fs::write(
            dir.join("PdfPreview").join("PdfPreviewHandler.dll"),
            b"handler",
        )?;
        std::fs::write(
            dir.join("WidevineCdm")
                .join("_platform_specific")
                .join("win_x64")
                .join("widevinecdm.dll"),
            b"cdm",
        )?;

        assert_eq!(Components::of(&dir).describe(), "pdf=ok widevine=ok");
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
