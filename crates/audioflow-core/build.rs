//! Embeds SHA-256 digests of the packaged native APO assets into the binary so
//! the elevated installer script can refuse to register a DLL (or run a script)
//! that was replaced in the user-writable install directory.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn sha256_file_hex(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let digest = Sha256::digest(&bytes);
    Some(hex::encode(digest))
}

fn main() {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let workspace = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let dist = std::env::var_os("AUDIOFLOW_DIST_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join("target").join("dist"));
    let dll = dist.join("AudioFlowApo.dll");
    let script = dist.join("native").join("endpoint-manager.ps1");

    // Re-run when the native release assets (or this script) are rebuilt.
    // Do not watch `dist` as a directory: linking audioflow.exe into it would
    // invalidate the build script on every subsequent build.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dll.display());
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rerun-if-env-changed=AUDIOFLOW_ALLOW_MISSING_APO");
    println!("cargo:rerun-if-env-changed=AUDIOFLOW_DIST_DIR");

    let dll_hash = sha256_file_hex(&dll).unwrap_or_default();
    let script_hash = sha256_file_hex(&script).unwrap_or_default();
    let profile = std::env::var("PROFILE").unwrap_or_default();
    let allow_missing = std::env::var_os("AUDIOFLOW_ALLOW_MISSING_APO").as_deref()
        == Some(std::ffi::OsStr::new("1"));

    // Release/distribution builds must embed real asset digests; silently
    // embedding an empty hash produces an exe that refuses all Soft EQ installs.
    if (profile == "dist" || profile == "release") && (dll_hash.is_empty() || script_hash.is_empty())
    {
        if !allow_missing {
            panic!(
                "Missing native APO release assets under {} (AudioFlowApo.dll and native/endpoint-manager.ps1). \
                 Run ./native/audioflow-apo/build-release.ps1 before building the GUI, or set \
                 AUDIOFLOW_ALLOW_MISSING_APO=1 to deliberately build without embedded digests (native Soft EQ install will be disabled).",
                dist.display()
            );
        }
        println!(
            "cargo:warning=Building without embedded APO digests (AUDIOFLOW_ALLOW_MISSING_APO=1); native Soft EQ install will refuse to run."
        );
    }

    println!("cargo:rustc-env=AUDIOFLOW_APO_DLL_SHA256={dll_hash}");
    println!("cargo:rustc-env=AUDIOFLOW_APO_SCRIPT_SHA256={script_hash}");
}
