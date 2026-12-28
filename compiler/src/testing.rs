//! Compile local tests together, then call each one on a clean copy of the image.
use super::*;
use ember_cpu::{Call, Cpu, EncodedInstruction, Instruction};

const STEP_LIMIT: usize = 1_000_000;

pub(crate) fn declaration(ts: &[Token], at: Span) -> Result<(&str, usize)> {
    let bad = || at.err("Expected @test fn name() { ... }");
    let text = |i: usize| ts.get(i).map(|t| t.text.as_str());
    if text(0) != Some("fn")
        || !ts.get(1).is_some_and(|t| t.kind == "identifier")
        || text(2) != Some("(")
        || text(3) != Some(")")
    {
        return Err(bad());
    }
    let start = if text(4) == Some(":") && text(5) == Some("(") && text(6) == Some(")") {
        7
    } else {
        4
    };
    if text(start) != Some("{") {
        return Err(bad());
    }
    let mut depth = 0;
    for (i, t) in ts.iter().enumerate().skip(start) {
        if t.kind == "assembly" {
            continue;
        }
        match t.text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return Ok((&ts[1].text, i + 1));
                }
            }
            _ => {}
        }
    }
    Err(ts[start].span.err("Unclosed test function"))
}

#[derive(Debug, Serialize)]
pub struct TestCase {
    pub name: String,
    pub location: Diagnostic,
    pub failure: Option<Diagnostic>,
}
#[derive(Default, Debug, Serialize)]
pub struct TestReport {
    pub cases: Vec<TestCase>,
    pub diagnostics: Vec<Diagnostic>,
    pub missing: Option<String>,
}

pub fn run_tests(
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
    library: bool,
    target: Target,
) -> TestReport {
    Project {
        library,
        target,
        ..Default::default()
    }
    .tests(source, read)
}

pub(super) fn project_tests(
    project: &Project,
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
) -> TestReport {
    let b = compile_tests(project, source, read);
    let Some(program) = &b.program else {
        return TestReport {
            diagnostics: b.diagnostics,
            missing: b.missing,
            ..Default::default()
        };
    };
    let mut image = Cpu::configured(program.memory_bytes, program.stack_bytes).unwrap();
    image.enable_stack();
    for (i, &word) in program.words.iter().enumerate() {
        image.memory.write(i as u32 * 4, word).unwrap();
    }
    let mut report = TestReport::default();
    for name in b.tests.as_ref().unwrap() {
        let function = &b.analysis.as_ref().unwrap().functions[name];
        let mut location = b.nodes[function.node].span.err(name);
        b.translate(&mut location);
        let failure = execute(&image, program, &b, function.entry)
            .err()
            .map(|(pc, reason)| {
                let id = program
                    .addresses
                    .iter()
                    .position(|a| a.is_some_and(|r| r.start <= pc && pc <= r.end))
                    .and_then(|i| b.lines.get(i).copied())
                    .unwrap_or(function.node);
                let mut d = b.nodes[id].span.err(reason);
                b.translate(&mut d);
                d
            });
        report.cases.push(TestCase {
            name: name.clone(),
            location,
            failure,
        });
    }
    report
}

fn execute(
    image: &Cpu,
    program: &Program,
    b: &Build,
    target: u32,
) -> std::result::Result<(), (u32, String)> {
    // The normal entry sequence is CALL followed by HALT. Substitute only
    // the CALL target, leaving all function and source addresses intact.
    let mut cpu = Call { target }
        .execute(image)
        .map_err(|e| (target, format!("{e:?}")))?;
    for _ in 0..STEP_LIMIT {
        let pc = cpu.pc;
        if pc == 4 && cpu.sp == image.sp {
            return Ok(());
        }
        if pc as usize >= program.words.len() * 4 {
            return Err((pc, "Execution left the test image".into()));
        }
        let word = cpu
            .memory
            .read(pc)
            .map_err(|_| (pc, "Invalid instruction address".into()))?;
        let instruction =
            EncodedInstruction::decode(word).map_err(|_| (pc, "Invalid instruction".into()))?;
        if matches!(instruction, EncodedInstruction::Halt) {
            return Err((
                pc,
                b.fault_reason(&cpu)
                    .unwrap_or_else(|| "CPU halted before the test returned".into()),
            ));
        }
        cpu = instruction
            .execute(&cpu)
            .map_err(|e| (pc, format!("{e:?}")))?;
        if cpu.parked {
            return Err((
                pc,
                "WFI cannot wake without board devices in a unit test".into(),
            ));
        }
    }
    Err((cpu.pc, format!("Test exceeded {STEP_LIMIT} instructions")))
}

pub(super) fn compile_tests(
    project: &Project,
    source: &str,
    read: impl FnMut(&str) -> Option<String>,
) -> Build {
    build_mode(
        source,
        read,
        None,
        project,
        Build {
            library: project.library,
            target: project.target,
            tests: Some(vec![]),
            ..Default::default()
        },
    )
}
