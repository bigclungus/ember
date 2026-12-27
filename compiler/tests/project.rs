use std::{fs, process::Command};

#[test]
fn cli_uses_adjacent_manifest_and_rejects_unpinned_locked_builds() {
    let root = std::env::temp_dir().join(format!("ember-project-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let drivers = root.join("drivers");
    fs::create_dir(&drivers).unwrap();
    fs::write(
        root.join("main.mbr"),
        "use drivers::get; fn main(){ let n=get(); }",
    )
    .unwrap();
    fs::write(
        root.join("ember.toml"),
        "[dependencies]\ndrivers={path='./drivers'}",
    )
    .unwrap();
    fs::write(drivers.join("lib.ember"), "fn get()=42;").unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_emberc"))
            .args(["--check", "--locked"])
            .arg(root.join("main.mbr"))
            .output()
            .unwrap()
    };
    let local = run();
    assert!(
        local.status.success(),
        "{}",
        String::from_utf8_lossy(&local.stderr)
    );
    fs::write(
        root.join("ember.toml"),
        "[dependencies]\ndrivers={git='https://github.com/example/kit'}",
    )
    .unwrap();
    let absent = run();
    assert!(!absent.status.success());
    assert!(String::from_utf8_lossy(&absent.stderr).contains("Missing pin"));
    assert!(!root.join("ember.lock").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn transitive_paths_stay_with_the_pinned_git_owner() {
    let project = ember_compiler::Project {
        manifest: Some("[dependencies]\nkit={git='https://github.com/example/kit',rev='v1'}"),
        ..Default::default()
    };
    let b = project.compile(
        "fn main(){ let x=kit::get(); }",
        |key| {
            let path = key.strip_prefix("https://github.com/example/kit.git@v1#")?;
            Some(
                match path {
                    "/lib.mbr" => "fn get()=drv::value();",
                    "/ember.toml" => "[dependencies]\ndrv={path='./drivers'}",
                    "/drivers#/lib.mbr" => "mod x; export x::value;",
                    "/drivers#/x.mbr" => "fn value()=7;",
                    _ => return None,
                }
                .into(),
            )
        },
        None,
    );
    assert!(b.program.is_some(), "{:?}", b.diagnostics);
    assert!(
        b.included
            .contains("https://github.com/example/kit.git@v1#/drivers#/x.mbr")
    );
}
