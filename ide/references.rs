use std::{fmt::Write, fs, path::Path, process::Command};

pub fn generate() {
    let mut refs = String::new();
    let dir = Path::new("../build/ember-std");
    println!("cargo:rerun-if-changed=references.rs");
    println!("cargo:rerun-if-changed=../web/ide-files.ts");
    let web = fs::read_to_string("../web/ide-files.ts").unwrap();
    for (key, prefix) in [("WELCOME", "// Starter board."), ("SUM", "; Sum 5 +")] {
        let start = web.find(prefix).expect("missing web IDE sample");
        let text = web[start..].split('`').next().unwrap();
        writeln!(refs, "pub const {key}: &str = {text:?};").unwrap();
    }
    println!("cargo:rerun-if-changed=../build/ember-std");
    refs.push_str("pub const STD: &[(&str,&str)] = &[\n");
    let revision = if dir.join(".git").exists() {
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap()
        };
        let revision = git(&["rev-parse", "HEAD"]);
        for path in git(&["ls-tree", "-r", "--name-only", "HEAD"]).lines() {
            if path.starts_with("tests/")
                || path.starts_with("examples/")
                || !(path.ends_with(".mbr") || path.ends_with(".ember"))
            {
                continue;
            }
            let text = git(&["show", &format!("HEAD:{path}")]);
            writeln!(refs, "({:?}, {text:?}),", format!("std://{path}")).unwrap();
        }
        revision.trim().to_owned()
    } else {
        String::new()
    };
    writeln!(refs, "];\npub const REV: &str = {revision:?};").unwrap();
    fs::write(
        Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("refs.rs"),
        refs,
    )
    .unwrap();
}
