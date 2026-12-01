//! Pick the console UI at compile time.
//!
//! The rebuilt UI lives in `web-src/` and is assembled by Vite into a single
//! self-contained `web-src/dist/index.html`. When that file exists it is
//! embedded instead of the legacy hand-written `web/index.html`, so a checkout
//! without Node still compiles and still serves a working console — it simply
//! serves the older page.

use std::env;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rustc-check-cfg=cfg(console_web_dist)");
    println!("cargo:rerun-if-changed=web/index.html");
    println!("cargo:rerun-if-changed=web-src/dist/index.html");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let dist = manifest.join("web-src").join("dist").join("index.html");
    if !dist.is_file() {
        // Staying buildable without Node is deliberate, but staying quiet is
        // not: a binary that embeds the legacy page looks perfectly healthy
        // until someone opens 行情, and nothing in the build output hints that
        // a rebuild without `npm run build` produced the wrong UI.
        println!(
            "cargo:warning=web-src/dist/index.html is missing; embedding the legacy \
             web/index.html instead. Run `npm run build` in \
             crates/eltdx-console/web-src to ship the current console."
        );
        return Ok(());
    }

    let target = PathBuf::from(env::var("OUT_DIR")?).join("index.html");
    fs::copy(&dist, &target)?;
    println!("cargo:rustc-cfg=console_web_dist");
    Ok(())
}
