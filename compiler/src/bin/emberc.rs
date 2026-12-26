//! Native Ember driver. The filesystem is confined to this layer.
use std::{
    env, fs,
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

const USAGE: &str = "Usage: emberc [--target-memory SIZE] [--target-stack SIZE] [--check | --test | --emit bin|asm|json] [-o PATH] FILE.mbr|FILE.ember
Use lib.mbr or lib.ember to check a library without an entry point.
Use --test to run local @test functions on isolated CPUs.
Default output is FILE.bin. Use -o - for stdout.
Absolute Ember include paths start in the entry file's directory.";

fn run() -> Result<(), Box<dyn std::error::Error>> {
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
    let read = |name: &str| {
        let path = root.join(name.strip_prefix('/')?).canonicalize().ok()?;
        if !path.starts_with(root) || !path.is_file() {
            return None;
        }
        fs::read_to_string(path).ok()
    };
    if emit == "test" {
        let report = ember_compiler::run_tests(&src, read, library, target);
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
    let b = if library {
        ember_compiler::check_library(&src, read)
    } else {
        ember_compiler::compile_for(&src, read, target)
    };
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
