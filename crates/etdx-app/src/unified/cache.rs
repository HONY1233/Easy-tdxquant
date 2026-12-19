//! Best-effort cleanup of versioned files unpacked under the user data directory.

#![cfg_attr(not(any(windows, test)), allow(dead_code))]

use std::path::Path;
use std::time::Duration;

/// Remove obsolete version directories under `root`, keeping `keep` untouched.
///
/// A running executable or WebView2 runtime keeps handles open, so retiring a
/// directory starts with a rename; if another instance still owns the tree the
/// rename fails and the directory is left alone. Stale `.partial-*` staging
/// directories are removed only after `stale_partial` has elapsed, so a slow
/// first launch never loses its staging area.
pub fn prune_version_dirs(root: &Path, keep: &str, stale_partial: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == keep || !path.is_dir() {
            continue;
        }
        if name.contains(".partial-") {
            if is_older_than(&path, stale_partial) {
                let _ = std::fs::remove_dir_all(&path);
            }
            continue;
        }
        if name.starts_with(".trash-") {
            let _ = std::fs::remove_dir_all(&path);
            continue;
        }
        retire(&path, root, &name);
    }
}

fn is_older_than(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|elapsed| elapsed >= age)
}

fn retire(path: &Path, root: &Path, name: &str) {
    let trash = root.join(format!(".trash-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&trash);
    if std::fs::rename(path, &trash).is_ok() {
        let _ = std::fs::remove_dir_all(&trash);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::time::Duration;

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("etdx-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn keeps_current_removes_old_and_keeps_recent_partial() -> io::Result<()> {
        let root = scratch("versions");
        std::fs::create_dir_all(root.join("3.3.8"))?;
        std::fs::write(root.join("3.3.8").join("shell.exe"), b"current")?;
        std::fs::create_dir_all(root.join("3.3.7"))?;
        std::fs::write(root.join("3.3.7").join("shell.exe"), b"old")?;
        std::fs::create_dir_all(root.join("3.3.9.partial-42"))?;
        std::fs::write(root.join("3.3.9.partial-42").join("shell.exe"), b"partial")?;
        std::fs::write(root.join("not-a-dir"), b"file")?;

        prune_version_dirs(&root, "3.3.8", Duration::from_secs(3600));

        assert!(root.join("3.3.8").join("shell.exe").is_file());
        assert!(!root.join("3.3.7").exists());
        assert!(root.join("3.3.9.partial-42").is_dir());
        assert!(root.join("not-a-dir").is_file());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }

    #[test]
    fn removes_stale_partials_and_trash() -> io::Result<()> {
        let root = scratch("stale");
        std::fs::create_dir_all(root.join("3.3.8"))?;
        std::fs::create_dir_all(root.join("3.3.9.partial-42"))?;
        std::fs::create_dir_all(root.join(".trash-3.3.7-1"))?;

        prune_version_dirs(&root, "3.3.8", Duration::ZERO);

        assert!(root.join("3.3.8").is_dir());
        assert!(!root.join("3.3.9.partial-42").exists());
        assert!(!root.join(".trash-3.3.7-1").exists());
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
