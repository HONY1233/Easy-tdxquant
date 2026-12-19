//! Embed the WebView2 fixed-version runtime when the release pipeline provides it.
//!
//! `ETDX_WEBVIEW2_ZIP` points at a zip of the runtime folder; `ETDX_WEBVIEW2_VERSION`
//! names the version (used as the on-disk folder name). Without them the binary
//! falls back to the system runtime, which keeps local development builds working.

use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-env-changed=ETDX_WEBVIEW2_ZIP");
    println!("cargo:rerun-if-env-changed=ETDX_WEBVIEW2_VERSION");
    println!("cargo:rerun-if-env-changed=ETDX_WAILS_SHELL_EXE");

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let version = env::var("ETDX_WEBVIEW2_VERSION").unwrap_or_else(|_| "system".into());

    let source = match env::var("ETDX_WEBVIEW2_ZIP") {
        Ok(path) if windows && Path::new(&path).is_file() => {
            println!("cargo:rerun-if-changed={path}");
            format!(
                "#[cfg_attr(not(windows), allow(dead_code))]\n\
                 pub const RUNTIME_ZIP: Option<&[u8]> = Some(include_bytes!({path:?}));\n\
                 pub const RUNTIME_VERSION: &str = {version:?};\n"
            )
        }
        _ => "#[cfg_attr(not(windows), allow(dead_code))]\n\
              pub const RUNTIME_ZIP: Option<&[u8]> = None;\n\
              pub const RUNTIME_VERSION: &str = \"system\";\n"
            .to_string(),
    };

    fs::write(out_dir.join("webview2_asset.rs"), source)?;

    let shell_source = match env::var("ETDX_WAILS_SHELL_EXE") {
        Ok(path) if windows && Path::new(&path).is_file() => {
            println!("cargo:rerun-if-changed={path}");
            format!(
                "#[cfg_attr(not(windows), allow(dead_code))]\n\
                 pub const SHELL_EXE: Option<&[u8]> = Some(include_bytes!({path:?}));\n"
            )
        }
        _ => "#[cfg_attr(not(windows), allow(dead_code))]\n\
              pub const SHELL_EXE: Option<&[u8]> = None;\n"
            .to_string(),
    };
    fs::write(out_dir.join("wails_shell_asset.rs"), shell_source)?;
    Ok(())
}
