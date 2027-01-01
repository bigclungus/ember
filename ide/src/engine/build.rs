use super::*;
use crate::project;
use ember_compiler::{Lock, Project, TestReport};

/// All editor coordinates are one-based and workspace-relative. The compiler
/// itself uses the virtual /main, paths relative to it, and expanded lines.
pub struct Output {
    pub entry: String,
    pub assembly: String,
    pub diagnostics: Vec<(Location, String)>,
    pub definitions: BTreeMap<String, Location>,
    aliases: BTreeMap<String, usize>,
    pub lines: Vec<Option<Location>>,
    pub build: Build,
    // One four-byte slot per instruction, rather than a map per byte.
    pub(super) asm_lines: Vec<u32>,
}

fn prefix(entry: &str) -> &str {
    &entry[..entry.rfind('/').map_or(0, |i| i + 1)]
}

fn library(entry: &str) -> bool {
    matches!(entry.rsplit('/').next(), Some("lib.mbr" | "lib.ember"))
}

fn is_asm(entry: &str) -> bool {
    matches!(
        entry
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "s" | "asm" | "emberasm"
    )
}

fn source_path(entry: &str, key: Option<&str>) -> String {
    match key {
        None | Some("/main") => entry.into(),
        Some("/lib.mbr") if library(entry) => entry.into(),
        Some(key) if key.starts_with('/') => format!("{}{}", prefix(entry), &key[1..]),
        Some(key) => key.strip_prefix("workspace:/").unwrap_or(key).into(),
    }
}

fn location(entry: &str, d: &Diagnostic) -> Location {
    Location {
        path: source_path(entry, d.file.as_deref()),
        line: d.at.line.max(1),
        col: d.at.col.max(1),
    }
}

fn source(entry: &str, build: &Build, span: Span) -> Location {
    let mut d = span.err("");
    build.translate(&mut d);
    location(entry, &d)
}

impl Output {
    pub fn qualified(&self, path: &str, word: &str) -> Option<String> {
        let (alias, tail) = word.split_once("::")?;
        let group = &self.build.package_aliases[*self.aliases.get(path)?];
        Some(format!("{}::{tail}", group.redirects.get(alias)?))
    }

    pub fn definition(&self, path: &str, word: &str) -> Option<&Location> {
        let qualified = self.qualified(path, word);
        self.definitions.get(qualified.as_deref().unwrap_or(word))
    }

    pub fn source(&self, span: Span) -> Location {
        source(&self.entry, &self.build, span)
    }

    pub fn asm_line(&self, pc: u32) -> Option<usize> {
        let n = *self.asm_lines.get(pc as usize / 4)?;
        (n != 0).then_some(n as usize)
    }

    pub fn at(&self, pc: u32) -> Option<&Location> {
        self.lines.get(self.asm_line(pc)? - 1)?.as_ref()
    }

    pub(super) fn function(&self, pc: u32) -> Option<&ember_compiler::Function> {
        self.build
            .analysis
            .as_ref()?
            .functions
            .values()
            .find(|f| f.entry <= pc && pc < f.end)
    }

    fn from(entry: String, mut build: Build) -> Self {
        let diagnostics = build
            .diagnostics
            .iter()
            .map(|d| (location(&entry, d), d.reason.clone()))
            .collect();
        let definitions = build
            .definitions
            .iter()
            .map(|(name, &span)| (name.clone(), source(&entry, &build, span)))
            .collect();
        let mut aliases = BTreeMap::new();
        for (i, group) in build.package_aliases.iter().enumerate() {
            for file in &group.files {
                aliases.insert(source_path(&entry, Some(file)), i);
            }
        }
        let assembly = build.assembly.take().unwrap_or_default();
        let mut asm_lines = Vec::new();
        if let Some(program) = &mut build.program {
            if let Some(a) = &build.analysis {
                for (name, func) in &a.functions {
                    program
                        .symbols
                        .insert(name.to_ascii_uppercase(), func.entry);
                }
                for (name, label) in &a.global_labels {
                    if let Some(&address) = program.symbols.get(&label.to_ascii_uppercase()) {
                        program.symbols.insert(name.to_ascii_uppercase(), address);
                    }
                }
            }
            asm_lines.resize(program.words.len(), 0);
            for (i, range) in program.addresses.iter().enumerate() {
                if let Some(r) = range {
                    for pc in (r.start..=r.end).step_by(4) {
                        asm_lines[(pc / 4) as usize] = i as u32 + 1;
                    }
                }
            }
        }
        let lines = if is_asm(&entry) {
            assembly
                .split('\n')
                .enumerate()
                .map(|(i, _)| {
                    Some(Location {
                        path: entry.clone(),
                        line: i + 1,
                        col: 1,
                    })
                })
                .collect()
        } else {
            build
                .lines
                .iter()
                .map(|&id| {
                    let span = build.nodes.get(id)?.span;
                    (span.line != 0).then(|| source(&entry, &build, span))
                })
                .collect()
        };
        Self {
            entry,
            assembly,
            diagnostics,
            definitions,
            aliases,
            lines,
            build,
            asm_lines,
        }
    }

    fn assembly(entry: String, src: &str) -> Self {
        let mut build = Build::default();
        build.assembly = Some(src.into());
        match ember_asm::assemble(src) {
            Ok(p) => {
                build.memory_bytes = p.memory_bytes;
                build.stack_bytes = p.stack_bytes;
                build.program = Some(p);
            }
            Err(message) => {
                let line = message
                    .strip_prefix("Line ")
                    .and_then(|s| s.split_once(':'))
                    .and_then(|(n, _)| n.parse().ok())
                    .unwrap_or(1);
                let d = Span {
                    line,
                    col: 1,
                    ..Default::default()
                }
                .err(message);
                build.error = Some(d.clone());
                build.diagnostics.push(d);
            }
        }
        Self::from(entry, build)
    }
}

#[derive(Default)]
struct Workspace {
    entry: String,
    files: Arc<Files>,
    board: Arc<Files>,
    deps: github::Libraries,
    lock: Lock,
}

impl Workspace {
    fn local(&self, path: &str) -> Option<&String> {
        self.files.get(&format!("{}{path}", prefix(&self.entry)))
    }

    fn load(&mut self, files: Files, entry: String) {
        let base = prefix(&entry);
        if self.entry != entry
            || self.files.get(project::WORKSPACE) != files.get(project::WORKSPACE)
            || ["ember.toml", "ember.lock"]
                .iter()
                .any(|name| self.local(name) != files.get(&format!("{base}{name}")))
        {
            self.deps = github::Libraries::default();
        }
        // A nested project's board wins over a workspace-wide board.
        self.files = Arc::new(files);
        self.board = if !base.is_empty() && self.files.contains_key(&format!("{base}board.toml")) {
            Arc::new(
                self.files
                    .iter()
                    .filter_map(|(k, v)| Some((k.strip_prefix(base)?.into(), v.clone())))
                    .collect(),
            )
        } else {
            self.files.clone()
        };
        self.entry = entry;
    }

    fn run(
        &mut self,
        action: Command,
        revision: u64,
        latest: &AtomicU64,
        debug: &Sender<DebugCommand>,
        tx: &Events,
    ) -> Result<(), String> {
        let stale = || revision != latest.load(Ordering::Relaxed);
        let (run, update, tests, expr) = match action {
            Command::Build { files, entry, run } => {
                self.load(files, entry);
                (run, false, false, None)
            }
            Command::UpdateDependencies => {
                self.deps = github::Libraries::default();
                (None, true, false, None)
            }
            Command::Tests { files, entry } => {
                // Test the current buffers without loading a second program
                // into the debugger or requiring an executable entry point.
                self.load(files, entry);
                (None, false, true, None)
            }
            Command::Value(s) => (None, false, false, Some(s)),
            _ => unreachable!(),
        };
        let entry = &self.entry;
        let src = self
            .files
            .get(entry)
            .ok_or("Select an Ember or assembly entry file")?;
        let output = if is_asm(entry) {
            if tests || expr.is_some() || update {
                return Err("Select an Ember entry file first".into());
            }
            Output::assembly(entry.clone(), src)
        } else {
            let base = prefix(entry);
            let workspace = match project::workspace(&self.files) {
                Ok(spec) => {
                    spec.filter(|ws| ws.members.iter().any(|m| m == base.trim_end_matches('/')))
                }
                Err(error) if tests => return Err(error.reason),
                Err(error) => {
                    let mut b = Build::default();
                    b.error = Some(error.clone());
                    b.diagnostics.push(error);
                    let output = Output::from(entry.clone(), b);
                    let _ = tx.send((revision, Event::Built(Arc::new(output))));
                    return Ok(());
                }
            };
            let manifest = self
                .files
                .get(&format!("{base}ember.toml"))
                .map(String::as_str);
            let lock_path = format!("{base}ember.lock");
            self.lock = if manifest.is_some() {
                self.files
                    .get(&lock_path)
                    .map(|s| Lock::parse(s))
                    .transpose()
                    .map_err(|e| format!("{lock_path}: {e}"))?
                    .unwrap_or_default()
            } else {
                Lock::default()
            };
            let empty = Lock::default();
            let io_base = if expr.is_some() {
                None
            } else {
                hardware::base(&self.board)
            };
            let mut changed = Files::new();
            // Resolve only compiler-requested modules. A local file can never
            // stand in for a pinned source, even in a shared workspace.
            let result = loop {
                if stale() {
                    return Ok(());
                }
                let project = Project {
                    manifest,
                    workspace: workspace.as_ref(),
                    pins: Some(&self.deps.pins),
                    library: library(entry) && expr.is_none(),
                    io_base,
                    ..Default::default()
                };
                let read = |key: &str| {
                    if let Some(path) = key.strip_prefix("workspace:/") {
                        // Only an explicit override can request a sibling. Absolute
                        // Ember includes still resolve inside the selected member.
                        let ws = workspace.as_ref()?;
                        ws.members
                            .iter()
                            .any(|dir| {
                                path.strip_prefix(dir)
                                    .is_some_and(|tail| tail.starts_with('/'))
                            })
                            .then(|| self.files.get(path).cloned())
                            .flatten()
                    } else if let Some(path) = key.strip_prefix('/') {
                        let path = format!("{base}{path}");
                        (&path != entry)
                            .then(|| self.files.get(&path).cloned())
                            .flatten()
                    } else {
                        self.deps.files.get(key).cloned()
                    }
                };
                let (missing, attempt) = if tests {
                    let t = project.tests(src, read);
                    (t.missing.clone(), Err(t))
                } else {
                    let b = project.compile(src, read, expr.as_deref());
                    (b.missing.clone(), Ok(b))
                };
                let Some(key) = missing else { break attempt };
                self.deps
                    .load(&key, if update { &empty } else { &self.lock }, false)
                    .map_err(|e| e.to_string())?;
                if let Some(text) = self.deps.files.get(&key) {
                    changed.insert(key.clone(), text.clone());
                }
            };
            if stale() {
                return Ok(());
            }
            if manifest.is_some()
                && self
                    .deps
                    .pins
                    .commits
                    .iter()
                    .any(|(k, v)| self.lock.commits.get(k) != Some(v))
            {
                self.lock.commits.extend(self.deps.pins.commits.clone());
                let text = toml::to_string(&self.lock).map_err(|e| e.to_string())?;
                changed.insert(lock_path.clone(), text);
            }
            if !changed.is_empty() {
                let _ = tx.send((revision, Event::Files(changed)));
            }
            match result {
                Ok(b) if expr.is_some() => {
                    let value = inspect::evaluate(Output::from(entry.clone(), b))?;
                    let _ = tx.send((revision, Event::Message(value)));
                    return Ok(());
                }
                Err(t) => {
                    let report = report_tests(entry, t);
                    let _ = tx.send((revision, Event::Tests(report)));
                    return Ok(());
                }
                Ok(b) => Output::from(entry.clone(), b),
            }
        };
        if !stale() {
            let output = Arc::new(output);
            let _ = tx.send((revision, Event::Built(output.clone())));
            let _ = debug.send(DebugCommand::Load(
                Image {
                    revision,
                    output,
                    board_files: self.board.clone(),
                },
                run,
            ));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct TestResult {
    pub name: String,
    pub at: Location,
    pub failure: Option<String>,
}

#[derive(Debug, Default)]
pub struct TestResults {
    pub entry: String,
    pub summary: String,
    pub rows: Vec<TestResult>,
}

impl TestResults {
    pub fn log(&self) -> String {
        let mut lines = vec![self.summary.clone()];
        for row in &self.rows {
            let at = &row.at;
            let message = if let Some(reason) = &row.failure {
                format!("FAIL {} · {reason}", row.name)
            } else {
                format!("PASS {}", row.name)
            };
            lines.push(format!("{}:{}:{}  {message}", at.path, at.line, at.col));
        }
        lines.join("\n")
    }
}

fn report_tests(entry: &str, report: TestReport) -> TestResults {
    let mut rows = vec![];
    let errors = report.diagnostics.len();
    for d in report.diagnostics {
        rows.push(TestResult {
            name: "Compiler error".into(),
            at: location(entry, &d),
            failure: Some(d.reason),
        });
    }
    let total = report.cases.len();
    let passed = report
        .cases
        .iter()
        .filter(|case| case.failure.is_none())
        .count();
    for case in report.cases {
        rows.push(TestResult {
            name: case.name,
            at: location(entry, case.failure.as_ref().unwrap_or(&case.location)),
            failure: case.failure.map(|d| d.reason),
        });
    }
    let summary = match (errors, total) {
        (0, 0) => "No @test cases found".into(),
        (0, _) => format!("{passed}/{total} tests passed"),
        (_, _) => format!("Test compilation failed · {errors} diagnostic(s)"),
    };
    TestResults {
        entry: entry.into(),
        summary,
        rows,
    }
}

pub(super) fn compile(
    commands: Receiver<(u64, Option<Command>)>,
    debug: Sender<DebugCommand>,
    tx: Events,
    latest: Arc<AtomicU64>,
    pending: Pending,
) {
    let mut project = Workspace::default();
    while let Ok((rev, cmd)) = commands.recv() {
        if rev != latest.load(Ordering::Relaxed) {
            continue;
        }
        let cmd = if let Some(cmd) = cmd {
            cmd
        } else {
            let Some((_, cmd)) = pending.lock().unwrap().take_if(|(id, _)| *id == rev) else {
                continue;
            };
            cmd
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            project.run(cmd, rev, &latest, &debug, &tx)
        }))
        .unwrap_or_else(|_| Err("Compiler panicked while processing the project".into()));
        if let Err(e) = result
            && rev == latest.load(Ordering::Relaxed)
        {
            let _ = tx.send((rev, Event::Error(e)));
        }
    }
}
