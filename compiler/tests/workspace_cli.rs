use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ember-ws-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let project = Self(dir);
        for member in ["sandbox", "drivers", "std"] {
            fs::create_dir(project.0.join(member)).unwrap();
        }
        project.write(
            "ember.workspace.toml",
            r#"[workspace]
members = ["sandbox", "drivers", "std"]
[[dependency-overrides]]
git = "https://github.com/example/drivers"
path = "./drivers"
[[dependency-overrides]]
git = "https://github.com/example/std"
rev = "master"
path = "./std"
"#,
        );
        project.write(
            "sandbox/ember.toml",
            "[dependencies]\nkit={git='https://github.com/example/drivers',rev='v1'}",
        );
        project.write("sandbox/main.mbr", "fn main(){ let n=kit::get(); }");
        project.write(
            "drivers/lib.mbr",
            r#"@!repo(base, https://github.com/Example/Std.git)
fn get() = base::mem::value();
@test fn read() { assert(get() == 7, "wrong value") }
"#,
        );
        project.write("std/lib.mbr", "mod mem;");
        project.write("std/mem.ember", "fn value()=7;");
        project
    }

    fn write(&self, file: &str, content: &str) {
        fs::write(self.0.join(file), content).unwrap();
    }

    fn run(&self, cwd: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_emberc"))
            .current_dir(self.0.join(cwd))
            .arg("--locked")
            .args(args)
            .output()
            .unwrap()
    }
}

#[test]
fn workspace_replaces_transitive_dependencies_and_preserves_standalone_builds() {
    let project = Fixture::new("local");
    let build = project.run(".", &["--emit", "json", "-o", "-", "sandbox/main.mbr"]);
    assert!(build.status.success(), "{build:?}");
    let json: serde_json::Value = serde_json::from_slice(&build.stdout).unwrap();
    let origins = json["origins"].as_array().unwrap();
    for path in ["/sandbox/main.mbr", "/drivers/lib.mbr", "/std/mem.ember"] {
        assert!(origins.iter().any(|row| row["file"] == path), "{origins:?}");
    }
    assert!(
        json["included"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "/std/mem.ember")
    );

    let tests = project.run(
        "drivers",
        &[
            "--workspace",
            "../ember.workspace.toml",
            "--test",
            "lib.mbr",
        ],
    );
    assert!(tests.status.success(), "{tests:?}");
    assert!(String::from_utf8_lossy(&tests.stdout).contains("1 passed"));

    let alone = project.run("sandbox", &["--check", "main.mbr"]);
    assert!(!alone.status.success());
    assert!(String::from_utf8_lossy(&alone.stderr).contains("Missing pin"));
    for dir in [".", "drivers", "std", "sandbox"] {
        assert!(!project.0.join(dir).join("ember.lock").exists());
    }
}

#[test]
fn workspace_errors_point_to_the_source_file() {
    let project = Fixture::new("errors");
    project.write("std/mem.ember", "fn value()=missing;");
    for (mode, file) in [
        ("--check", "sandbox/main.mbr"),
        ("--test", "drivers/lib.mbr"),
    ] {
        let bad = project.run(".", &[mode, file]);
        assert!(!bad.status.success());
        let name = project.0.canonicalize().unwrap().join("std/mem.ember");
        assert!(
            String::from_utf8_lossy(&bad.stderr).contains(&format!("{}:1:", name.display())),
            "{bad:?}"
        );
    }

    project.write(
        "ember.workspace.toml",
        "[workspace]\nmembers = ['../escape']",
    );
    let bad = project.run(".", &["--check", "sandbox/main.mbr"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("ember.workspace.toml:"));
}

#[test]
fn unlisted_projects_do_not_inherit_workspace_dependencies() {
    let project = Fixture::new("unlisted");
    fs::rename(project.0.join("sandbox"), project.0.join("other")).unwrap();
    let alone = project.run(".", &["--check", "other/main.mbr"]);
    assert!(!alone.status.success());
    assert!(String::from_utf8_lossy(&alone.stderr).contains("Missing pin"));
    let explicit = project.run(
        ".",
        &[
            "--workspace",
            "ember.workspace.toml",
            "--check",
            "other/main.mbr",
        ],
    );
    assert!(!explicit.status.success());
    assert!(String::from_utf8_lossy(&explicit.stderr).contains("not a member"));
}

#[cfg(unix)]
#[test]
fn workspace_symlinks_cannot_cross_member_boundaries() {
    let project = Fixture::new("link");
    let from = project.0.join("std/mem.ember");
    let outside = project.0.join("sandbox/hidden.mbr");
    fs::rename(&from, &outside).unwrap();
    std::os::unix::fs::symlink(&outside, from).unwrap();
    let bad = project.run(".", &["--check", "sandbox/main.mbr"]);
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("Module not found"),
        "{bad:?}"
    );
}

#[test]
fn compiler_version_needs_no_project() {
    let output = Command::new(env!("CARGO_BIN_EXE_emberc"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        concat!("emberc ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
}
