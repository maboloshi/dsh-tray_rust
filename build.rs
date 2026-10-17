//! Embed the Windows application manifest (Common-Controls v6, supportedOS,
//! per-monitor-v2 DPI) with plain linker arguments, so no build dependency is
//! needed.

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("app.manifest");
    if !manifest.exists() {
        return;
    }
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );
}
