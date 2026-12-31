//! Local Gowin synthesis, placement/routing and optional bitstream creation.
//! Like simulation, this flow is for trusted projects. It never contacts a board.
use crate::{device, sim};
use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
#[cfg(unix)]
use std::os::unix::{fs::symlink, process::CommandExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub struct Request {
    pub files: Vec<PathBuf>,
    pub top: String,
    pub cst: Option<String>,
    pub freq_mhz: f64,
    pub route: bool,
    pub device: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Synthesis,
    Route,
}

#[derive(Clone, Debug)]
pub struct Build {
    pub dir: Arc<TempDir>,
    pub root: PathBuf,
    pub top: String,
    pub device: String,
    pub success: bool,
    /// A routed artifact can be available for analysis even if timing failed.
    pub routed: bool,
    pub log: String,
    pub synth_log: String,
    pub route_log: String,
    pub error: Option<String>,
    pub constraints: Option<PathBuf>,
    pub freq_mhz: f64,
    pub pack_blocker: Option<String>,
}

impl Build {
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tools {
    pub yosys: Option<PathBuf>,
    pub nextpnr: Option<PathBuf>,
    pub pack: Option<PathBuf>,
}

/// Finder normally starts apps with only the system bin directories on PATH.
pub fn tools() -> Tools {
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
    let find = |key: &str, name: &str| {
        if let Some(path) = env::var_os(key) {
            return sim::executable(path.into());
        }
        dirs.iter().find_map(|dir| sim::executable(dir.join(name)))
    };
    Tools {
        yosys: find("LATCH_YOSYS", "yosys"),
        nextpnr: find("LATCH_NEXTPNR", "nextpnr-himbaechel"),
        pack: find("LATCH_GOWIN_PACK", "gowin_pack"),
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

pub(crate) fn read_log(path: &Path) -> String {
    let mut bytes = vec![];
    if let Ok(file) = File::open(path) {
        let _ = file.take(8 * 1024 * 1024).read_to_end(&mut bytes);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Never invoke a shell. A fresh process group lets us stop children such as
/// ABC as well as the primary synthesis process when limits are reached.
fn run(exe: &Path, args: &[&str], cwd: &Path, output: &Path, seconds: u64) -> Result<(), String> {
    let home = output.parent().unwrap().join("tool-home");
    fs::create_dir_all(&home).map_err(io)?;
    let log = File::create(output).map_err(io)?;
    let mut command = Command::new(exe);
    let child = command
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(io)?)
        .stderr(log)
        .env_remove("EMBER_LAB_TOKEN");
    #[cfg(unix)]
    child.process_group(0);
    let mut child = child
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", exe.display()))?;
    let start = Instant::now();
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(io)? {
            break status;
        }
        if start.elapsed().as_secs() >= seconds
            || fs::metadata(output).is_ok_and(|m| m.len() > 8 * 1024 * 1024)
        {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-KILL", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{name} exceeded its {seconds}s or 8 MiB console limit."
            ));
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    if status.success() {
        return Ok(());
    }
    let log = read_log(output);
    let why = log
        .lines()
        .find(|l| l.contains("ERROR:") || l.starts_with("Error:"))
        .or_else(|| log.lines().rev().find(|l| !l.trim().is_empty()))
        .unwrap_or("");
    Err(format!("{name} ({status}): {why}"))
}

fn source(path: &Path) -> bool {
    matches!(path.extension().and_then(|s| s.to_str()), Some("v" | "sv"))
}

fn project_root(files: &[PathBuf]) -> Result<PathBuf, String> {
    let mut root = files
        .first()
        .and_then(|p| p.parent())
        .ok_or("Choose an RTL module.")?;
    while !files.iter().all(|p| p.starts_with(root)) {
        root = root
            .parent()
            .ok_or("The project files have no common directory.")?;
    }
    Ok(root.to_owned())
}

/// Remove only testbench declarations in mixed design/test files. Keep all
/// line breaks so the locations in Yosys reports still point into the editor.
fn strip_benches(text: &str, omit: &[&sim::Bench]) -> Result<String, String> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_systemverilog::LANGUAGE.into())
        .map_err(|e| e.to_string())?;
    let tree = parser
        .parse(text, None)
        .ok_or("Cannot separate testbench declarations.")?;
    let mut out = text.as_bytes().to_vec();
    let root = tree.root_node();
    for node in root.named_children(&mut root.walk()) {
        if node.kind() != "module_declaration" {
            continue;
        }
        let Some(header) = node.named_child(0) else {
            continue;
        };
        let name = header
            .named_children(&mut header.walk())
            .find(|n| n.kind() == "simple_identifier")
            .map(|n| &text[n.byte_range()]);
        if omit.iter().any(|b| Some(b.top.as_str()) == name) {
            for byte in &mut out[node.byte_range()] {
                if *byte != 10 && *byte != 13 {
                    *byte = b' ';
                }
            }
        }
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

// Windows directory symlinks require Developer Mode or elevated rights.
// Alias only the private staged tree, never files in the user's workspace.
#[cfg(windows)]
fn mirror_include(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let path = item.path();
        let target = dst.join(item.file_name());
        let kind = item.file_type()?;
        if kind.is_dir() {
            mirror_include(&path, &target)?;
        } else if kind.is_file() && fs::hard_link(&path, &target).is_err() {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

/// Copy a snapshot with original paths. Relative includes and memory image
/// filenames resolve inside this directory, never through a shell script.
fn stage(
    dir: &Path,
    root: &Path,
    top: &str,
    files: &[PathBuf],
) -> Result<BTreeSet<PathBuf>, String> {
    let project = dir.join("project");
    fs::create_dir(&project).map_err(io)?;
    let mut sources = vec![];
    let mut includes = BTreeSet::new();
    for path in files {
        let rel = path.strip_prefix(root).map_err(|e| e.to_string())?;
        if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err("Choose project files without parent-directory components.".into());
        }
        if !matches!(
            rel.extension().and_then(|e| e.to_str()),
            Some("v" | "sv" | "vh" | "svh" | "mem" | "hex" | "binmem" | "bin" | "dat")
        ) {
            continue;
        }
        let dst = project.join(rel);
        fs::create_dir_all(dst.parent().unwrap()).map_err(io)?;
        if source(path) {
            sources.push((
                rel.to_owned(),
                fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
            ));
        } else {
            fs::copy(path, &dst).map_err(io)?;
        }
        includes.insert(rel.parent().unwrap().to_owned());
    }
    let benches = sim::benches(&sources);
    if benches.iter().any(|b| b.top == top) {
        return Err(format!(
            "{top} looks like a testbench. Choose an RTL module with hardware ports."
        ));
    }
    if !top.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        || !top
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$'))
    {
        return Err("Choose a valid RTL module name.".into());
    }
    // Yosys does not consistently handle whitespace in -I arguments. Use
    // internal short aliases that point only into this private snapshot.
    let mut flags = String::new();
    for i in 0..includes.len() {
        let _ = write!(flags, " -I../inc{i}");
    }
    let mut script = String::new();
    for (path, text) in sources {
        let omit = benches
            .iter()
            .filter(|b| b.path == path)
            .collect::<Vec<_>>();
        let content = if omit.is_empty() {
            text
        } else {
            if sim::module_lines(&text)
                .iter()
                .all(|(s, _)| omit.iter().any(|b| &b.top == s))
                && !text.contains("package ")
                && !text.contains("interface ")
            {
                continue;
            }
            strip_benches(&text, &omit)?
        };
        // Yosys uses its own command parser. Block separators, quoting,
        // globbing and line continuation in script operands.
        let name = path.to_str().ok_or("RTL filenames must use UTF-8.")?;
        #[cfg(windows)]
        let name = name.replace('\\', "/");
        if name
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\\' | ';' | '#' | '*' | '?' | '[' | ']'))
        {
            return Err(format!(
                "Rename {name} to remove special Yosys script characters."
            ));
        }
        fs::write(project.join(&path), content).map_err(io)?;
        let dialect = if name.ends_with(".sv") { " -sv" } else { "" };
        let _ = writeln!(
            script,
            "read_verilog{dialect} -defer -noassert -noassume -norestrict{flags} \"./{name}\""
        );
    }
    if script.is_empty() {
        return Err("No synthesizable Verilog sources found.".into());
    }
    let _ = writeln!(
        script,
        "synth_gowin -family gw2a -top {top} -json ../synth.json"
    );
    script.push_str("check -assert\ntee -o ../stats.json stat -json\nwrite_verilog -noexpr -noattr ../synth.v\n");
    for (i, rel) in includes.iter().enumerate() {
        let alias = dir.join(format!("inc{i}"));
        #[cfg(unix)]
        symlink(Path::new("project").join(rel), alias).map_err(io)?;
        #[cfg(windows)]
        mirror_include(&project.join(rel), &alias).map_err(io)?;
    }
    fs::write(dir.join("synth.ys"), script).map_err(io)?;
    Ok(includes)
}

fn json(path: &Path) -> Result<serde_json::Value, String> {
    let input = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if input.metadata().map_err(io)?.len() > 128 * 1024 * 1024 {
        return Err(format!(
            "{} exceeds the 128 MiB analysis limit.",
            path.display()
        ));
    }
    serde_json::from_reader(std::io::BufReader::new(input))
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn execute(
    req: &Request,
    files: &[PathBuf],
    build: &mut Build,
    includes: &mut BTreeSet<PathBuf>,
    mut progress: impl FnMut(Stage),
) -> Result<(), String> {
    progress(Stage::Synthesis);
    let dev = device::DEVICES
        .iter()
        .find(|d| d.part == build.device)
        .ok_or("Choose a supported Gowin part.")?;
    let tools = tools();
    let yosys = tools
        .yosys
        .ok_or("Yosys not found. Install Yosys or set LATCH_YOSYS.")?;
    *includes = stage(build.dir.path(), &build.root, &build.top, files)?;
    if let Some(cst) = req.cst.as_deref().filter(|s| !s.trim().is_empty()) {
        let path = build.path("pins.cst");
        fs::write(&path, device::normalize_cst(cst)).map_err(io)?;
        build.constraints = Some(path);
    }
    run(
        &yosys,
        &["-s", "../synth.ys"],
        &build.path("project"),
        &build.path("synth.log"),
        180,
    )?;
    let synth = json(&build.path("synth.json"))?;
    let ports = device::ports(&synth, &req.top);
    if ports.is_empty() {
        return Err("No hardware I/O ports found. Choose the design's RTL top.".into());
    }
    if !req.route {
        build.pack_blocker = Some("Run place and route before packing.".into());
        return Ok(());
    }
    progress(Stage::Route);
    if !req.freq_mhz.is_finite() || req.freq_mhz <= 0.0 {
        return Err("Enter a positive clock frequency in MHz.".into());
    }
    let raw = req
        .cst
        .as_deref()
        .filter(|cst| !cst.trim().is_empty())
        .ok_or("Synthesis completed. Assign all pins in a CST file to place and route.")?;
    // Validate the original buffer so diagnostics keep their exact line
    // numbers even when normalization splits a line into several commands.
    let issues = device::validate(dev, &ports, raw);
    if !issues.is_empty() {
        return Err(format!("Pin constraints: {}", issues.join("\n")));
    }
    let router = tools
        .nextpnr
        .ok_or("nextpnr-himbaechel not found. Install Gowin tools or set LATCH_NEXTPNR.")?;
    let result = run(
        &router,
        &[
            "--json",
            "synth.json",
            "--write",
            "route.json",
            "--report",
            "report.json",
            "--detailed-timing-report",
            "--freq",
            &req.freq_mhz.to_string(),
            "--device",
            dev.part,
            "--vopt",
            &format!("family={}", dev.family),
            "--vopt",
            "cst=pins.cst",
            "--routed-svg",
            "design.svg",
            "--sdf",
            "timing.sdf",
        ],
        build.dir.path(),
        &build.path("route.log"),
        300,
    );
    build.routed = build
        .path("route.json")
        .metadata()
        .is_ok_and(|m| m.len() > 0);
    result?;
    if !build.routed {
        return Err("nextpnr produced no routed design.".into());
    }
    let _ = json(&build.path("report.json"))?;
    if tools.pack.is_none() {
        build.pack_blocker = Some("gowin_pack not found. Set LATCH_GOWIN_PACK.".into());
    }
    Ok(())
}

/// Tool and design errors are returned on the build to preserve reports,
/// warnings, source locations and successful intermediate artifacts.
pub fn build(req: Request, progress: impl FnMut(Stage)) -> Result<Build, String> {
    let dir = Arc::new(
        tempfile::Builder::new()
            .prefix("latch-gowin-")
            .tempdir()
            .map_err(io)?,
    );
    let cwd = env::current_dir().map_err(io)?;
    let files = req.files.iter().map(|p| cwd.join(p)).collect::<Vec<_>>();
    let root = project_root(&files)?;
    let mut b = Build {
        dir,
        root,
        top: req.top.clone(),
        device: req.device.clone(),
        freq_mhz: req.freq_mhz,
        success: false,
        routed: false,
        constraints: None,
        pack_blocker: None,
        error: None,
        synth_log: String::new(),
        route_log: String::new(),
        log: String::new(),
    };
    let mut includes = BTreeSet::new();
    match execute(&req, &files, &mut b, &mut includes, progress) {
        Ok(()) => b.success = true,
        Err(error) => {
            b.pack_blocker = Some(error.clone());
            b.error = Some(error);
        }
    }
    b.synth_log = read_log(&b.path("synth.log"));
    // Resolve our private -I aliases for the clickable warnings in the IDE.
    // The artifact on disk is the unmodified tool output.
    if b.synth_log.contains("../inc") {
        for (index, relative) in includes.iter().enumerate() {
            let prefix = if relative.as_os_str().is_empty() {
                "./".to_owned()
            } else {
                format!("{}/", relative.display())
            };
            b.synth_log = b.synth_log.replace(&format!("../inc{index}/"), &prefix);
        }
    }
    b.route_log = read_log(&b.path("route.log"));
    b.log = format!("{}\n{}", b.synth_log, b.route_log);
    if let Some(e) = &b.error {
        let _ = writeln!(b.log, "ERROR: {e}");
    }
    Ok(b)
}

/// Pack only on explicit request and only after a fully constrained,
/// timing-clean route. No flashing or device communication is performed.
pub fn pack(build: &Build) -> Result<PathBuf, String> {
    if let Some(reason) = &build.pack_blocker {
        return Err(reason.clone());
    }
    if !build.success || !build.routed || build.constraints.is_none() {
        return Err("A successful, fully constrained route is required.".into());
    }
    let dev = device::DEVICES
        .iter()
        .find(|d| d.part == build.device)
        .ok_or("Unknown device.")?;
    let pack = tools().pack.ok_or("gowin_pack not found.")?;
    let temp = tempfile::tempdir_in(build.dir.path()).map_err(io)?;
    let packed = temp.path().join("design.fs");
    run(
        &pack,
        &["-c", "-d", dev.family, "-o", "design.fs", "../route.json"],
        temp.path(),
        &build.path("pack.log"),
        120,
    )?;
    if !packed.metadata().is_ok_and(|m| m.len() > 0) {
        return Err("gowin_pack produced no bitstream.".into());
    }
    let dest = build.path("design.fs");
    fs::rename(packed, &dest).map_err(io)?;
    Ok(dest)
}
