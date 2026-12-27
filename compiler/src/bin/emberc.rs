//! Native Ember driver. The filesystem is confined to this layer.
#[path = "emberc/github.rs"]
mod github;
use ember_compiler::{Lock, Project};
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

const USAGE: &str = "Usage: emberc [--locked | --update] [--target-memory SIZE] [--target-stack SIZE] [--check | --test | --emit bin|asm|json] [-o PATH] FILE.mbr|FILE.ember
Use lib.mbr or lib.ember to check a library without an entry point.
Use --test to run local @test functions on isolated CPUs.
An adjacent ember.toml enables project dependencies. --locked requires existing Git pins.
--update refreshes Git revisions in ember.lock. Public GitHub reads use curl.
Default output is FILE.bin. Use -o - for stdout.
Absolute Ember include paths start in the entry file's directory.";

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let (mut update, mut strict) = (false, false);
    let mut target = ember_compiler::Target::default();
    let mut args = env::args_os().skip(1);
    let (mut entry, mut output) = (None, None);
    let mut emit = String::from("bin");
    while let Some(arg) = args.next() {
        match arg.to_str() {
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
    let config = |name: &str| -> io::Result<Option<String>> {
        let path = root.join(name);
        match fs::symlink_metadata(&path) {
            Ok(info) if info.is_file() && info.len() <= 1_000_000 => {
                fs::read_to_string(path).map(Some)
            }
            Ok(_) => Err(io::Error::other(format!(
                "Expected a regular {name} up to 1 MB"
            ))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    };
    let manifest = config("ember.toml")?;
    let project = Project {
        manifest: manifest.as_deref(),
        library,
        target,
        io_base: None,
    };
    let previous = if manifest.is_some() {
        config("ember.lock")?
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
        let read = |name: &str| {
            if let Some(text) = libs.files.get(name) {
                return Some(text.clone());
            }
            let path = root.join(name.strip_prefix('/')?).canonicalize().ok()?;
            if !path.starts_with(root) || !path.is_file() {
                return None;
            }
            fs::read_to_string(path).ok()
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
                if config("ember.lock")? != previous {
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
    if let Some(report) = tests {
        let location = |e: &ember_compiler::Diagnostic| {
            let file = match e.file.as_deref() {
                None | Some("/main") => entry.clone(),
                Some("/lib.mbr") if library => entry.clone(),
                Some(name) => root.join(name.trim_start_matches('/')),
            };
            format!("{}:{}:{}", file.display(), e.at.line, e.at.col)
        };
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
    let b = build.unwrap();
    if !b.diagnostics.is_empty() {
        let messages: Vec<_> = b
            .diagnostics
            .iter()
            .map(|e| {
                let path = match e.file.as_deref() {
                    None | Some("/main") => entry.clone(),
                    Some("/lib.mbr") if library => entry.clone(),
                    Some(path) => root.join(path.trim_start_matches('/')),
                };
                format!(
                    "{}:{}:{}: {}",
                    path.display(),
                    e.at.line,
                    e.at.col,
                    e.reason
                )
            })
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
        "json" => serde_json::to_vec(&b)?,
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
