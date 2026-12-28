//! Host-independent Ember compilation. Node IDs index a stable arena shared
//! by type information, debug data and generated assembly source mappings.
use ember_asm::Program;
use ember_cpu::STACK_TOP;
use indexmap::{IndexMap as Map, IndexSet as Set};
use serde::Serialize;
mod annotations;
mod check;
mod generate;
mod inline;
mod modules;
mod parse;
mod project;
mod source;
pub use project::{Lock, Project, Workspace};
mod testing;
mod types;
pub use check::*;
pub use parse::upgrade;
pub use source::{KEYWORDS, Origin, TOKEN_PATTERN, lex, parse_size, valid_path};
pub use testing::{TestCase, TestReport, run_tests};
pub use types::*;
pub type Id = usize;
pub type Result<T> = std::result::Result<T, Diagnostic>;
#[derive(Clone, Copy, Debug, Serialize, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub col: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct Diagnostic {
    pub at: Span,
    pub reason: String,
    pub file: Option<String>,
}
impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if let Some(path) = &self.file {
            write!(f, "{path} · ")?;
        }
        write!(
            f,
            "Line {}, column {} · {}",
            self.at.line, self.at.col, self.reason
        )
    }
}
impl std::error::Error for Diagnostic {}
impl Span {
    pub fn err(self, msg: impl Into<String>) -> Diagnostic {
        Diagnostic {
            at: self,
            reason: msg.into(),
            file: None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Default)]
pub struct Token {
    #[serde(flatten)]
    pub span: Span,
    pub kind: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub docs: String,
    #[serde(skip)]
    pub global: Option<String>,
    // Preserve physical source locations for diagnostics and the debugger.
    #[serde(skip)]
    pub continued: bool,
    // Module qualification can fold a path spanning several source lines.
    #[serde(skip)]
    pub end_line: Option<usize>,
}
impl Token {
    fn starts_line_after(&self, prev: &Token) -> bool {
        !self.continued && self.span.line != prev.end_line.unwrap_or(prev.span.line)
    }

    fn path(&self) -> &str {
        self.global.as_deref().unwrap_or(&self.text)
    }
}
#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub noinline: bool,
    #[serde(flatten)]
    pub span: Span,
    pub kind: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub docs: String,
    #[serde(skip)]
    pub global: Option<String>,
    #[serde(skip)]
    pub absolute: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    #[serde(skip)]
    pub open_owner: bool,
    pub children: Vec<Id>,
    pub declared: String,
    pub annotation: String,
    // A method's type parameters follow those bound by its impl.
    #[serde(skip)]
    pub(crate) impl_params: usize,
    pub type_params: Vec<String>,
    pub type_args: Vec<String>,
    pub value: String,
    pub field: Option<Span>,
    pub form: &'static str,
}
impl Node {
    fn x(&self) -> Id {
        self.children.first().copied().unwrap_or(0)
    }
    fn y(&self) -> Id {
        self.children.get(1).copied().unwrap_or(0)
    }
    fn z(&self) -> Id {
        self.children.get(2).copied().unwrap_or(0)
    }
    fn last(&self) -> Id {
        *self.children.last().unwrap()
    }
    fn num(&self) -> u32 {
        ember_asm::number(&self.text).unwrap_or(0)
    }
}
/// An IDE must resolve an alias in the package of the referencing file.
/// Files in the same package share one set of redirects.
#[derive(Default, Serialize)]
pub struct PackageAliases {
    pub files: Set<String>,
    pub redirects: Map<String, String>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Build {
    #[serde(skip)]
    target: Target,
    #[serde(skip)]
    pub io_base: Option<u32>,
    pub memory_bytes: u32,
    pub stack_bytes: u32,
    #[serde(skip)]
    pub(crate) library: bool,
    #[serde(skip)]
    tests: Option<Vec<String>>,
    #[serde(skip)]
    has_local_tests: bool,
    #[serde(skip)]
    resolver: project::Resolver,
    #[serde(skip)]
    pub(crate) repos: Map<String, Map<String, String>>,
    pub source: String,
    pub origins: Vec<Origin>,
    pub included: Set<String>,
    /// Repository-qualified key for a host to resolve before retrying compilation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
    pub tokens: Vec<Token>,
    /// Source names and import/export paths, before monomorphization.
    pub definitions: Map<String, Span>,
    // Bare value names can be shadowed by locals, even in generic bodies.
    #[serde(skip)]
    pub(crate) ambiguous_globs: Map<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub package_aliases: Vec<PackageAliases>,
    pub nodes: Vec<Node>,
    pub ast: Option<Id>,
    pub types: Types,
    pub analysis: Option<Analysis>,
    pub assembly: Option<String>,
    pub lines: Vec<Id>,
    pub faults: Map<u32, String>,
    pub dynamic_panics: Set<u32>,
    pub program: Option<Program>,
    /// First diagnostic, retained for single-error clients.
    pub error: Option<Diagnostic>,
    pub diagnostics: Vec<Diagnostic>,
}

const MAX_ERRORS: usize = 32;

impl Build {
    /// At a dynamic panic HALT the message is a Char slice in A:B.
    /// Read only bounded RAM, even for a forged or stale slice.
    pub fn fault_reason(&self, cpu: &ember_cpu::Cpu) -> Option<String> {
        let fallback = self.faults.get(&cpu.pc)?;
        if !self.dynamic_panics.contains(&cpu.pc) || cpu.b == 0 {
            return Some(fallback.clone());
        }
        let invalid = || format!("{fallback} (invalid message slice)");
        if cpu
            .a
            .checked_add(cpu.b)
            .is_none_or(|end| end > cpu.memory.top())
        {
            return Some(invalid());
        }
        let mut text = String::from("Panic: ");
        for i in 0..cpu.b.min(4096) {
            let Ok(byte) = cpu.memory.read_byte(cpu.a + i) else {
                return Some(invalid());
            };
            text.push(char::from(byte as u8));
        }
        if cpu.b > 4096 {
            text.push('…');
        }
        Some(text)
    }

    // A plain let is its own binding. A destructuring let has an initializer
    // followed by a tree of names and ignored positions.
    fn let_bindings(&self, id: Id) -> Vec<Id> {
        Self::bindings_in(&self.nodes, id)
    }
    fn bindings_in(nodes: &[Node], id: Id) -> Vec<Id> {
        let Some(&pattern) = nodes[id].children.get(1) else {
            return vec![id];
        };
        Self::pattern_names(nodes, pattern)
    }
    fn pattern_names(nodes: &[Node], pattern: Id) -> Vec<Id> {
        let mut names = vec![];
        let mut pending = vec![pattern];
        while let Some(p) = pending.pop() {
            let node = &nodes[p];
            if node.kind == "LetName" {
                names.push(p);
            } else {
                pending.extend(node.children.iter().rev().copied());
            }
        }
        names
    }

    fn full(&self) -> bool {
        self.diagnostics.len() >= MAX_ERRORS
    }
    // Errors propagate out of failed subtrees. Only report each once.
    fn report(&mut self, e: Diagnostic) {
        if !self.full()
            && !self
                .diagnostics
                .iter()
                .any(|d| d.at.start == e.at.start && d.file == e.file && d.reason == e.reason)
        {
            self.diagnostics.push(e);
        }
    }

    // Never send an incomplete result to a later compiler stage.
    fn checkpoint(&self) -> Result<()> {
        self.diagnostics.first().cloned().map_or(Ok(()), Err)
    }
}
/// Compile the virtual /main entry. The provider resolves absolute project
/// paths. On failure, error identifies the original file and successful
/// earlier stages remain available for editor inspection.
pub fn compile(source: &str, read: impl FnMut(&str) -> Option<String>) -> Build {
    compile_for(source, read, Target::default())
}

#[derive(Default, Clone, Copy)]
pub struct Target {
    pub memory: Option<u32>,
    pub stack: Option<u32>,
}
pub fn compile_for(
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
    target: Target,
) -> Build {
    build(source, read, None, false, target, None)
}
const PROBE: &str = "<value>";

/// Compile a single expression in the project's declaration environment.
/// Its result is a typed local in a separate entry frame, available at
/// Binding::from before that frame is torn down.
pub fn compile_value(
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
    expression: &str,
) -> Build {
    build(
        source,
        read,
        Some(expression),
        false,
        Target::default(),
        None,
    )
}

pub fn check_library(source: &str, read: impl FnMut(&str) -> Option<String>) -> Build {
    build(source, read, None, true, Target::default(), None)
}

/// Compile for an externally configured board, with a reserved MMIO aperture.
pub fn compile_board(source: &str, read: impl FnMut(&str) -> Option<String>, base: u32) -> Build {
    build(source, read, None, false, Target::default(), Some(base))
}

fn build(
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
    expression: Option<&str>,
    library: bool,
    target: Target,
    io_base: Option<u32>,
) -> Build {
    Project {
        manifest: None,
        library,
        target,
        io_base,
        ..Default::default()
    }
    .compile(source, read, expression)
}

fn build_mode(
    source: &str,
    mut read: impl FnMut(&str) -> Option<String>,
    expression: Option<&str>,
    project: &Project,
    options: Build,
) -> Build {
    let mut b = Build {
        source: source.into(),
        nodes: vec![Node::default()],
        resolver: project::Resolver::new(project),
        ..options
    };
    let result = (|| {
        if let Some(text) = project.manifest {
            b.repos
                .insert(String::new(), project::aliases(text, "", &b.resolver)?);
        }
        pipeline(&mut b, &mut read, expression)
    })();
    if let Err(e) = result {
        b.report(e);
    }
    let mut diagnostics = std::mem::take(&mut b.diagnostics);
    for e in &mut diagnostics {
        if expression.is_some() && e.file.is_none() {
            let lines = b.source.split('\n').count();
            if e.at.line > lines {
                e.file = Some(PROBE.into());
                e.at.line -= lines;
            }
        }
        if e.file.is_none() {
            b.translate(e)
        }
    }
    if project.manifest.is_some() || project.workspace.is_some() {
        for row in &mut b.origins {
            row.file = project::local_name(&row.file);
        }
        for d in &mut diagnostics {
            if let Some(file) = &mut d.file {
                *file = project::local_name(file);
            }
        }
        b.included = b.included.iter().map(|p| project::local_name(p)).collect();
    }
    b.error = diagnostics.first().cloned();
    b.diagnostics = diagnostics;
    b
}
fn pipeline(
    b: &mut Build,
    read: &mut impl FnMut(&str) -> Option<String>,
    expression: Option<&str>,
) -> Result<()> {
    source::expand(b, read)?;
    source::lex_with_origins(&b.source, &mut b.tokens, false, &b.origins)?;
    let mut modules = modules::resolve(b, read, expression)?;
    let root = parse::parse(b, None, expression, Some(&mut modules))?;
    b.ast = Some(root);
    // Source tokens retain their original order, even when the module pass
    // has reordered items and folded paths in the separate parser stream.
    let docs: Map<_, _> = b
        .tokens
        .iter()
        .filter(|t| !t.docs.is_empty())
        .map(|t| (t.span.start, &t.docs))
        .collect();
    for n in &mut b.nodes {
        if matches!(
            n.kind,
            "Function" | "Struct" | "Enum" | "TypeAlias" | "Static" | "Variant" | "Member"
        ) && let Some(text) = docs.get(&n.span.start)
        {
            n.docs.clone_from(text);
        }
    }
    let mut a = check::analyze(b, root)?;
    a.standalone = inline::validate(b, &a)?;
    b.analysis = Some(a);
    if let Some(tests) = &b.tests {
        if tests.is_empty() {
            return Ok(());
        }
        for name in tests {
            let node = &b.nodes[b.analysis.as_ref().unwrap().functions[name].node];
            if !matches!(node.declared.as_str(), "()" | "!") {
                return Err(node.span.err("A test must return ()"));
            }
        }
    } else if b.library {
        return Ok(());
    }
    let assembly = generate::generate(b, &modules)?;
    let result = ember_asm::assemble(&assembly);
    b.assembly = Some(assembly);
    b.program = Some(result.map_err(|msg| {
        let (line, reason) = msg.split_once(": ").unwrap_or(("", &msg));
        let id = line
            .strip_prefix("Line ")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|i| b.lines.get(i - 1))
            .copied()
            .unwrap_or(root);
        b.nodes[id].span.err(reason)
    })?);
    Ok(())
}
