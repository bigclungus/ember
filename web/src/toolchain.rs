//! Synchronous requests. JS copies input after reserve and copies the response
//! before the next call. No host-supplied pointers are dereferenced.
use serde::Serialize;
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

fn handle(op: u32, arg: u32, source: &str) -> serde_json::Result<Vec<u8>> {
    match op {
        0 => json(serde_json::json!({
            "ops": ember_asm::OPS.as_slice(), "registers": ember_asm::REGS,
            "memory": ember_cpu::MEMORY_BYTES, "stack": ember_cpu::STACK_BOTTOM,
            "keywords": ember_compiler::KEYWORDS, "pattern": ember_compiler::TOKEN_PATTERN
        })),
        1 => json(ember_asm::assemble(source)),
        2 => json(ember_asm::disassemble(arg)),
        3 => {
            let (entry, files): (String, BTreeMap<String, String>) = serde_json::from_str(source)?;
            if arg == 1 {
                return json(ember_compiler::check_library(&entry, |path| {
                    files.get(path).cloned()
                }));
            }
            if arg>1 { return json(ember_compiler::compile_board(&entry,|path|files.get(path).cloned(),arg)); }
            json(ember_compiler::compile(&entry, |path| {
                files.get(path).cloned()
            }))
        }
        4 => {
            let mut tokens = Vec::new();
            let error = ember_compiler::lex(source, &mut tokens, arg != 0).err();
            json((tokens, error))
        }
        5 => json(ember_compiler::upgrade(source)),
        6 => json(ember_compiler::valid_path(source)),
        7 => {
            let (entry, files, expr): (String, BTreeMap<String, String>, String) =
                serde_json::from_str(source)?;
            json(ember_compiler::compile_value(
                &entry,
                |path| files.get(path).cloned(),
                &expr,
            ))
        }
        8 => {
            let (entry, files): (String, BTreeMap<String, String>) = serde_json::from_str(source)?;
            json(ember_compiler::run_tests(&entry, |path| files.get(path).cloned(), arg == 1, Default::default()))
        }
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
