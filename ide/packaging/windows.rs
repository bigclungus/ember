//! Compile the launcher icon with the same Windows SDK as GPUI's shaders.
use std::{env, path::PathBuf, process::Command};

pub fn embed_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets/ember.ico");
    println!("cargo:rerun-if-changed=packaging/ember.rc");
    println!("cargo:rerun-if-env-changed=GPUI_FXC_PATH");

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ember.res");
    let rc = env::var_os("GPUI_FXC_PATH")
        .map(|p| PathBuf::from(p).with_file_name("rc.exe"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(rc)
        .current_dir("assets")
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("../packaging/ember.rc")
        .status()
        .expect("Run in a Visual Studio developer shell or set GPUI_FXC_PATH to the Windows SDK fxc.exe");
    assert!(status.success(), "Windows SDK icon compilation failed");
    println!("cargo:rustc-link-arg-bin=ember-ide={}", out.display());
}
