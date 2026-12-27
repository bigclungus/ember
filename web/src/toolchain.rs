//! Synchronous requests. JS copies input after reserve and copies the response
//! before the next call. No host-supplied pointers are dereferenced.
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap};

thread_local! {
    static INPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn request_input(len: usize) -> *mut u8 {
    INPUT.with_borrow_mut(|input| {
        input.resize(len, 0);
        input.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn response_size() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

fn json(value: impl Serialize) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec(&value)
}

#[derive(Deserialize, Default)]
struct Context {
    workspace: Option<String>,
    member: Option<String>,
    #[serde(default)]
    commits: BTreeMap<String, String>,
}

// The final fields are optional for standalone requests.
#[derive(Deserialize)]
struct Input(
    String,
    BTreeMap<String, String>,
    #[serde(default)] Option<String>,
    #[serde(default)] Context,
);

fn handle(op: u32, arg: u32, source: &str) -> serde_json::Result<Vec<u8>> {
    match op {
        0 => json(serde_json::json!({
            "ops": ember_asm::OPS.as_slice(), "registers": ember_asm::REGS,
            "memory": ember_cpu::MEMORY_BYTES, "stack": ember_cpu::STACK_BOTTOM,
            "keywords": ember_compiler::KEYWORDS, "pattern": ember_compiler::TOKEN_PATTERN
        })),
        1 => json(ember_asm::assemble(source)),
        2 => json(ember_asm::disassemble(arg)),
        3 | 7 | 8 => {
            let Input(entry, files, expr, context) = serde_json::from_str(source)?;
            let workspace = match context
                .workspace
                .as_deref()
                .map(ember_compiler::Workspace::parse)
                .transpose()
            {
                Ok(ws) => ws.filter(|w| context.member.is_some_and(|dir| w.members.contains(&dir))),
                Err(e) => {
                    if op == 8 {
                        return json(ember_compiler::TestReport {
                            diagnostics: vec![e],
                            ..Default::default()
                        });
                    }
                    let mut b = ember_compiler::Build::default();
                    b.error = Some(e.clone());
                    b.diagnostics.push(e);
                    return json(b);
                }
            };
            let mut pins = ember_compiler::Lock::default();
            pins.commits = context.commits;
            let project = ember_compiler::Project {
                manifest: files.get("/ember.toml").map(String::as_str),
                workspace: workspace.as_ref(),
                pins: Some(&pins),
                library: arg == 1,
                io_base: (arg > 1).then_some(arg),
                ..Default::default()
            };
            let read = |path: &str| files.get(path).cloned();
            if op == 8 {
                json(project.tests(&entry, read))
            } else {
                json(project.compile(&entry, read, expr.as_deref()))
            }
        }
        4 => {
            let mut tokens = Vec::new();
            let error = ember_compiler::lex(source, &mut tokens, arg != 0).err();
            json((tokens, error))
        }
        5 => json(ember_compiler::upgrade(source)),
        6 => json(ember_compiler::valid_path(source)),
        9 => json(toml::from_str::<serde_json::Value>(source).map_err(|e| e.to_string())),
        10 => json(
            toml::to_string(&serde_json::from_str::<serde_json::Value>(source)?)
                .map_err(|e| e.to_string()),
        ),
        11 => json(ember_compiler::Lock::parse(source)),
        12 => json(ember_compiler::Workspace::parse(source).map(|ws| ws.members)),
        _ => json(()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn request(op: u32, arg: u32) -> *const u8 {
    INPUT.with_borrow(|input| {
        OUTPUT.with_borrow_mut(|out| {
            *out = std::str::from_utf8(input)
                .ok()
                .and_then(|s| handle(op, arg, s).ok())
                .unwrap_or_default();
            out.as_ptr()
        })
    })
}
