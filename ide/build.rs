#[path = "references.rs"]
mod references;
#[path = "packaging/windows.rs"]
mod windows;

use std::{env, process::Command};

fn main() {
    windows::embed_icon();
    references::generate();
    for path in [
        "hardware",
        "../deploy/template-sources.mts",
        "../web/templates",
        "../web/board.ts",
        "../web/board-example.ts",
        "../web/device-files.ts",
        "../web/text720.ts",
        "../web/sdk.ts",
        "../web/sdk-loader.ts",
        "../web/bus.ts",
        "../web/machine.ts",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let ok = Command::new("node")
        .current_dir("..")
        .arg("ide/hardware/build.mjs")
        .arg(env::var_os("OUT_DIR").unwrap())
        .status()
        .expect("Building Ember's hardware SDK requires Node 24+");
    assert!(
        ok.success(),
        "Could not bundle SDK. Run pnpm install at the repository root."
    );
}
