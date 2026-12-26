//! Three-pass EmberASM assembler shared by native tools and WASM.
use ember_cpu::{EncodedInstruction, MEMORY_BYTES, STACK_BOTTOM, encode_instruction};
use indexmap::IndexMap;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;
type R<T> = Result<T, String>;
const MAX: i64 = MEMORY_BYTES as i64 - 1;
pub const OPS: [&str; 43] = [
    "",
    "NOP",
    "",
    "MOV",
    "ADD",
    "SUB",
    "",
    "",
    "CMP",
    "JMP",
    "JE",
    "JNE",
    "AND",
    "OR",
    "XOR",
    "JO",
    "",
    "",
    "PUSH",
    "POP",
    "CALL",
    "RET",
    "MUL",
    "DIV",
    "SHL",
    "SHR",
    "ROL",
    "ROR",
    "ENABLEINT",
    "DISABLEINT",
    "IRET",
    "HALT",
    "JLT",
    "JGT",
    "JLE",
    "JGE",
    "",
    "",
    "",
    "",
    "",
    "",
    "INT",
];
pub const REGS: [&str; 10] = ["A", "B", "C", "S", "PC", "SP", "D", "E", "F", "CAUSE"];
pub fn code(op: &str) -> Option<u32> {
    OPS.iter()
        .position(|x| !x.is_empty() && x.eq_ignore_ascii_case(op))
        .map(|i| i as u32)
}
pub fn branch(op: &str) -> bool {
    matches!(code(op), Some(9..=11 | 15 | 20 | 32..=35))
}
pub fn reg(s: &str) -> R<u32> {
    REGS.iter()
        .position(|x| x.eq_ignore_ascii_case(s))
        .map(|i| i as u32)
        .ok_or("expected a register (A through F, S, PC, SP or CAUSE)".into())
}
pub fn disassemble(w: u32) -> String {
    if EncodedInstruction::decode(w).is_err() {
        return "Invalid instruction".into();
    }
    let raw = w & 255;
    let c = match raw {
        38 | 39 => raw - 32,
        40 | 41 => raw - 4,
        _ => raw,
    };
    let width = if raw == c { "" } else { "byte " };
    let register = |shift: u32| {
        REGS.get(((w >> shift) & 15) as usize)
            .copied()
            .unwrap_or("")
    };
    let (d, s, v) = (register(8), register(12), w >> 12);
    if c == 36 {
        return format!("MOV {d}, {width}[{v}]");
    }
    if c == 37 {
        return format!("MOV {width}[{v}], {d}");
    }
    let offset = (w as i32) >> 16;
    let suffix = match offset {
        0 => String::new(),
        o if o < 0 => format!(" - {}", -o),
        o => format!(" + {o}"),
    };
    if c == 6 {
        return format!("MOV {d}, {width}[{s}{suffix}]");
    }
    if c == 7 {
        return format!("MOV {width}[{d}{suffix}], {s}");
    }
    let op = if c == 2 {
        "MOV"
    } else {
        OPS[(c & 127) as usize]
    };
    match c {
        1 | 21 | 28..=31 => op.into(),
        42 => format!("{op} {}", w >> 8),
        18 | 19 => format!("{op} {d}"),
        _ if branch(op) => format!("{op} {}", w >> 8),
        2 | 128.. => format!("{op} {d}, {v}"),
        _ => format!("{op} {d}, {s}"),
    }
}
#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Program {
    pub memory_bytes: u32,
    pub stack_bytes: u32,
    pub words: Vec<u32>,
    pub devices: Vec<Device>,
    pub stack_enabled: bool,
    pub symbols: IndexMap<String, u32>,
    pub addresses: Vec<Option<Range>>,
}
#[derive(Debug, Serialize, Copy, Clone)]
pub struct Range {
    pub start: u32,
    pub end: u32,
}
#[derive(Debug, Serialize)]
pub struct Device {
    pub name: String,
    pub kind: String,
    pub address: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handler: Option<u32>,
}
fn at<T>(i: usize, r: R<T>) -> R<T> {
    r.map_err(|e| format!("Line {}: {e}.", i + 1))
}
fn split(s: &str, sep: char) -> R<Vec<&str>> {
    let (mut parts, mut start, mut quote) = (vec![], 0, None);
    for (i, ch) in s.char_indices() {
        if let Some(q) = quote {
            if q == ch {
                quote = None
            }
        } else if matches!(ch, '\'' | '"') {
            quote = Some(ch)
        } else if ch == sep {
            parts.push(s[start..i].trim());
            if sep == ';' {
                return Ok(parts);
            }
            start = i + 1
        }
    }
    if quote.is_some() {
        return Err("unterminated literal".into());
    }
    parts.push(s[start..].trim());
    Ok(parts)
}
pub fn tokenize(s: &str) -> R<&str> {
    Ok(split(s, ';')?[0])
}
pub fn arguments(s: &str) -> R<Vec<String>> {
    if s.is_empty() {
        return Ok(vec![]);
    }
    split(s, ',')?
        .into_iter()
        .map(|a| {
            if a.is_empty() {
                Err("empty argument".into())
            } else {
                Ok(a.into())
            }
        })
        .collect()
}
fn literal(s: &str) -> R<Vec<u8>> {
    let q = s.as_bytes()[0] as char;
    let b = s
        .strip_prefix(q)
        .and_then(|v| v.strip_suffix(q))
        .filter(|v| !v.contains(q) && !v.is_empty() && v.is_ascii())
        .ok_or("invalid ASCII literal")?;
    let bytes = b.replace("\\0", "\0").replace("\\n", "\n").into_bytes();
    if q == '\'' && bytes.len() != 1 {
        return Err("character literal must contain exactly one ASCII character".into());
    }
    Ok(bytes)
}
fn ident(s: &str) -> bool {
    s.bytes()
        .enumerate()
        .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i != 0 && c.is_ascii_digit()))
        && !s.is_empty()
}
pub fn number(s: &str) -> R<u32> {
    let n = s.to_ascii_lowercase();
    if let Some(v) = n.strip_prefix("0x") {
        u32::from_str_radix(v, 16)
    } else if let Some(v) = n.strip_prefix("0b") {
        u32::from_str_radix(v, 2)
    } else {
        n.parse()
    }
    .map_err(|_| format!("invalid number {s}"))
}
#[derive(Default)]
struct Definitions {
    defs: IndexMap<String, (usize, String)>,
    cache: IndexMap<String, String>,
}
impl Definitions {
    fn expand(&mut self, s: &str, path: &mut Vec<String>) -> R<String> {
        static RE: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#""[^"]*"|'[^']*'|%[a-zA-Z_][a-zA-Z0-9_]*"#).unwrap());
        let (mut pos, mut out) = (0, String::new());
        for m in RE.find_iter(s) {
            if !m.as_str().starts_with('%') {
                continue;
            }
            let k = m.as_str()[1..].to_ascii_uppercase();
            if path.contains(&k) || path.len() >= 128 {
                return Err(format!(
                    "cyclic definition or excessive nesting involving %{k}"
                ));
            }
            if !self.cache.contains_key(&k) {
                let body = self
                    .defs
                    .get(&k)
                    .ok_or_else(|| format!("undefined symbol %{k}"))?
                    .1
                    .clone();
                path.push(k.clone());
                let value = self.expand(&body, path)?;
                path.pop();
                self.cache.insert(k.clone(), value);
            }
            out.push_str(&s[pos..m.start()]);
            out.push_str(&self.cache[&k]);
            pos = m.end();
            if out.len() > 1048576 {
                return Err("expanded line too large".into());
            }
        }
        out.push_str(&s[pos..]);
        Ok(out)
    }
}
#[derive(Default)]
struct Symbols {
    values: IndexMap<String, u32>,
    aliases: IndexMap<String, String>,
}
impl Symbols {
    fn define(&mut self, name: &str, value: Option<u32>, alias: &str) -> R<()> {
        if !ident(name) || reg(name).is_ok() {
            return Err(format!("invalid or reserved label {name}"));
        }
        let k = name.to_ascii_uppercase();
        if self.values.contains_key(&k) || self.aliases.contains_key(&k) {
            return Err(format!("duplicate label {name}"));
        }
        if let Some(v) = value {
            self.values.insert(k, v);
        } else {
            self.aliases.insert(k, alias.into());
        }
        Ok(())
    }
    fn eval(&mut self, s: &str, min: i64, max: i64, chars: bool) -> R<u32> {
        self.resolve(s, min, max, chars, &mut vec![])
    }
    fn resolve(
        &mut self,
        s: &str,
        min: i64,
        max: i64,
        chars: bool,
        path: &mut Vec<String>,
    ) -> R<u32> {
        static RE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*([+-]?)\s*('[^']*'|0[xX][0-9a-fA-F]+|0[bB][01]+|[0-9]+|[a-zA-Z_][a-zA-Z0-9_]*)").unwrap()
        });
        let mut rest = s;
        let mut value = 0i64;
        if s.is_empty() {
            return Err("empty expression".into());
        }
        while !rest.is_empty() {
            let m = RE
                .captures(rest)
                .filter(|m| rest.len() == s.len() || !m[1].is_empty())
                .ok_or_else(|| format!("invalid expression {s}"))?;
            let token = &m[2];
            let n = if ident(token) {
                let key = token.to_ascii_uppercase();
                if let Some(&v) = self.values.get(&key) {
                    v
                } else {
                    if path.contains(&key) || path.len() >= 128 {
                        return Err(format!("cyclic device address involving {key}"));
                    }
                    let expr = self
                        .aliases
                        .get(&key)
                        .ok_or_else(|| format!("unknown label {token}"))?
                        .clone();
                    path.push(key.clone());
                    let v = self.resolve(&expr, 0, MAX, false, path)?;
                    path.pop();
                    self.values.insert(key, v);
                    v
                }
            } else if chars && token.starts_with('\'') {
                literal(token)?[0] as u32
            } else {
                number(token)?
            };
            value += if &m[1] == "-" { -(n as i64) } else { n as i64 };
            rest = &rest[m[0].len()..];
        }
        if !(min..=max).contains(&value) {
            return Err(format!("value must be between {min} and {max}"));
        }
        Ok(value as u32)
    }
    fn instruction(&mut self, op: &str, args: &[String], max: i64) -> R<u32> {
        let mut c = code(op).ok_or_else(|| format!("unknown instruction {op}"))?;
        let (mut d, mut v, mut off) = (0, 0, 0);
        match c {
            1 | 21 | 28..=31 => {
                if !args.is_empty() {
                    return Err(format!("{op} takes no operands"));
                }
            }
            42 => {
                if args.len() != 1 {
                    return Err("INT expects one vector number (0 to 255)".into());
                }
                v = self.eval(&args[0], 0, 255, false)?;
            }
            18 | 19 => {
                if args.len() != 1 {
                    return Err(format!(
                        "{op} expects one register. Use @asm:{} for multiple registers",
                        op.to_ascii_lowercase()
                    ));
                }
                d = reg(&args[0])?
            }
            _ if branch(op) => {
                if args.len() != 1 {
                    return Err(format!("{op} expects one address"));
                }
                v = self.eval(&args[0], 0, max, true)?;
                if v % 4 != 0 {
                    return Err("branch target must be four-byte aligned".into());
                }
            }
            _ => {
                let [a, b] = args else {
                    return Err(format!("{op} expects two comma-separated operands"));
                };
                let mut byte = false;
                fn strip<'a>(s: &'a str, byte: &mut bool) -> &'a str {
                    if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("byte"))
                        && s[4..].trim_start().starts_with('[')
                    {
                        *byte = true;
                        s[4..].trim_start()
                    } else {
                        s
                    }
                }
                let (a, b) = (strip(a, &mut byte), strip(b, &mut byte));
                if c == 3 && (a.starts_with('[') || b.starts_with('[')) {
                    let store = a.starts_with('[');
                    let (mem, data) = if store { (a, reg(b)?) } else { (b, reg(a)?) };
                    let addr = mem
                        .strip_prefix('[')
                        .and_then(|s| s.strip_suffix(']'))
                        .ok_or("expected a bracketed address")?
                        .trim();
                    let idx = addr.find(['+', '-']).unwrap_or(addr.len());
                    if let Ok(base) = reg(addr[..idx].trim()) {
                        c = 6 + store as u32 + 32 * byte as u32;
                        (d, v) = if store { (base, data) } else { (data, base) };
                        if idx < addr.len() {
                            off = self.eval(&addr[idx..], -32768, 32767, true)? as i32
                        }
                    } else {
                        c = 36 + store as u32 + 4 * byte as u32;
                        d = data;
                        v = self.eval(addr, 0, max, true)?
                    }
                } else {
                    d = reg(a)?;
                    v = if let Ok(r) = reg(b) {
                        r
                    } else {
                        c = if c == 3 { 2 } else { c | 128 };
                        self.eval(b, 0, 0xfffff, true)?
                    }
                }
            }
        }
        let w = encode_instruction(c, d, v, off);
        if w == 0 {
            if d == ember_cpu::Register::CAUSE as u32 {
                return Err("CAUSE is read-only".into());
            }
            return Err(format!("invalid operands for {op}"));
        }
        Ok(w)
    }
}
struct Statement {
    line: usize,
    addr: usize,
    op: String,
    args: Vec<String>,
    width: usize,
}
pub fn assemble(source: &str) -> R<Program> {
    let mut p = Program {
        memory_bytes: MEMORY_BYTES as u32,
        stack_bytes: MEMORY_BYTES as u32 - STACK_BOTTOM,
        stack_enabled: true,
        ..Default::default()
    };
    let mut configured = false;
    let mut labels = Symbols::default();
    let mut defs = Definitions::default();
    let mut decls = vec![];
    let mut stmts = vec![];
    let mut occupied = vec![0usize; MEMORY_BYTES];
    let mut cursor = 0usize;
    let mut started = false;
    for (i, raw) in source.split('\n').enumerate() {
        p.addresses.push(None);
        at(
            i,
            (|| {
                let original = tokenize(raw)?;
                if original
                    .split_whitespace()
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("@pp:define"))
                {
                    let (name, body) = original[10..]
                        .split_once(',')
                        .ok_or("expected @pp:define name, replacement")?;
                    let key = name.trim().to_ascii_uppercase();
                    if !ident(&key) || body.trim().is_empty() {
                        return Err("invalid definition".into());
                    }
                    if defs
                        .defs
                        .insert(key.clone(), (i, body.trim().to_string()))
                        .is_some()
                    {
                        return Err(format!("duplicate definition {key}"));
                    }
                    return Ok(());
                }
                let expanded = defs.expand(original, &mut vec![])?;
                let mut line = expanded.trim();
                let limit = if p.stack_enabled {
                    p.memory_bytes - p.stack_bytes
                } else {
                    p.memory_bytes
                } as usize;
                if let Some((name, rest)) = line.split_once(':').filter(|(name, _)| ident(name)) {
                    started = true;
                    if cursor >= limit {
                        return Err("label is outside available memory".into());
                    }
                    labels.define(name, Some(cursor as u32), "")?;
                    line = rest.trim();
                }
                if line.is_empty() {
                    return Ok(());
                }
                let (head, tail) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                let op = head.to_ascii_uppercase();
                let mut args = arguments(tail.trim())?;
                if matches!(
                    op.as_str(),
                    "@IO:LAMP" | "@IO:SWITCH" | "@IO:TEXTIN" | "@IO:TEXTOUT"
                ) {
                    if started {
                        return Err("I/O declarations must appear before code, labels and assembler directives".into());
                    }
                    let kind = op[4..].to_ascii_lowercase();
                    if !match kind.as_str() {
                        "lamp" => args.len() == 2,
                        "textout" => args.len() == 3,
                        _ => matches!(args.len(), 2 | 3),
                    } {
                        return Err("invalid I/O declaration arguments".into());
                    }
                    labels.define(&args[0], None, &args[1])?;
                    decls.push((i, kind, args));
                    return Ok(());
                }
                if op == "@CONF:MEMORY" {
                    if configured || started || !decls.is_empty() || args.len() != 2 {
                        return Err(
                            "use @conf:memory bytes, stackBytes once before devices and code"
                                .into(),
                        );
                    }
                    p.memory_bytes = number(&args[0])?;
                    p.stack_bytes = number(&args[1])?;
                    if ember_cpu::Cpu::configured(p.memory_bytes, p.stack_bytes).is_none() {
                        return Err("invalid memory or stack size (aligned bytes, maximum 1 MiB, stack >= 8 and smaller than memory)".into());
                    }
                    configured = true;
                    return Ok(());
                }
                if matches!(op.as_str(), "@ASM:STACK" | "@CONF:STACK") {
                    return Err(format!(
                        "remove {head}, the stack is enabled by default. Use @conf:noStack to disable it"
                    ));
                }
                if op == "@CONF:NOSTACK" {
                    if started || !p.stack_enabled || !args.is_empty() {
                        return Err(
                            "use @conf:noStack once before code, labels or data, without arguments"
                                .into(),
                        );
                    }
                    p.stack_enabled = false;
                    return Ok(());
                }
                started = true;
                if line.starts_with('#') || op == "@ASM:ADDRESS" {
                    let expr = if let Some(expr) = line.strip_prefix('#') {
                        if expr.starts_with(char::is_whitespace) {
                            return Err("expected an address immediately after #".into());
                        }
                        expr
                    } else if args.len() == 1 {
                        &args[0]
                    } else {
                        return Err("expected one address".into());
                    };
                    let target = labels.eval(expr, 0, p.memory_bytes as i64 - 1, false)? as usize;
                    if target < cursor {
                        return Err(
                            "address directive cannot move backwards or overlap previous words"
                                .into(),
                        );
                    }
                    cursor = target;
                    return Ok(());
                }
                let width = if op == "@ASM:BYTE" { 1 } else { 4 };
                if width == 4 && !cursor.is_multiple_of(4) {
                    return Err("word or instruction is not four-byte aligned".into());
                }
                let count = match op.as_str() {
                    "@ASM:PUSH" | "@ASM:POP" => args.len(),
                    "@ASM:BYTE" | "@ASM:DATA" => {
                        let mut values = vec![];
                        for arg in args {
                            if arg.starts_with('"') {
                                values.extend(literal(&arg)?.into_iter().map(|b| b.to_string()))
                            } else {
                                values.push(arg)
                            }
                        }
                        args = values;
                        args.len()
                    }
                    _ if op.starts_with('@') => return Err(format!("unknown directive {op}")),
                    _ => 1,
                };
                if count == 0 {
                    return Err(format!("{op} expects at least one argument"));
                }
                let after = cursor + width * count;
                if after > limit {
                    return Err("program exceeds available memory or overlaps the stack".into());
                }
                occupied[cursor..after].fill(i + 1);
                p.addresses[i] = Some(Range {
                    start: cursor as u32,
                    end: (after - width) as u32,
                });
                stmts.push(Statement {
                    line: i,
                    addr: cursor,
                    op,
                    args,
                    width,
                });
                cursor = after;
                Ok(())
            })(),
        )?;
    }
    for (k, (line, _)) in defs.defs.clone() {
        at(line, defs.expand(&format!("%{k}"), &mut vec![]))?;
    }
    for (line, kind, args) in &decls {
        p.devices.push(at(
            *line,
            (|| {
                let address = labels.eval(&args[0], 0, MAX, true)?;
                let mut width = None;
                let mut handler = None;
                if let Some(extra) = args.get(2) {
                    if kind == "textout" {
                        width = Some(labels.eval(extra, 0, MAX + 1, true)?)
                    } else {
                        if !p.stack_enabled {
                            return Err(
                                "interrupt handlers require a stack. Remove @conf:noStack".into()
                            );
                        }
                        handler = Some(labels.eval(extra, 0, MAX, true)?);
                    }
                }
                let n = width.unwrap_or(1);
                if n == 0 || address + n > p.memory_bytes {
                    return Err("device range outside memory".into());
                }
                for cell in address..address + n {
                    if p.stack_enabled && cell >= p.memory_bytes - p.stack_bytes {
                        return Err(format!("device address {cell} overlaps the stack"));
                    }
                    let v = &mut occupied[cell as usize];
                    if *v == usize::MAX {
                        return Err(format!("duplicate device address {cell}"));
                    }
                    if *v != 0 {
                        return Err(format!(
                            "device address {cell} overlaps code or data on line {v}"
                        ));
                    }
                    *v = usize::MAX;
                }
                Ok(Device {
                    name: args[0].clone(),
                    kind: kind.clone(),
                    address,
                    width,
                    handler,
                })
            })(),
        )?);
    }
    for (d, (line, _, _)) in p.devices.iter().zip(decls) {
        if let Some(h) = d.handler {
            let a = h as usize;
            if !a.is_multiple_of(4) || a >= cursor || occupied[a..a + 4].contains(&usize::MAX) {
                return at(line,Err("interrupt handler must be four-byte aligned and in loaded memory outside I/O".into()));
            }
        }
    }
    for Statement {
        line,
        addr,
        op,
        args,
        width,
    } in stmts
    {
        at(
            line,
            (|| {
                if p.words.len() < addr / 4 {
                    p.words.resize(addr / 4, 0)
                }
                match op.as_str() {
                    "@ASM:DATA" | "@ASM:BYTE" => {
                        for (i, item) in args.iter().enumerate() {
                            let v = labels.eval(
                                item,
                                0,
                                if width == 1 { 255 } else { u32::MAX as i64 },
                                true,
                            )?;
                            if width == 4 {
                                p.words.push(v)
                            } else {
                                let a = addr + i;
                                if p.words.len() == a / 4 {
                                    p.words.push(0)
                                }
                                p.words[a / 4] |= v << ((a % 4) * 8)
                            }
                        }
                    }
                    "@ASM:PUSH" | "@ASM:POP" => {
                        for arg in args {
                            p.words.push(labels.instruction(
                                &op[5..],
                                &[arg],
                                p.memory_bytes as i64 - 1,
                            )?)
                        }
                    }
                    _ => p
                        .words
                        .push(labels.instruction(&op, &args, p.memory_bytes as i64 - 1)?),
                }
                Ok(())
            })(),
        )?;
    }
    p.symbols = labels.values;
    Ok(p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_stack_and_opt_out() {
        let src = "@io:switch key, 100, handler\nhandler: iret";
        assert!(assemble(src).unwrap().stack_enabled);
        assert!(
            assemble(&format!("@conf:noStack\n{src}"))
                .unwrap_err()
                .contains("require a stack")
        );
        let p = assemble("@conf:noStack\nstart: halt").unwrap();
        assert!(!p.stack_enabled);
        assert_eq!(p.words, [31]);
        assert_eq!(p.symbols["START"], 0);
    }

    #[test]
    fn round_trip() {
        let p = assemble(
            "@pp:define pair, a, b\n@asm:push %pair\nmov byte [f - 7], c\njmp end\nend: halt",
        )
        .unwrap();
        for word in p.words {
            assert_eq!(assemble(&disassemble(word)).unwrap().words, [word]);
        }
    }
}
