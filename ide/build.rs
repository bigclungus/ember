#[path = "references.rs"]
mod references;
#[path = "packaging/windows.rs"]
mod windows;

use std::{env, process::Command};

// Load the same icon vocabulary as the browser. Use the exact font version
// from the lockfile and generate codepoints from its matching stylesheet.
fn codicons() {
    let dir = "../node_modules/@vscode/codicons/dist";
    println!("cargo:rerun-if-changed={dir}/codicon.css");
    let style = std::fs::read_to_string(format!("{dir}/codicon.css"))
        .expect("Run pnpm install at the repository root");
    let mut icons = String::from("fn codepoint(name:&str)->&'static str {match name {\n");
    for line in style.lines() {
        if let Some((name, rest)) = line
            .strip_prefix(".codicon-")
            .and_then(|s| s.split_once(":before { content: \"\\"))
            && let Some((hex, _)) = rest.split_once('"')
            && let Some(ch) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
        {
            icons.push_str(&format!("{name:?}=>\"{ch}\",\n"));
        }
    }
    assert!(icons.len() > 1000, "Check codicon.css syntax");
    icons.push_str("_=>\"?\"}}");
    std::fs::write(
        std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("codicons.rs"),
        icons,
    )
    .unwrap();
}

fn main() {
    windows::embed_icon();
    codicons();
    references::generate();
    for path in [
        "hardware",
        "../deploy/template-sources.mts",
        "../web/templates",
        "../web/board.ts",
        "../web/hardware.ts",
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
