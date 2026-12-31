//! Embeds the icon, version and manifest; patches up cross-builds.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=compat");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_resource::compile("assets/dmm.rc", embed_resource::NONE).manifest_required().unwrap();
    // The RAR library uses it but doesn't ask for it.
    println!("cargo:rustc-link-lib=advapi32");
    if cfg!(windows) {
        return;
    }
    // Cross-compiling: supply what the RAR library's build script skips.
    let out = std::env::var("OUT_DIR").unwrap();
    let shim = format!("{out}/isnt.o");
    let ok = Command::new("x86_64-w64-mingw32-g++")
        .args(["-c", "-Os", "-std=c++14", "-w", "-Icompat", "-DRARDLL", "-DRAR_SMP", "-D_FILE_OFFSET_BITS=64"])
        .arg(unrar_source().join("isnt.cpp"))
        .args(["-o", &shim])
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "couldn't compile unrar's isnt.cpp");
    for arg in [shim.as_str(), "-ladvapi32", "-lshell32", "-lole32", "-lpowrprof", "-lkernel32"] {
        println!("cargo:rustc-link-arg={arg}");
    }
}

/// Where cargo unpacked the RAR library.
fn unrar_source() -> std::path::PathBuf {
    let home = std::env::var("CARGO_HOME").unwrap_or_else(|_| format!("{}/.cargo", std::env::var("HOME").unwrap()));
    std::fs::read_dir(format!("{home}/registry/src"))
        .unwrap()
        .flatten()
        .map(|r| r.path().join("unrar_sys-0.5.8/vendor/unrar"))
        .find(|p| p.join("isnt.cpp").is_file())
        .expect("unrar_sys source not found")
}
