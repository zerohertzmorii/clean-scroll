use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=clean-scroll.rc");
    println!("cargo:rerun-if-changed=clean-scroll.ico");
    println!("cargo:rerun-if-changed=clean-scroll-paused.ico");
    println!("cargo:rerun-if-changed=clean-scroll.manifest");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let resource = out.join("clean-scroll-res.o");
    let windres = env::var_os("WINDRES").unwrap_or_else(|| "windres".into());
    let status = Command::new(windres)
        .args(["-i", "clean-scroll.rc", "-o"])
        .arg(&resource)
        .status().expect("Could not run windres; set WINDRES if it is not in PATH");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg={}", resource.display());
}
