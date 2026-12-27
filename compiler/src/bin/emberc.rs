//! Native Ember driver. The filesystem is confined to this layer.
#[path = "emberc/github.rs"]
mod github;
use ember_compiler::{Lock, Project, Workspace};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "Usage: emberc [--workspace FILE] [--locked | --update] [--target-memory SIZE] [--target-stack SIZE] [--check | --test | --emit bin|asm|json] [-o PATH] FILE.mbr|FILE.ember
Use --version to print the compiler version.
Use lib.mbr or lib.ember to check a library without an entry point.
Use --test to run local @test functions on isolated CPUs.
An adjacent ember.toml enables project dependencies. --locked requires existing Git pins.
Run from a directory containing ember.workspace.toml to apply its dependency overrides
to a member, or point --workspace at the workspace manifest explicitly.
--update refreshes Git revisions in ember.lock. Public GitHub reads use curl.
Default output is FILE.bin. Use -o - for stdout.
Absolute Ember include paths start in the entry file's directory.";

fn config(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() && info.len() <= 1_000_000 => fs::read_to_string(path).map(Some),
        Ok(_) => Err(io::Error::other(format!(
            "Expected a regular {} up to 1 MB",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

struct OpenWorkspace {
    dir: PathBuf,
    member: String,
    spec: Workspace,
}

impl OpenWorkspace {
    // Never search ancestors. Running from inside a member should reproduce
    // a standalone checkout even when a parent contains a workspace file.
    fn open(
        project: &Path,
        explicit: Option<PathBuf>,
    ) -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let cwd = env::current_dir()?.canonicalize()?;
        if explicit.is_none() && (cwd == project || !project.starts_with(&cwd)) {
            return Ok(None);
        }
        let file = cwd.join(
            explicit
                .as_deref()
                .unwrap_or(Path::new("ember.workspace.toml")),
        );
        let Some(text) = config(&file)? else {
            if explicit.is_some() {
                return Err(format!("Workspace file not found: {}", file.display()).into());
            }
            return Ok(None);
        };
        let spec = Workspace::parse(&text).map_err(|e| {
            format!(
                "{}:{}:{}: {}",
                file.display(),
                e.at.line,
                e.at.col,
                e.reason
            )
        })?;
        let dir = file
            .parent()
            .ok_or("No workspace directory")?
            .canonicalize()?;
        let Some(member) = spec.members.iter().find(|m| dir.join(m) == project) else {
            if explicit.is_some() {
                return Err(format!(
                    "{} is not a member of {}",
                    project.display(),
                    file.display()
                )
                .into());
            }
            return Ok(None);
        };
        Ok(Some(Self {
            dir,
            member: member.clone(),
            spec,
        }))
    }

    fn read(&self, name: &str) -> Option<String> {
        let path = Path::new(name);
        let member = self
            .spec
            .members
            .iter()
            .filter(|m| path.starts_with(m))
            .max_by_key(|m| m.len())?;
        read_inside(&self.dir.join(member), path.strip_prefix(member).ok()?)
    }

    fn source_path(&self, key: &str, entry: &Path, library: bool) -> String {
        if let Some(path) = key.strip_prefix("workspace:/") {
            format!("/{path}")
        } else if key == "/main" || library && key == "/lib.mbr" {
            format!(
                "/{}/{}",
                self.member,
                entry.file_name().unwrap().to_string_lossy()
            )
        } else if key.starts_with('/') {
            format!("/{}{key}", self.member)
        } else {
            key.to_owned()
        }
    }
}

// Confine symlinks to the individual package, including workspace siblings.
fn read_inside(root: &Path, name: &Path) -> Option<String> {
    let path = root.join(name).canonicalize().ok()?;
    if !path.starts_with(root) || !path.is_file() {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (mut update, mut strict) = (false, false);
    let mut target = ember_compiler::Target::default();
    let mut args = env::args_os().skip(1);
    let (mut entry, mut output) = (None, None);
    let mut workspace_file = None;
    let mut emit = String::from("bin");
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-V" | "--version") => {
                println!("emberc {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some(option @ ("--target-memory" | "--target-stack")) => {
                let size = ember_compiler::parse_size(&args.next().ok_or(USAGE)?.to_string_lossy())
                    .ok_or("Expected target size in bytes, KiB or MiB")?;
                if option == "--target-memory" {
                    target.memory = Some(size)
                } else {
                    target.stack = Some(size)
                }
            }
            Some("--emit") => {
                emit = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .ok_or(USAGE)?
            }
            Some("--locked") => strict = true,
            Some("--workspace") if workspace_file.is_none() => {
                workspace_file = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            Some("--update") => update = true,
            Some("--test") => emit = "test".into(),
            Some("--check") => emit = "check".into(),
            Some("-o") => output = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            Some(s) if s.starts_with('-') => {
                return Err(format!("Unknown option {s}\n{USAGE}").into());
            }
            _ if entry.is_none() => entry = Some(PathBuf::from(arg)),
            _ => return Err(USAGE.into()),
        }
    }
    let entry = entry.ok_or(USAGE)?;
    if !matches!(emit.as_str(), "check" | "test" | "bin" | "asm" | "json")
        || matches!(emit.as_str(), "check" | "test") && output.is_some()
    {
        return Err(USAGE.into());
    }
    let src = fs::read_to_string(&entry).map_err(|e| format!("{}: {e}", entry.display()))?;
    let file = entry.canonicalize()?;
    let root = file.parent().ok_or("No project directory")?;
    let library = matches!(
        entry.file_name().and_then(|n| n.to_str()),
        Some("lib.mbr" | "lib.ember")
    );
    if library && emit == "bin" && output.is_none() {
        emit = "check".into();
    }
    if library && !matches!(emit.as_str(), "check" | "test" | "json") {
        return Err(
            "A library supports --check or --emit json. Compile main.mbr to produce an executable"
                .into(),
        );
    }
    if strict && update {
        return Err(USAGE.into());
    }
    let workspace = OpenWorkspace::open(root, workspace_file)?;
    let manifest = config(&root.join("ember.toml"))?;
    let previous = if manifest.is_some() {
        config(&root.join("ember.lock"))?
    } else {
        None
    };
    let mut lock = previous
        .as_deref()
        .map(Lock::parse)
        .transpose()
        .map_err(|e| format!("ember.lock: {e}"))?
        .unwrap_or_default();
    let empty = Lock::default();
    let mut libs = github::Libraries::default();
    let (build, tests) = loop {
        let project = Project {
            manifest: manifest.as_deref(),
            workspace: workspace.as_ref().map(|ws| &ws.spec),
            pins: Some(&libs.pins),
            library,
            target,
            io_base: None,
        };
        let read = |name: &str| {
            if let Some(path) = name.strip_prefix("workspace:/") {
                workspace.as_ref()?.read(path)
            } else if let Some(path) = name.strip_prefix('/') {
                read_inside(root, Path::new(path))
            } else {
                libs.files.get(name).cloned()
            }
        };
        let (build, tests) = if emit == "test" {
            (None, Some(project.tests(&src, read)))
        } else {
            (Some(project.compile(&src, read, None)), None)
        };
        let missing = build
            .as_ref()
            .and_then(|b| b.missing.as_deref())
            .or_else(|| tests.as_ref().and_then(|t| t.missing.as_deref()));
        let Some(key) = missing else {
            break (build, tests);
        };
        if manifest.is_none() {
            return Err(format!(
                "Add ember.toml beside the entry file to enable GitHub dependencies ({key})"
            )
            .into());
        }
        libs.load(key, if update { &empty } else { &lock }, strict)?;
    };
    let success = build.as_ref().is_some_and(|b| b.diagnostics.is_empty())
        || tests.as_ref().is_some_and(|t| t.diagnostics.is_empty());
    if success && manifest.is_some() && !strict {
        let old = lock.commits.clone();
        lock.commits.extend(libs.pins.commits);
        if old != lock.commits {
            let text = toml::to_string(&lock)?;
            let temp = root.join(format!(".ember.lock.{}.tmp", std::process::id()));
            let mut file = fs::File::create_new(&temp)?;
            let save = || -> io::Result<()> {
                file.write_all(text.as_bytes())?;
                drop(file);
                if config(&root.join("ember.lock"))? != previous {
                    return Err(io::Error::other("ember.lock changed on disk"));
                }
                fs::rename(&temp, root.join("ember.lock"))
            };
            if let Err(e) = save() {
                let _ = fs::remove_file(temp);
                return Err(e.into());
            }
        }
    }
    let location = |e: &ember_compiler::Diagnostic| {
        let file = match e.file.as_deref() {
            None | Some("/main") => entry.clone(),
            Some("/lib.mbr") if library => entry.clone(),
            Some(name) => match (workspace.as_ref(), name.strip_prefix("workspace:/")) {
                (Some(ws), Some(path)) => ws.dir.join(path),
                _ => root.join(name.trim_start_matches('/')),
            },
        };
        format!("{}:{}:{}", file.display(), e.at.line, e.at.col)
    };
    if let Some(report) = tests {
        for e in &report.diagnostics {
            eprintln!("{}: {}", location(e), e.reason);
        }
        if !report.diagnostics.is_empty() {
            return Err("Could not compile tests".into());
        }
        let mut failed = 0;
        for case in &report.cases {
            if let Some(e) = &case.failure {
                failed += 1;
                println!("FAIL {} at {}: {}", case.name, location(e), e.reason);
            } else {
                println!("PASS {}", case.name);
            }
        }
        println!("{} passed, {} failed", report.cases.len() - failed, failed);
        if failed != 0 {
            return Err("Test run failed".into());
        }
        return Ok(());
    }
    let mut b = build.unwrap();
    if !b.diagnostics.is_empty() {
        let messages: Vec<_> = b
            .diagnostics
            .iter()
            .map(|e| format!("{}: {}", location(e), e.reason))
            .collect();
        return Err(messages.join("\n").into());
    }
    let data: Vec<u8> = match emit.as_str() {
        "check" => return Ok(()),
        "bin" => b
            .program
            .as_ref()
            .unwrap()
            .words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect(),
        "asm" => format!("{}\n", b.assembly.as_ref().unwrap()).into_bytes(),
        "json" => {
            if let Some(ws) = &workspace {
                let source = |key: &str| ws.source_path(key, &entry, library);
                for row in &mut b.origins {
                    row.file = source(&row.file);
                }
                b.included = b.included.iter().map(|p| source(p)).collect();
                for package in &mut b.package_aliases {
                    package.files = package.files.iter().map(|p| source(p)).collect();
                }
            }
            serde_json::to_vec(&b)?
        }
        _ => unreachable!(),
    };
    let path = output.unwrap_or_else(|| entry.with_extension(emit));
    if path.as_os_str() == "-" {
        io::stdout().lock().write_all(&data)?;
    } else {
        if path.canonicalize().as_ref().ok() == Some(&file) {
            return Err("Output would overwrite the entry file".into());
        }
        fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("emberc: {e}");
            ExitCode::FAILURE
        }
    }
}
