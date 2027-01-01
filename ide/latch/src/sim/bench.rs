//! Discover testbenches by structure, not file or module naming conventions.
//! Test runs elaborate a transient, instrumented copy. The designer's RTL,
//! stimulus history and live model are never modified by a bench.
use super::*;
use tree_sitter::{Node, Parser};

#[derive(Clone, Debug)]
pub struct Bench {
    pub top: String,
    pub path: PathBuf,
    pub line: usize,
    pub targets: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Assertion {
    pub path: PathBuf,
    pub line: usize,
    pub passed: usize,
    pub failed: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    Pass,
    Fail,
    Incomplete,
    Error,
}

#[derive(Clone, Debug)]
pub struct TestResult {
    pub top: String,
    pub verdict: Verdict,
    pub log: String,
    pub passed: usize,
    pub failed: usize,
    pub untested: usize,
    pub assertions: Vec<Assertion>,
}

pub fn test(request: Request) -> TestResult {
    test_checked(request, None)
}

pub(crate) fn test_checked(mut request: Request, agent: Option<&AtomicBool>) -> TestResult {
    let mut result = TestResult {
        top: request.top.clone(),
        verdict: Verdict::Error,
        log: String::new(),
        passed: 0,
        failed: 0,
        untested: 0,
        assertions: vec![],
    };
    request.drives.clear();
    if let Err(message) = simulate(request, Some(&mut result), None, agent) {
        result.verdict = Verdict::Error;
        result.log = message;
    }
    result
}

struct Module {
    bench: Bench,
    candidate: bool,
}

fn parser() -> Parser {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_systemverilog::LANGUAGE.into())
        .expect("SystemVerilog grammar");
    parser
}

fn children(node: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    (0..node.named_child_count()).filter_map(move |i| node.named_child(i as u32))
}

// Iterative traversal handles deeply nested HDL without using the app stack.
fn visit<'a>(node: Node<'a>, mut f: impl FnMut(Node<'a>)) {
    let mut cursor = node.walk();
    loop {
        f(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

fn module_name<'a>(node: Node<'_>, text: &'a str) -> Option<&'a str> {
    let header = children(node)
        .find(|n| matches!(n.kind(), "module_ansi_header" | "module_nonansi_header"))?;
    let ident = children(header).find(|n| n.kind() == "simple_identifier")?;
    Some(&text[ident.byte_range()])
}

fn inspect(files: &[(PathBuf, String)]) -> Vec<Module> {
    let mut parser = parser();
    let mut modules = vec![];
    for (path, text) in files.iter().filter(|(p, _)| source(p)) {
        let Some(tree) = parser.parse(text, None) else {
            continue;
        };
        for node in children(tree.root_node()).filter(|n| n.kind() == "module_declaration") {
            let Some(name) = module_name(node, text) else {
                continue;
            };
            let mut targets = vec![];
            let mut has_ports = false;
            let mut stimulus = false;
            visit(node, |n| match n.kind() {
                "list_of_ports" | "list_of_port_declarations" => {
                    has_ports |=
                        children(n).any(|c| matches!(c.kind(), "port" | "ansi_port_declaration"))
                }
                "initial_construct"
                | "assert_property_statement"
                | "simple_immediate_assert_statement"
                | "final_construct" => stimulus = true,
                "module_instantiation" => {
                    if let Some(id) = children(n).find(|c| c.kind() == "simple_identifier") {
                        let child = &text[id.byte_range()];
                        if !targets.iter().any(|s| s == child) {
                            targets.push(child.to_owned());
                        }
                    }
                }
                _ => {}
            });
            let candidate = !has_ports && (stimulus || !targets.is_empty());
            modules.push(Module {
                candidate,
                bench: Bench {
                    top: name.into(),
                    path: path.clone(),
                    line: node.start_position().row + 1,
                    targets,
                },
            });
        }
    }
    modules
}

fn expand(modules: &[Module], targets: &mut Vec<String>) {
    let mut i = 0;
    while i < targets.len() {
        if let Some(child) = modules.iter().find(|m| m.bench.top == targets[i]) {
            for target in &child.bench.targets {
                if !targets.contains(target) {
                    targets.push(target.clone());
                }
            }
        }
        i += 1;
    }
}

pub fn benches(files: &[(PathBuf, String)]) -> Vec<Bench> {
    let modules = inspect(files);
    modules
        .iter()
        .filter(|m| m.candidate)
        .map(|m| {
            let mut bench = m.bench.clone();
            expand(&modules, &mut bench.targets);
            bench
        })
        .collect()
}

/// True for a direct failure task, also allowing a begin/end wrapper. Ignore
/// nested conditionals: an unreachable $fatal must never count as a check.
fn failure(node: Node<'_>, text: &str) -> bool {
    let mut todo = vec![node];
    while let Some(n) = todo.pop() {
        match n.kind() {
            "severity_system_task"
                if matches!(
                    &text[n.start_byte()..]
                        .split(|c: char| !c.is_alphabetic() && c != '$')
                        .next(),
                    Some("$fatal" | "$error")
                ) =>
            {
                return true;
            }
            "statement_or_null"
            | "statement"
            | "statement_item"
            | "subroutine_call_statement"
            | "seq_block" => todo.extend(children(n)),
            _ => {}
        }
    }
    false
}

fn instrument_check(
    node: Node<'_>,
    text: &str,
    id: usize,
    patches: &mut Vec<(usize, String)>,
) -> bool {
    // The grammar marks the valid "$fatal(1)" form as a recoverable
    // error. Match complete action blocks and let Verilator check syntax.
    let is_guard = node.kind() == "conditional_statement";
    let actions = if is_guard {
        node
    } else {
        let Some(action) = children(node).find(|n| n.kind() == "action_block") else {
            return false;
        };
        action
    };
    let blocks = children(actions)
        .filter(|n| matches!(n.kind(), "statement" | "statement_or_null"))
        .collect::<Vec<_>>();
    let (pass, fail) = if is_guard {
        if children(node)
            .filter(|n| n.kind() == "cond_predicate")
            .count()
            != 1
        {
            return false;
        }
        let Some(&first) = blocks.first() else {
            return false;
        };
        let other = blocks.get(1).copied();
        if failure(first, text) && !other.is_some_and(|n| failure(n, text)) {
            (other, Some(first))
        } else if other.is_some_and(|n| failure(n, text)) && !failure(first, text) {
            (Some(first), other)
        } else {
            return false;
        }
    } else {
        match blocks.as_slice() {
            [ok, bad] => (Some(*ok), Some(*bad)),
            [bad] if actions.child(0).is_some_and(|n| n.kind() == "else") => (None, Some(*bad)),
            [ok] => (Some(*ok), None),
            _ => return false,
        }
    };
    let record = |pass: bool| format!("latch_record_check({id}, {});", u8::from(pass));
    for (which, body) in [(true, pass), (false, fail)] {
        if let Some(n) = body {
            patches.push((n.start_byte(), format!("begin {} ", record(which))));
            patches.push((n.end_byte(), " end ".into()));
        }
    }
    if pass.is_none() && is_guard {
        patches.push((
            actions.end_byte(),
            format!(" else begin {} end ", record(true)),
        ));
    } else if pass.is_none() {
        patches.push((actions.start_byte(), format!("begin {} end ", record(true))));
    } else if fail.is_none() {
        patches.push((
            actions.end_byte(),
            format!(
                " else begin {} $error(\"Assertion failed\"); end ",
                record(false)
            ),
        ));
    }
    true
}

pub(super) fn prepare(
    files: &[PathBuf],
    dir: &Path,
    top: &str,
    mut result: Option<&mut TestResult>,
) -> Result<Vec<PathBuf>, String> {
    let sources = files
        .iter()
        .filter(|p| source(p))
        .map(|p| {
            fs::read_to_string(p)
                .map(|s| (p.clone(), s))
                .map_err(|e| format!("Cannot read RTL source {}: {e}", p.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let modules = inspect(&sources);
    let mut linked = vec![top.to_owned()];
    expand(&modules, &mut linked);
    let mut paths = files
        .iter()
        .filter(|p| !source(p))
        .cloned()
        .collect::<Vec<_>>();
    let mut parser = parser();
    for (i, (path, text)) in sources.iter().enumerate() {
        // Another independent bench may be incomplete while this one runs.
        let mut declared = modules.iter().filter(|m| m.bench.path == *path).peekable();
        if declared.peek().is_some()
            && declared.all(|m| m.candidate && !linked.contains(&m.bench.top))
            && !text.contains("package ")
            && !text.contains("interface ")
        {
            continue;
        }
        let Some(result) = result.as_deref_mut() else {
            paths.push(path.clone());
            continue;
        };
        let mut patches = vec![];
        let tree = parser
            .parse(text, None)
            .ok_or("Could not inspect testbench.")?;
        for node in children(tree.root_node()).filter(|n| n.kind() == "module_declaration") {
            let Some(name) = module_name(node, text) else {
                continue;
            };
            if !linked.iter().any(|target| target == name) {
                continue;
            }
            let before = patches.len();
            let mut until = 0;
            visit(node, |n| {
                if n.start_byte() < until
                    || !matches!(
                        n.kind(),
                        "simple_immediate_assert_statement"
                            | "assert_property_statement"
                            | "deferred_immediate_assert_statement"
                            | "conditional_statement"
                    )
                {
                    return;
                }
                if instrument_check(n, text, result.assertions.len(), &mut patches) {
                    result.assertions.push(Assertion {
                        path: path.clone(),
                        line: n.start_position().row + 1,
                        passed: 0,
                        failed: 0,
                    });
                    until = n.end_byte();
                }
            });
            if patches.len() > before {
                let header = children(node)
                    .filter(|n| {
                        matches!(
                            n.kind(),
                            "module_ansi_header"
                                | "module_nonansi_header"
                                | "timeunits_declaration"
                        )
                    })
                    .last()
                    .unwrap();
                patches.push((header.end_byte()," import \"DPI-C\" function void latch_record_check(input int id, input int pass); ".into()));
            }
        }
        if patches.is_empty() {
            paths.push(path.clone());
            continue;
        }
        // Keep the original lines, expression and scheduling intact. Only
        // action blocks are wrapped, so side effects execute exactly once.
        let quoted = path
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let mut patched = format!("{}line 1 \"{quoted}\" 0\n", char::from(96));
        patches.sort_by_key(|&(at, _)| at);
        let mut pos = 0;
        for (at, s) in patches {
            patched.push_str(&text[pos..at]);
            patched.push_str(&s);
            pos = at;
        }
        patched.push_str(&text[pos..]);
        let folder = dir.join(format!("unit{i}"));
        fs::create_dir(&folder).map_err(io_err)?;
        let dst = folder.join(path.file_name().unwrap());
        fs::write(&dst, patched).map_err(io_err)?;
        paths.push(dst);
    }
    Ok(paths)
}

pub(super) fn report(
    result: &mut TestResult,
    cwd: &Path,
    output: &str,
    log: &mut String,
) -> Result<(), String> {
    let status = fs::read_to_string(cwd.join("test-results.txt"))
        .map_err(|e| format!("Simulation did not produce readable test-results.txt: {e}"))?;
    let mut rows = status.lines();
    let end = rows.next().ok_or("Missing simulation status.")?;
    for row in rows {
        let values = row
            .split_whitespace()
            .filter_map(|n| n.parse::<usize>().ok())
            .collect::<Vec<_>>();
        let [id, passed, failed] = values.as_slice() else {
            return Err("Invalid check record.".into());
        };
        let check = result.assertions.get_mut(*id).ok_or("Unknown assertion.")?;
        check.passed = *passed;
        check.failed = *failed;
    }
    for check in &result.assertions {
        result.passed += check.passed;
        result.failed += check.failed;
        if check.passed + check.failed == 0 {
            result.untested += 1;
        }
        let name = check.path.display();
        let line = check.line;
        if check.failed > 0 {
            let _ = writeln!(
                log,
                "%Error: {name}:{line}: Assertion failed ({} failed, {} passed)",
                check.failed, check.passed
            );
        } else if check.passed > 0 {
            let _ = writeln!(
                log,
                "PASS · {name}:{line} ({} execution{})",
                check.passed,
                if check.passed == 1 { "" } else { "s" }
            );
        } else {
            let _ = writeln!(log, "Not reached · {name}:{line}");
        }
    }
    let marker = |words: &[&str]| {
        output.lines().any(|line| {
            let word = line
                .trim()
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap_or("");
            words.iter().any(|w| w.eq_ignore_ascii_case(word))
        })
    };
    let (verdict, note) =
        if end == "error" || result.failed > 0 || marker(&["FAIL", "FAILED", "FAILURE", "FATAL"]) {
            (Verdict::Fail, "Testbench reported a failure.")
        } else if end == "limit" {
            (
                Verdict::Incomplete,
                "Simulation reached its limit with events pending. Increase the cycle count.",
            )
        } else if result.untested > 0 {
            (Verdict::Incomplete, "Some checks did not execute.")
        } else if result.passed > 0 {
            (Verdict::Pass, "All executed checks passed.")
        } else if end == "finish" && marker(&["PASS", "PASSED"]) {
            (
                Verdict::Pass,
                "The bench explicitly reported PASS and finished. No assertion counters.",
            )
        } else {
            (
                Verdict::Incomplete,
                "No measured checks or explicit PASS followed by $finish.",
            )
        };
    result.verdict = verdict;
    let _ = writeln!(log, "{} · {verdict:?} · {note}", result.top);
    Ok(())
}
