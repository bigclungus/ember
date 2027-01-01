//! Verilator backend. All operations in this module block. Run them on a
//! worker thread. HDL is executable input: only run trusted projects.
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::env;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

mod bench;
pub(crate) use bench::test_checked;
pub use bench::{Assertion, Bench, TestResult, Verdict, benches, test};

#[cfg(test)]
mod tests;
mod vcd;

const TRACE_LIMIT: u64 = 64 * 1024 * 1024;
const LOG_LIMIT: u64 = 512 * 1024;
const MAX_CYCLES: usize = 10_000;

#[derive(Clone, Debug)]
pub struct Request {
    /// Preserve workspace-relative includes even when every file is nested.
    pub root: Option<PathBuf>,
    /// Project files. Only .v/.sv are translation units. Other files contribute
    /// include search paths and help resolve the common project directory.
    pub files: Vec<PathBuf>,
    pub top: String,
    pub cycles: usize,
    pub drives: Vec<Drive>,
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub signal: String,
    pub at_ns: u64,
    pub value: u64,
}

#[derive(Clone, Debug)]
pub struct Port {
    pub name: String,
    pub width: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Signal {
    pub name: String,
    pub path: String,
    pub width: usize,
    /// Monotonically increasing integer ns and full-width binary strings.
    pub changes: Vec<(u64, String)>,
}

impl Signal {
    pub fn value_at(&self, t_ns: u64) -> &str {
        let n = self.changes.partition_point(|(t, _)| *t <= t_ns);
        if n == 0 { "x" } else { &self.changes[n - 1].1 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Trace {
    pub signals: Vec<Signal>,
    pub inputs: Vec<Port>,
    pub duration_ns: u64,
    pub log: String,
    pub edges: Vec<u64>,
    pub top: String,
    pub vcd: Arc<[u8]>,
    /// Dynamic block/branch hit times, keyed by source path and 1-based line.
    pub hits: HashMap<(PathBuf, usize), Vec<u64>>,
}

impl Trace {
    pub fn hits_at(&self, path: &Path, line: usize) -> &[u64] {
        self.hits
            .get(&(path.to_owned(), line))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

pub fn clock(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "clk"
            | "clock"
            | "i_clk"
            | "clk_i"
            | "i_clock"
            | "clock_i"
            | "sys_clk"
            | "sys_clock"
            | "clk_in"
            | "clock_in"
            | "aclk"
            | "pclk"
    )
}

pub fn default_value(name: &str, t_ns: u64) -> u64 {
    if clock(name) {
        return (t_ns / 5) & 1;
    }
    let lower = name.to_ascii_lowercase();
    let n = lower.trim_start_matches("i_").trim_end_matches("_i");
    let v = match n {
        "rst" | "reset" | "areset" | "arst" | "srst" | "reset_in" => t_ns < 12,
        "rst_n" | "reset_n" | "rstn" | "resetn" | "aresetn" | "arst_n" | "srst_n" | "rst_b"
        | "reset_b" | "rst_ni" | "reset_ni" => t_ns >= 12,
        "en" | "enable" | "ce" | "clk_en" | "clock_enable" => true,
        _ => false,
    };
    u64::from(v)
}

/// A lightweight lexer for populating the top selector while the buffer
/// may be syntactically incomplete. Elaboration is left to Verilator.
#[cfg(test)]
pub fn modules(source: &str) -> Vec<String> {
    module_lines(source)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

pub fn module_lines(source: &str) -> Vec<(String, usize)> {
    let mut names = Vec::new();
    let mut expect_name = false;
    let mut line = 1;
    let mut start = 0;
    let mut bytes = source.bytes().peekable();
    while let Some(c) = bytes.next() {
        match c {
            b'/' if bytes.peek() == Some(&b'/') => {
                bytes.find(|&b| b == 10);
            }
            b'/' if bytes.peek() == Some(&b'*') => {
                while let Some(b) = bytes.next() {
                    if b == b'*' && bytes.next_if_eq(&b'/').is_some() {
                        break;
                    }
                }
            }
            b'"' => {
                while let Some(b) = bytes.next() {
                    if b == b'\\' {
                        bytes.next();
                    } else if b == b'"' {
                        break;
                    }
                }
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                let mut word = String::from(c as char);
                while let Some(b) =
                    bytes.next_if(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
                {
                    word.push(b as char);
                }
                match word.as_str() {
                    "module" | "macromodule" => expect_name = true,
                    "automatic" | "static" => {}
                    _ if expect_name => {
                        let end = source.len() - bytes.len();
                        line += source.as_bytes()[start..end]
                            .iter()
                            .filter(|&&b| b == 10)
                            .count();
                        start = end;
                        names.push((word, line));
                        expect_name = false;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    names
}

/// Tool processes change working directory. Resolve absolute executables
/// here so a project cannot shadow a missing program or supply a script
/// to the Windows command interpreter.
pub(crate) fn executable(path: PathBuf) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    #[cfg(windows)]
    let path = match path.extension() {
        None => path.with_extension("exe"),
        Some(ext) if ext.eq_ignore_ascii_case("exe") => path,
        _ => return None,
    };
    let meta = path.metadata().ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    meta.is_file().then_some(path)
}

/// Finder launches apps with a minimal PATH. Use the same directories
/// for discovery and for helper programs invoked by Verilator, make or Yosys.
pub(crate) fn tool_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = env::var_os("LATCH_TOOLCHAIN").map(PathBuf::from) {
        dirs.push(dir.join("bin"));
        dirs.push(dir);
    }
    if let Ok(exe) = env::current_exe()
        && let Some(bin) = exe.parent()
    {
        dirs.push(bin.join("../Resources/toolchain/bin"));
        dirs.push(bin.join("../../../Latch/toolchain/bin"));
        dirs.push(bin.join("../../toolchain/bin"));
    }
    if let Some(home) = env::var_os("LATCH_HOME") {
        dirs.push(PathBuf::from(home).join("Tools/bin"));
    }
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Library/Application Support/Latch/Tools/bin"));
    }
    dirs.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from));
    #[cfg(unix)]
    dirs.extend(["/usr/bin", "/bin"].map(PathBuf::from));
    dirs.retain(|dir| dir.is_absolute());
    dirs
}

pub(crate) fn tool_command(exe: &Path) -> Result<Command, String> {
    let mut dirs: Vec<PathBuf> = exe.parent().map(Path::to_owned).into_iter().collect();
    for dir in tool_dirs() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    let path = env::join_paths(dirs).map_err(|e| format!("Invalid RTL tool search path: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.env("PATH", path);
    Ok(cmd)
}

pub fn available() -> Option<PathBuf> {
    env::var_os("LATCH_VERILATOR")
        .map(PathBuf::from)
        .into_iter()
        .chain(tool_dirs().into_iter().map(|p| p.join("verilator")))
        .find_map(executable)
}

fn source(path: &Path) -> bool {
    matches!(path.extension().and_then(|e| e.to_str()), Some("sv" | "v"))
}

pub(crate) fn paths(files: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    // Absolute editor paths need no access to the process launch directory,
    // which may have been moved or deleted since the IDE started.
    let files = files
        .iter()
        .map(|p| {
            if p.is_absolute() {
                Ok(p.clone())
            } else {
                std::path::absolute(p)
                    .map_err(|e| format!("Cannot resolve RTL path {}: {e}", p.display()))
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !files.iter().any(|p| source(p)) {
        return Err("Add a Verilog (.v) or SystemVerilog (.sv) source file.".into());
    }
    for file in &files {
        match file.metadata() {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(format!("Expected an RTL file at {}", file.display())),
            Err(e) => {
                return Err(format!(
                    "Cannot open RTL file {}: {e}. Refresh the workspace if it moved.",
                    file.display()
                ));
            }
        }
    }
    Ok(files)
}

fn tool(files: &[PathBuf], top: &str, root: Option<&Path>) -> Result<Command, String> {
    let exe = available()
        .ok_or("Verilator was not found. Install Verilator 5 or set LATCH_VERILATOR.")?;
    if top.is_empty()
        || !top
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$'))
    {
        return Err("Choose a valid top module.".into());
    }
    let mut cmd = tool_command(&exe)?;
    cmd.args([
        "--timing",
        "--timescale",
        "1ns/1ps",
        "--assert",
        "-Wno-fatal",
        "--relative-includes",
        "--top-module",
        top,
    ]);
    let mut dirs = files
        .iter()
        .filter_map(|p| p.parent())
        .collect::<BTreeSet<_>>();
    dirs.extend(root);
    if let Some(root) = common_root(files) {
        dirs.insert(root);
    }
    for dir in dirs {
        cmd.arg(format!("-I{}", dir.display()));
    }
    cmd.args(files.iter().filter(|p| source(p)));
    Ok(cmd)
}

fn io_err(e: std::io::Error) -> String {
    e.to_string()
}

/// Bound runtime and memory even for a testbench that spins or prints forever.
/// Every subprocess gets a new process group, including make's compiler jobs.
fn invoke(
    cmd: &mut Command,
    dir: &Path,
    limit: u64,
    stage: &str,
    agent: Option<&AtomicBool>,
) -> Result<String, String> {
    if let Some(cancelled) = agent {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        // Chat must not pass the IDE's environment (including tokens) to HDL
        // or to build tools. Keep the absolute search path from tool_command.
        let path = cmd
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v.map(|s| s.to_owned()));
        cmd.env_clear().env("HOME", dir);
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        for key in [
            "SYSTEMROOT",
            "SystemDrive",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "TMPDIR",
            "SDKROOT",
            "DEVELOPER_DIR",
            "VERILATOR_ROOT",
            "VERILATOR_BIN",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    let log_path = dir.join("latch-tool.log");
    let log = File::create(&log_path)
        .map_err(|e| format!("{stage}: cannot write {}: {e}", log_path.display()))?;
    let child = cmd
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(io_err)?)
        .stderr(log)
        .env_remove("EMBER_LAB_TOKEN");
    #[cfg(unix)]
    child.process_group(0);
    let mut child = child.spawn().map_err(|e| {
        let exe = Path::new(child.get_program());
        let hint = if e.kind() == std::io::ErrorKind::NotFound && exe.is_file() {
            " Check the program's interpreter or runtime dependencies."
        } else {
            ""
        };
        format!("{stage}: cannot start {}: {e}.{hint}", exe.display())
    })?;
    let start = Instant::now();
    let (status, problem) = loop {
        if let Some(status) = child.try_wait().map_err(io_err)? {
            break (status, None);
        }
        let issue = if agent.is_some_and(|c| c.load(Ordering::Relaxed)) {
            Some("cancelled".to_owned())
        } else if start.elapsed().as_secs() >= limit {
            Some(format!("exceeded the {limit}s time limit"))
        } else if fs::metadata(&log_path).is_ok_and(|m| m.len() > LOG_LIMIT) {
            Some("produced too much output".to_owned())
        } else if fs::metadata(dir.join("latch-trace.vcd")).is_ok_and(|m| m.len() > TRACE_LIMIT) {
            Some("exceeded the 64 MiB trace limit. Reduce the cycle count".to_owned())
        } else {
            None
        };
        if issue.is_some() {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-KILL", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            break (child.wait().map_err(io_err)?, issue);
        }
        std::thread::sleep(Duration::from_millis(8));
    };
    let mut bytes = Vec::new();
    File::open(&log_path)
        .map_err(|e| format!("{stage}: cannot read {}: {e}", log_path.display()))?
        .take(LOG_LIMIT)
        .read_to_end(&mut bytes)
        .map_err(io_err)?;
    let output = String::from_utf8_lossy(&bytes).trim().to_owned();
    if let Some(problem) = problem {
        return Err(format!("{stage} {problem}.\n{output}"));
    }
    if !status.success() {
        return Err(format!("{stage} failed ({status}).\n{output}"));
    }
    Ok(output)
}

pub fn lint(request: &Request) -> Result<String, String> {
    lint_checked(request, None)
}

pub(crate) fn lint_checked(
    request: &Request,
    agent: Option<&AtomicBool>,
) -> Result<String, String> {
    let top = &request.top;
    let temp = tempfile::tempdir().map_err(io_err)?;
    let mut cmd = tool(&paths(&request.files)?, top, request.root.as_deref())?;
    cmd.args(["--lint-only", "-Wall", "-Wno-DECLFILENAME"]);
    let log = invoke(&mut cmd, temp.path(), 30, "Verilator lint", agent)?;
    Ok(if log.is_empty() {
        format!("{top}: lint passed.")
    } else {
        log
    })
}

fn common_root(files: &[PathBuf]) -> Option<&Path> {
    let mut root = files.first()?.parent()?;
    while !files.iter().all(|f| f.starts_with(root)) {
        root = root.parent()?;
    }
    (root.parent().is_some()).then_some(root)
}

/// Keep HDL-created files in the run's own directory. Copy only memory
/// images explicitly named by a literal $readmemh/$readmemb reference.
fn stage_images(files: &[PathBuf], root: Option<&Path>, dir: &Path) -> Result<(), String> {
    let mut total = 0;
    for file in files {
        if !source(file)
            && !matches!(
                file.extension().and_then(|e| e.to_str()),
                Some("vh" | "svh")
            )
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        for tail in text.split("$readmem").skip(1) {
            let Some(tail) = tail.strip_prefix(['h', 'b']) else {
                continue;
            };
            let Some(tail) = tail.trim_start().strip_prefix('(') else {
                continue;
            };
            let Some(tail) = tail.trim_start().strip_prefix('"') else {
                continue;
            };
            let Some((path, _)) = tail.split_once('"') else {
                continue;
            };
            let path = Path::new(path);
            // Windows drive-relative and rooted names can replace the
            // staging directory on join even when is_absolute() is false.
            if !path
                .components()
                .all(|c| matches!(c, Component::CurDir | Component::Normal(_)))
            {
                continue;
            }
            let dest = dir.join(path);
            if dest.exists() {
                continue;
            }
            let source = root
                .into_iter()
                .chain(common_root(files))
                .chain(file.parent())
                .map(|base| base.join(path))
                .find(|p| p.is_file());
            if let Some(src) = source {
                total += fs::metadata(&src).map_err(io_err)?.len();
                if total > TRACE_LIMIT {
                    return Err("Memory images exceed 64 MiB.".into());
                }
                fs::create_dir_all(dest.parent().unwrap()).map_err(io_err)?;
                fs::copy(&src, dest).map_err(io_err)?;
            }
        }
    }
    Ok(())
}

/// Verilator emits this public port list *after* parameter elaboration.
/// Parse it instead of guessing widths from HDL source declarations.
fn driver(header: &str) -> (Vec<Port>, String, String) {
    let mut inputs = vec![];
    let mut cases = String::new();
    let mut warnings = String::new();
    for line in header.lines().map(str::trim) {
        let Some((kind, fields)) = line.split_once("(&") else {
            continue;
        };
        if !kind.starts_with("VL_IN") {
            continue;
        }
        let mut fields = fields.split([',', ')']).map(str::trim);
        let Some(name) = fields.next() else {
            continue;
        };
        let Some(msb) = fields.next().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        let Some(lsb) = fields.next().and_then(|n| n.parse::<i32>().ok()) else {
            continue;
        };
        let width = msb.abs_diff(lsb) as usize + 1;
        if width > 64
            || name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            let _ = writeln!(
                warnings,
                "Input {name} is not a scalar or packed bus up to 64 bits. Drive it in a testbench."
            );
            continue;
        }
        let index = inputs.len();
        let mask = u64::MAX >> (64 - width);
        let _ = writeln!(
            cases,
            "case {index}: dut.{name} = value & {mask}ULL; break;"
        );
        inputs.push(Port {
            name: name.into(),
            width,
        });
    }
    let source = include_str!("sim/driver.cpp").replace("/* LATCH_PORTS */", &cases);
    (inputs, source, warnings)
}

fn deck(request: &Request, inputs: &[Port]) -> String {
    let end = (request.cycles.clamp(1, MAX_CYCLES) * 10) as u64;
    let mut events = Vec::<(u64, u8, usize, u64)>::new();
    for (i, p) in inputs.iter().enumerate() {
        events.push((0, 0, i, default_value(&p.name, 0)));
        if clock(&p.name) {
            for t in (5..=end).step_by(5) {
                events.push((t, 0, i, default_value(&p.name, t)));
            }
        } else {
            let mut first_drive = u64::MAX;
            for d in request
                .drives
                .iter()
                .filter(|d| d.signal == p.name && d.at_ns <= end)
            {
                first_drive = first_drive.min(d.at_ns);
                events.push((d.at_ns, u8::from(d.at_ns != 0), i, d.value));
            }
            if first_drive > 12
                && end >= 12
                && default_value(&p.name, 0) != default_value(&p.name, 12)
            {
                events.push((12, 0, i, default_value(&p.name, 12)));
            }
        }
    }
    events.sort_by_key(|&(t, after, ..)| (t, after));
    let mut deck = format!("{end}\n");
    for (t, after, i, v) in events {
        let _ = writeln!(deck, "{t} {after} {i} {v}");
    }
    deck
}

// Verilator's timestamp cache can miss same-length header edits made
// within one second. Always elaborate into a fresh directory. Reuse a
// binary only for an identical generated model, driver and Makefile.
static CACHE: Mutex<VecDeque<TempDir>> = Mutex::new(VecDeque::new());

fn model_path(dir: &Path) -> PathBuf {
    dir.join("obj/VLatch")
        .with_extension(env::consts::EXE_EXTENSION)
}

fn unchanged(new: &Path, old: &Path) -> bool {
    let Ok(files) = fs::read_dir(new.join("obj")) else {
        return false;
    };
    let same =
        |a: PathBuf, b: PathBuf| matches!((fs::read(a), fs::read(b)), (Ok(x), Ok(y)) if x==y);
    model_path(old).is_file()
        && same(new.join("driver.cpp"), old.join("driver.cpp"))
        && files.into_iter().all(|entry| {
            let Ok(entry) = entry else {
                return false;
            };
            if matches!(
                entry.path().extension().and_then(|s| s.to_str()),
                Some("d" | "dat")
            ) {
                return true;
            }
            same(entry.path(), old.join("obj").join(entry.file_name()))
        })
}

pub fn clear_cache() {
    if let Ok(mut guard) = CACHE.try_lock() {
        guard.clear();
    }
}

#[cfg(test)]
pub fn run(request: Request) -> Result<Trace, String> {
    run_with_firmware(request, None)
}

pub(crate) fn run_with_firmware(
    request: Request,
    firmware: Option<crate::rom::Image>,
) -> Result<Trace, String> {
    simulate(request, None, firmware, None)?.ok_or_else(|| "No waveform generated.".into())
}

pub(crate) fn simulate(
    request: Request,
    mut result: Option<&mut TestResult>,
    firmware: Option<crate::rom::Image>,
    agent: Option<&AtomicBool>,
) -> Result<Option<Trace>, String> {
    let files = paths(&request.files)?;
    let candidate = tempfile::tempdir().map_err(io_err)?;
    let dir = candidate.path();
    let staged = bench::prepare(&files, dir, &request.top, result.as_deref_mut())?;
    let mut cmd = tool(&staged, &request.top, request.root.as_deref())?;
    for folder in files
        .iter()
        .filter_map(|p| p.parent())
        .chain(common_root(&files))
        .collect::<BTreeSet<_>>()
    {
        cmd.arg(format!("-I{}", folder.display()));
    }
    // Verilator 5's coverage counters embed the source stem directly in a
    // C++ identifier. Keep simulation available for non-identifier filenames.
    let unsafe_stem = staged.iter().any(|path| {
        matches!(
            path.extension().and_then(|x| x.to_str()),
            Some("sv" | "v" | "vh" | "svh")
        ) && path.file_stem().is_some_and(|name| {
            !name
                .to_string_lossy()
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    });
    if result.is_none() && !unsafe_stem {
        cmd.args(["--coverage-line", "--trace-coverage"]);
    }
    if result.is_none() {
        cmd.args(["--trace", "--trace-underscore", "--trace-max-array", "4096"]);
    }
    cmd.args([
        "--cc",
        "--prefix",
        "VLatch",
        "--Mdir",
        "obj",
        "--exe",
        "driver.cpp",
    ]);
    // Never share native executables between chat and the live design.
    let private = Mutex::new(VecDeque::new());
    let mut cache = (if agent.is_some() { &private } else { &CACHE })
        .lock()
        .map_err(|_| "Restart Latch to clear the Verilator cache.")?;
    let begin = Instant::now();
    let mut log = format!(
        "Verilator · {} · {} source file(s)\n",
        request.top,
        staged.iter().filter(|p| source(p)).count()
    );
    if result.is_none() && unsafe_stem {
        log.push_str(
            "Line breakpoints disabled. Use letters, digits and underscores for HDL filenames.\n",
        );
    }
    let output = invoke(&mut cmd, dir, 60, "Verilator", agent)?;
    if !output.is_empty() {
        let _ = writeln!(log, "{output}");
    }
    let header = fs::read_to_string(dir.join("obj/VLatch.h"))
        .map_err(|e| format!("Verilator did not produce a readable obj/VLatch.h: {e}\n{output}"))?;
    let (inputs, source, warnings) = driver(&header);
    log.push_str(&warnings);
    fs::write(dir.join("driver.cpp"), source).map_err(io_err)?;
    if let Some(i) = cache.iter().position(|c| unchanged(dir, c.path())) {
        cache.rotate_left(i);
    } else {
        let dirs = tool_dirs();
        let make = dirs.iter().find_map(|dir| executable(dir.join("make")));
        #[cfg(windows)]
        let make = make.or_else(|| {
            dirs.iter()
                .find_map(|dir| executable(dir.join("mingw32-make")))
        });
        let mut make = tool_command(
            &make.ok_or("Model compilation requires GNU make and a C++ toolchain on PATH.")?,
        )?;
        make.args([
            "-s",
            "-C",
            "obj",
            "-j4",
            "-f",
            "VLatch.mk",
            "OPT_GLOBAL=-O0",
            "OPT_FAST=-O0",
        ]);
        let output = invoke(
            &mut make,
            dir,
            180,
            "Model compilation (requires make and a C++ toolchain)",
            agent,
        )?;
        if !output.is_empty() {
            let _ = writeln!(log, "{output}");
        }
        if !model_path(dir).is_file() {
            return Err(format!(
                "Model compilation did not produce {}.\n{output}",
                model_path(dir).display()
            ));
        }
        cache.push_front(candidate);
        cache.truncate(4);
    }
    let dir = cache[0].path();
    let _ = writeln!(log, "Model ready in {:.2}s", begin.elapsed().as_secs_f64());
    let run = tempfile::tempdir_in(dir).map_err(io_err)?;
    let cwd = run.path();
    // A cached model can run different firmware without recompiling C++.
    if let Some(image) = firmware {
        fs::write(cwd.join(crate::rom::HEX), image.text).map_err(io_err)?;
    }
    stage_images(&files, request.root.as_deref(), cwd)?;
    fs::write(cwd.join("inputs.txt"), deck(&request, &inputs)).map_err(io_err)?;
    let mut model = Command::new(model_path(dir));
    if result.is_some() {
        model.arg("+latch-test");
    }
    let output = invoke(&mut model, cwd, 20, "Simulation", agent)?;
    if !output.is_empty() {
        let _ = writeln!(log, "{output}");
    }
    // Test runs never replace the user's live trace. Avoid compiling the
    // VCD writer or recording thousands of signals on every test edit.
    if let Some(test) = result {
        bench::report(test, cwd, &output, &mut log)?;
        test.log = log;
        return Ok(None);
    }
    let coverage = fs::read_to_string(cwd.join("lines.dat")).unwrap_or_default();
    let mut trace = vcd::read(&cwd.join("latch-trace.vcd"), &coverage)
        .map_err(|e| format!("Simulation waveform: {e}\n{output}"))?;
    trace.top = request.top;
    trace.inputs = inputs;
    let _ = writeln!(
        log,
        "{} ns · {} signals · {} steps",
        trace.duration_ns,
        trace.signals.len(),
        trace.edges.len()
    );
    log.push_str(&trace.log);
    trace.log = log;
    Ok(Some(trace))
}

pub fn read_vcd(path: &Path) -> Result<Trace, String> {
    vcd::read(path, "")
}
