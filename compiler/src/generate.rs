use super::*;
use ember_asm::{arguments, branch, code, reg, tokenize};
use regex::Regex;
use std::sync::LazyLock;
type AssemblyBody = (Vec<(Id, String)>, Set<String>);
struct Generator<'a> {
    b: &'a mut Build,
    a: &'a mut Analysis,
    pc: u32,
    serial: usize,
    depth: i32,
    exit: String,
    loops: Vec<(String, String, i32, usize)>,
    deferred: Vec<Id>,
    output: Vec<String>,
    ports: Map<String, String>,
    div: bool,
    indirect: bool,
    variables: Vec<Id>,
}
macro_rules! emit{($s:expr,$i:expr,$($row:expr),+ $(,)?)=>{{$( $s.emit($i,$row); )+}}}
pub fn generate(b: &mut Build) -> Result<String> {
    let mut a = b.analysis.take().unwrap();
    let mut g = Generator {
        b,
        a: &mut a,
        pc: 0,
        serial: 0,
        depth: 0,
        exit: String::new(),
        loops: vec![],
        deferred: vec![],
        output: vec![],
        ports: Map::new(),
        div: false,
        indirect: false,
        variables: vec![],
    };
    let r = g.program().map(|_| g.output.join("\n"));
    b.analysis = Some(a);
    r
}
impl Generator<'_> {
    fn label(&mut self) -> String {
        let s = format!("__L{}", self.serial);
        self.serial += 1;
        s
    }
    fn ty(&self, id: Id) -> Ty {
        self.a
            .types
            .get(&id)
            .map(|t| self.b.types[t].clone())
            .unwrap_or_default()
    }
    fn emit(&mut self, id: Id, row: impl AsRef<str>) {
        let row = row.as_ref();
        // Comments have source rows but occupy no bytes in the program.
        let instruction = !row.starts_with(['@', ';']) && !row.ends_with(':');
        if instruction {
            self.pc += 4;
        }
        self.output.push(if instruction {
            format!("  {row}")
        } else {
            row.into()
        });
        self.b.lines.push(id);
    }
    fn named(&self, id: Id) -> String {
        let name = &self.b.nodes[id].text;
        if let Some(f) = self
            .a
            .functions
            .get(self.a.targets.get(&id).unwrap_or(name))
        {
            return f.label.clone();
        }
        self.ports
            .get(name)
            .cloned()
            .unwrap_or_else(|| format!("__{name}"))
    }
    fn function_header(&mut self, id: Id) {
        let node = &self.b.nodes[id];
        let (body, params) = node.children.split_last().unwrap();
        let kind = if self.b.nodes[*body].kind == "AsmBody" {
            "asm fn"
        } else {
            "fn"
        };
        let args = params
            .iter()
            .map(|&param| {
                let p = &self.b.nodes[param];
                format!("{}: {}", p.text, p.declared)
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.emit(
            id,
            format!("; === {kind} {}({args}): {} ===", node.text, node.declared),
        );
    }
    fn program(&mut self) -> Result<()> {
        let mut wrappers = Map::new();
        for name in self.a.ports.keys().cloned().collect::<Vec<_>>() {
            let p = &self.a.ports[&name];
            let (node, addr, width, handler) = (p.node, p.address, p.width, p.handler.clone());
            let upper = name.to_ascii_uppercase();
            let symbol = if name.contains("::") {
                format!("__port_{node}")
            } else if reg(&name).is_ok() || upper.starts_with("FN_") || name.starts_with("__") {
                format!("__io_{name}")
            } else {
                name.clone()
            };
            let kind = self.b.nodes[node].annotation.clone();
            let extra = if let Some(h) = handler {
                format!(", {}", wrappers.entry(h).or_insert_with(|| self.label()))
            } else if kind == "textout" {
                format!(", {width}")
            } else {
                String::new()
            };
            self.emit(node, format!("@io:{kind} {symbol}, {addr}{extra}"));
            self.ports.insert(name, symbol);
        }
        let entry = self.a.entry_name();
        let main = self.a.functions[entry].node;
        self.emit(main, "@conf:stack");
        if !wrappers.is_empty() {
            self.emit(main, "enableint")
        }
        emit!(
            self,
            main,
            format!("call {}", self.a.functions[entry].label),
            "halt"
        );
        for (target, label) in wrappers {
            let id = self.a.functions[&target].node;
            emit!(
                self,
                id,
                format!("; === interrupt wrapper for {target} ==="),
                format!("{label}:"),
                "push a",
                "push b",
                "push c",
                format!("call {}", self.a.functions[&target].label),
                "pop c",
                "pop b",
                "pop a",
                "iret",
                format!("; end interrupt wrapper for {target}")
            );
        }
        for name in self.a.functions.keys().cloned().collect::<Vec<_>>() {
            let f = self.a.functions[&name].clone();
            let id = f.node;
            let body = self.b.nodes[id].last();
            self.variables = f.variables;
            self.exit = self.label();
            self.a.functions[&name].entry = self.pc;
            self.function_header(id);
            self.emit(id, format!("{}:", f.label));
            if self.b.nodes[body].kind == "AsmBody" {
                let (rows, _) = self.embedded(body, true, self.b.nodes[id].declared == "!")?;
                for (at, line) in rows {
                    self.emit(at, line)
                }
                let f = &mut self.a.functions[&name];
                f.frame = self.pc;
                f.exit = self.pc;
                f.end = self.pc;
                self.emit(id, format!("; end fn {name}"));
                continue;
            }
            emit!(self, id, "push f", "mov f, sp");
            self.a.functions[&name].frame = self.pc;
            let mut word = 0;
            for v in self.variables.clone() {
                if self.b.nodes[v].kind != "Parameter" {
                    continue;
                }
                let size = self.ty(v).size;
                for j in (0..size).rev() {
                    let i = word + j;
                    if i < 3 {
                        self.emit(id, ["push a", "push b", "push c"][i as usize])
                    } else {
                        emit!(
                            self,
                            id,
                            "push d",
                            "push d",
                            format!("mov d, [f + {}]", (i - 1) * 4),
                            "mov [sp + 4], d",
                            "pop d"
                        )
                    }
                }
                word += size;
                self.a.variables[&v].from = self.pc;
            }
            self.reserve(id, f.slots - word);
            self.visit(body)?;
            self.emit(id, format!("{}:", self.exit));
            let ret = self.b.types[&self.b.nodes[id].declared].clone();
            if ret.agg() {
                self.emit(id, "mov c, e");
                self.store(id, &ret);
                self.emit(id, "mov a, e")
            }
            emit!(self, id, "mov sp, f", "pop f");
            self.a.functions[&name].exit = self.pc;
            self.emit(id, "ret");
            self.a.functions[&name].end = self.pc;
            self.emit(id, format!("; end fn {name}"));
        }
        let runtime = self.indirect || self.div || !self.a.helpers.is_empty();
        if runtime {
            self.emit(main, "; === runtime helpers ===");
        }
        if self.indirect {
            emit!(self, main, "__invoke:", "push d", "ret")
        }
        if self.div {
            for row in include_str!("div.asm").lines() {
                self.emit(main, row)
            }
        }
        if !self.a.helpers.is_empty() {
            for row in include_str!("allocator.asm")
                .replace("${limit}", &self.a.limit.to_string())
                .lines()
            {
                self.emit(main, row)
            }
            for (label, msg) in [
                ("__zero", "Cannot allocate zero bytes"),
                ("__oom", "Out of memory"),
                ("__bad_free", "Invalid or repeated free"),
            ] {
                self.emit(main, format!("{label}:"));
                if label != "__bad_free" {
                    self.emit(main, "pop b")
                }
                emit!(self, main, "pop e", "pop d", "pop s");
                self.b.heap_faults.insert(self.pc);
                self.panic(main, msg);
            }
        }
        if runtime {
            self.emit(main, "; end runtime helpers");
        }
        for (id, name) in self.a.literals.clone() {
            self.append(id, &name, self.ascii(id), true)?
        }
        for (name, id) in self.a.globals.clone() {
            if self.a.heap == Some(id) {
                continue;
            }
            self.append(
                id,
                &self.a.global_labels[&name].clone(),
                self.constant(self.b.nodes[id].x())?,
                self.ty(id).packed,
            )?
        }
        // Last datum in the image is the slice descriptor. Its payload is
        // uninitialized RAM, with no allocator metadata owned by the linker.
        if let Some(id) = self.a.heap {
            let start = self.pc + 8;
            let Some(bytes) = self.a.limit.checked_sub(start) else {
                return Err(self.b.nodes[id].span.err("No room for the heap descriptor"));
            };
            let label = self.a.global_labels[&self.b.nodes[id].text].clone();
            self.append(
                id,
                &label,
                vec![start.to_string(), bytes.to_string()],
                false,
            )?;
        }
        if !self.a.helpers.is_empty() {
            if self.pc + 12 > self.a.limit {
                return Err(self.b.nodes[main].span.err("No room for the heap"));
            }
            self.append(
                main,
                "__heap",
                vec![(self.a.limit - self.pc).to_string(), "0".into()],
                false,
            )?;
        }
        Ok(())
    }
    fn append(&mut self, id: Id, name: &str, mut values: Vec<String>, packed: bool) -> Result<()> {
        if packed {
            while !values.len().is_multiple_of(4) {
                values.push("0".into())
            }
        }
        self.pc += values.len() as u32 * if packed { 1 } else { 4 };
        if self.pc > self.a.limit {
            return Err(self.b.nodes[id]
                .span
                .err("Static data would overlap IO or stack"));
        }
        self.emit(id, format!("{name}:"));
        let op = if packed { "byte" } else { "data" };
        for chunk in values.chunks(64) {
            self.emit(id, format!("@asm:{op} {}", chunk.join(", ")))
        }
        Ok(())
    }
    fn ascii(&self, id: Id) -> Vec<String> {
        let v = &self.b.nodes[id].value;
        if v.is_empty() {
            vec!["0".into()]
        } else {
            v.bytes().map(|b| b.to_string()).collect()
        }
    }
    fn constant(&self, id: Id) -> Result<Vec<String>> {
        let n = &self.b.nodes[id];
        let t = self.ty(id);
        Ok(match n.kind {
            "Construct" | "Tuple" => {
                let mut words = vec!["0".to_string(); t.size as usize];
                if let Some(tag) = self.a.tags.get(&id) {
                    words[0] = tag.to_string()
                }
                for (i, &init) in n.children.iter().enumerate() {
                    let (field, expr) = if n.kind == "Tuple" {
                        (&t.shapes[0].fields[i], init)
                    } else {
                        (&self.a.fields[&init], self.b.nodes[init].x())
                    };
                    let vals = self.constant(expr)?;
                    let start = (field.offset / 4) as usize;
                    if self.b.types[&field.ty].packed {
                        for (j, v) in vals.iter().enumerate() {
                            let w = &mut words[start + j / 4];
                            *w = (w.parse::<u32>().unwrap_or(0)
                                | ((v.parse::<u32>().unwrap_or(0) & 255) << (8 * (j % 4))))
                                .to_string();
                        }
                    } else {
                        for (j, v) in vals.into_iter().enumerate() {
                            words[start + j] = v;
                        }
                    }
                }
                words
            }
            "Repeat" => {
                let vals = self.constant(n.x())?;
                vals.iter()
                    .cycle()
                    .take(n.num() as usize * vals.len())
                    .cloned()
                    .collect()
            }
            "Array" => {
                let mut v = vec![];
                for &c in &n.children {
                    v.extend(self.constant(c)?)
                }
                v
            }
            "String" if t.is("slice") => {
                vec![self.a.literals[&id].clone(), n.value.len().to_string()]
            }
            "Char" | "String" => self.ascii(id),
            "Name" | "Lambda" => vec![self.named(id)],
            "Sizeof" => vec![self.b.types[&n.declared].bytes.to_string()],
            "Number" => vec![n.num().to_string()],
            "Bool" => vec![if n.text == "true" {
                "1".into()
            } else {
                "0".into()
            }],
            "Cast" | "Unary" => {
                let word = self
                    .constant(n.x())?
                    .into_iter()
                    .next()
                    .ok_or_else(|| n.span.err("Expected a constant"))?;
                if let Some(size) = self.a.decay.get(&id) {
                    vec![word, size.to_string()]
                } else if n.kind == "Cast" && !t.narrow() {
                    vec![word]
                } else {
                    let v = word
                        .parse::<u32>()
                        .map_err(|_| n.span.err("Expected a numeric constant"))?;
                    vec![
                        if n.kind == "Unary" {
                            v.wrapping_neg()
                        } else {
                            match t.kind {
                                "bool" => (v != 0) as u32,
                                "char" => v & 127,
                                _ => v & 255,
                            }
                        }
                        .to_string(),
                    ]
                }
            }
            _ => return Err(n.span.err("Expected a constant")),
        })
    }
    fn reserve(&mut self, id: Id, words: u32) {
        if words < 5 {
            for _ in 0..words {
                self.emit(id, "push a")
            }
        } else {
            let again = self.label();
            emit!(
                self,
                id,
                format!("mov b, {words}"),
                format!("{again}:"),
                "push a",
                "sub b, 1",
                "cmp b, 0",
                format!("jne {again}")
            )
        }
    }
    fn push(&mut self, id: Id, r: &str) {
        self.emit(id, format!("push {r}"));
        self.depth += 1
    }
    fn pop(&mut self, id: Id, r: &str) {
        self.emit(id, format!("pop {r}"));
        self.depth -= 1
    }
    fn local(&mut self, id: Id, offset: i32, r: &str) {
        emit!(
            self,
            id,
            format!("mov {r}, f"),
            format!("sub {r}, {}", -offset)
        )
    }
    fn panic(&mut self, id: Id, msg: &str) {
        self.b.faults.insert(
            self.pc,
            if msg.is_empty() {
                "Panic".into()
            } else {
                format!("Panic: {msg}")
            },
        );
        self.emit(id, "halt")
    }
    fn bounds(&mut self, id: Id, branch: &str) {
        let ok = self.label();
        self.emit(id, format!("{branch} {ok}"));
        self.panic(id, "Index or range out of bounds");
        self.emit(id, format!("{ok}:"))
    }
    fn boolean(&mut self, id: Id, branch: &str, operand: &str) {
        let done = self.label();
        emit!(
            self,
            id,
            format!("cmp a, {operand}"),
            "mov a, 1",
            format!("{branch} {done}"),
            "mov a, 0",
            format!("{done}:")
        )
    }
    fn normalize(&mut self, id: Id, t: &Ty) {
        match t.kind {
            "bool" => self.boolean(id, "jne", "0"),
            "byte" => self.emit(id, "and a, 255"),
            "char" => self.emit(id, "and a, 127"),
            _ => {}
        }
    }
    fn read(&mut self, id: Id) {
        let t = self.ty(id);
        if t.agg() {
            return;
        }
        if t.is("slice") && !self.a.decay.contains_key(&id) {
            self.emit(id, "mov b, [a + 4]")
        }
        self.emit(
            id,
            if t.narrow() {
                "mov a, byte [a]"
            } else {
                "mov a, [a]"
            },
        );
        if !t.is("byte") {
            self.normalize(id, &t)
        }
    }
    // A holds a scalar or an aggregate address. A:B holds a slice. Store at C.
    fn store(&mut self, id: Id, t: &Ty) {
        if t.size == 0 {
            return;
        }
        if !t.agg() {
            self.emit(
                id,
                if t.narrow() {
                    "mov byte [c], a"
                } else {
                    "mov [c], a"
                },
            );
            if t.is("slice") {
                self.emit(id, "mov [c + 4], b")
            }
            return;
        }
        let again = self.label();
        let (unit, w) = if t.packed { (1, "byte") } else { (4, "") };
        let w = if w.is_empty() { "" } else { "byte " };
        emit!(
            self,
            id,
            "push d",
            format!("mov d, {}", t.bytes / unit),
            format!("{again}:"),
            format!("mov b, {w}[a]"),
            format!("mov {w}[c], b"),
            format!("add a, {unit}"),
            format!("add c, {unit}"),
            "sub d, 1",
            "cmp d, 0",
            format!("jne {again}"),
            "pop d"
        )
    }
    fn address(&mut self, id: Id) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let (base, lo, hi) = (n.x(), n.y(), n.z());
        match n.kind {
            "Name" => {
                if let Some(i) = self.a.bindings.get(&id) {
                    self.local(id, self.a.variables[i].offset, "a")
                } else {
                    let name = self
                        .ports
                        .get(&n.text)
                        .cloned()
                        .unwrap_or_else(|| self.a.global_labels[&n.text].clone());
                    self.emit(id, format!("mov a, {name}"))
                }
            }
            "Field" => {
                self.visit(base)?;
                let offset = self.a.fields[&id].offset;
                if offset != 0 {
                    self.emit(id, format!("add a, {offset}"))
                }
            }
            "Unary" => self.visit(base)?,
            "Index" | "Range" => {
                let t = self.ty(base);
                self.visit(base)?;
                if t.is("array") {
                    self.emit(id, format!("mov b, {}", t.length))
                }
                self.push(id, "a");
                if !t.is("pointer") {
                    self.push(id, "b")
                }
                self.visit(lo)?;
                if n.kind == "Range" {
                    self.push(id, "a");
                    if hi != 0 {
                        self.visit(hi)?
                    } else {
                        self.emit(id, "mov a, [sp + 4]")
                    }
                    self.pop(id, "c");
                    self.pop(id, "b");
                    self.emit(id, "cmp a, b");
                    self.bounds(id, "jle");
                    self.emit(id, "cmp c, a");
                    self.bounds(id, "jle");
                    emit!(self, id, "mov b, a", "sub b, c", "mov a, c");
                } else if !t.is("pointer") {
                    self.pop(id, "b");
                    self.emit(id, "cmp a, b");
                    self.bounds(id, "jlt")
                }
                self.pop(id, "c");
                let stride = self.b.types[&t.element].bytes;
                if stride != 1 {
                    self.emit(id, format!("mul a, {stride}"))
                }
                self.emit(id, "add a, c");
            }
            _ => self.visit(id)?,
        }
        Ok(())
    }
    fn call(&mut self, id: Id) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let callee = n.x();
        let target = &self.b.nodes[callee];
        let receiver = self.a.receivers.get(&callee).copied();
        let direct = target.kind == "Lambda"
            || receiver.is_some()
            || target.kind == "Name"
                && !self.a.bindings.contains_key(&callee)
                && !self.a.globals.contains_key(&target.text);
        let first = if receiver.is_some() && target.kind == "Name" {
            2
        } else {
            1
        };
        let args = &n.children[first..];
        let count = receiver.is_some() as u32 + args.iter().map(|&c| self.ty(c).size).sum::<u32>();
        let returning = self.ty(id).agg();
        if !direct {
            self.indirect = true;
            self.push(id, "d");
            self.visit(callee)?;
            self.push(id, "a")
        }
        if returning {
            self.push(id, "e")
        }
        self.reserve(id, count);
        self.depth += count as i32;
        let mut i = 0;
        if let Some(base) = receiver {
            self.visit(base)?;
            self.emit(id, "mov [sp], a");
            i = 1;
        }
        for &arg in args {
            self.visit(arg)?;
            let t = self.ty(arg);
            self.emit(id, "mov c, sp");
            if i != 0 {
                self.emit(id, format!("add c, {}", i * 4))
            }
            if t.narrow() {
                self.emit(id, "mov [c], a")
            } else {
                self.store(id, &t)
            }
            i += t.size;
        }
        if !direct {
            self.emit(
                id,
                format!("mov d, [sp + {}]", (count + returning as u32) * 4),
            )
        }
        if returning {
            self.local(id, self.a.temps[&id], "e")
        }
        for r in ["a", "b", "c"].into_iter().take(count as usize) {
            self.pop(id, r)
        }
        let label = if direct {
            self.named(callee)
        } else {
            "__invoke".into()
        };
        self.emit(id, format!("call {label}"));
        if count > 3 {
            self.emit(id, format!("add sp, {}", (count - 3) * 4));
            self.depth -= count as i32 - 3
        }
        if returning {
            self.pop(id, "e")
        }
        if !direct {
            self.pop(id, "d");
            self.pop(id, "d")
        }
        Ok(())
    }
    // Defers are attached to lexical exits. Preserve evaluated results
    // across calls, including by-value copies of aggregate results.
    fn cleanup(&mut self, id: Id, start: usize, result: Id) -> Result<()> {
        if self.deferred.len() == start {
            return Ok(());
        }
        let t = self.ty(result);
        if t.agg() {
            let off = self.a.temps[&id];
            self.local(id, off, "c");
            self.store(id, &t);
        } else if t.size > 0 {
            self.push(id, "a");
            if t.is("slice") {
                self.push(id, "b")
            }
        }
        for i in (start..self.deferred.len()).rev() {
            self.visit(self.deferred[i])?;
        }
        if t.agg() {
            self.local(id, self.a.temps[&id], "a")
        } else if t.size > 0 {
            if t.is("slice") {
                self.pop(id, "b")
            }
            self.pop(id, "a")
        }
        Ok(())
    }
    fn visit(&mut self, id: Id) -> Result<()> {
        if self.pc > STACK_BOTTOM {
            return Err(self.b.nodes[id].span.err("Program exceeds memory"));
        }
        let n = self.b.nodes[id].clone();
        let (x, y, z) = (n.x(), n.y(), n.z());
        let op = n.text.as_str();
        let t = self.ty(id);
        macro_rules! out{($($r:expr),+)=>{emit!(self,id,$($r),+)}}
        match n.kind {
            "Asm" => {
                let (rows, written) = self.embedded(n.last(), false, false)?;
                let args = &n.children[..n.children.len() - 1];
                let saved = ["d", "e"]
                    .into_iter()
                    .filter(|r| {
                        written.contains(*r) || args.iter().any(|&a| self.b.nodes[a].text == *r)
                    })
                    .collect::<Vec<_>>();
                for r in &saved {
                    self.push(id, r)
                }
                for &a in args {
                    self.visit(self.b.nodes[a].x())?;
                    self.push(a, "a")
                }
                for &a in args.iter().rev() {
                    self.pop(a, &self.b.nodes[a].text.clone())
                }
                for (at, line) in rows {
                    self.emit(at, line)
                }
                if !op.is_empty() && op != "a" {
                    out!(format!("mov a, {op}"))
                }
                for r in saved.into_iter().rev() {
                    self.pop(id, r)
                }
            }
            "Defer" => self.deferred.push(x),
            "Block" => {
                let mark = self.deferred.len();
                for child in n.children {
                    self.visit(child)?
                }
                if !t.is("!") {
                    self.cleanup(id, mark, id)?;
                }
                self.deferred.truncate(mark);
                for v in &self.variables {
                    let b = &mut self.a.variables[v];
                    if b.scope == id && b.until == 0 {
                        b.until = self.pc
                    }
                }
            }
            "Unit" => {}
            "Discard" => self.visit(x)?,
            "Cast" => {
                self.visit(x)?;
                self.normalize(id, &t)
            }
            "Bool" => out!(format!("mov a, {}", (op == "true") as u32)),
            "Char" => out!(format!("mov a, {}", n.value.as_bytes()[0])),
            "String" => {
                out!(format!("mov a, {}", self.a.literals[&id]));
                if t.is("slice") {
                    out!(format!("mov b, {}", n.value.len()))
                }
            }
            "Sizeof" => out!(format!("mov a, {}", self.b.types[&n.declared].bytes)),
            "Number" => {
                let v = n.num();
                if v <= 0xfffff {
                    out!(format!("mov a, {v}"))
                } else {
                    out!(
                        format!("mov a, {}", v >> 16),
                        "shl a, 16",
                        format!("or a, {}", v & 65535)
                    )
                }
            }
            "Name" | "Lambda" => {
                if self.a.bindings.contains_key(&id) || self.a.globals.contains_key(op) {
                    self.address(id)?;
                    self.read(id)
                } else {
                    out!(format!("mov a, {}", self.named(id)))
                }
            }
            "Range" => self.address(id)?,
            "Index" => {
                self.address(id)?;
                self.read(id)
            }
            "Field" => {
                if self.a.fields.contains_key(&id) {
                    self.address(id)?;
                    self.read(id)
                } else {
                    self.visit(x)?;
                    if op == "size" {
                        let a = self.ty(x);
                        if a.is("array") {
                            out!(format!("mov a, {}", a.length))
                        } else {
                            out!("mov a, b")
                        }
                    }
                }
            }
            "Construct" | "Tuple" => {
                let off = self.a.temps[&id];
                if t.size > 0 {
                    self.local(id, off, "c");
                    let again = self.label();
                    out!(
                        "mov a, 0",
                        format!("mov b, {}", t.size),
                        format!("{again}:"),
                        "mov [c], a",
                        "add c, 4",
                        "sub b, 1",
                        "cmp b, 0",
                        format!("jne {again}")
                    );
                }
                if let Some(&tag) = self.a.tags.get(&id) {
                    self.local(id, off, "c");
                    out!(format!("mov a, {tag}"), "mov [c], a")
                }
                for (i, &init) in n.children.iter().enumerate() {
                    let (f, v) = if n.kind == "Tuple" {
                        (t.shapes[0].fields[i].clone(), init)
                    } else {
                        (self.a.fields[&init].clone(), self.b.nodes[init].x())
                    };
                    self.visit(v)?;
                    self.local(init, off + f.offset as i32, "c");
                    self.store(init, &self.b.types[&f.ty].clone());
                }
                self.local(id, off, "a")
            }
            "Switch" => {
                let off = self.a.temps[&id];
                self.visit(x)?;
                self.local(id, off, "c");
                self.store(id, &self.ty(x));
                self.local(id, off, "a");
                out!("mov a, [a]");
                let end = self.label();
                for &aid in &n.children[1..] {
                    let next = self.label();
                    let arm = self.b.nodes[aid].clone();
                    if let Some(&tag) = self.a.tags.get(&aid) {
                        emit!(self, aid, format!("cmp a, {tag}"), format!("jne {next}"))
                    }
                    self.a.variables[&arm.x()].from = self.pc;
                    self.visit(arm.y())?;
                    self.a.variables[&arm.x()].until = self.pc;
                    emit!(self, aid, format!("jmp {end}"), format!("{next}:"));
                }
                if self.b.nodes[n.last()].text != "_" {
                    self.panic(id, "Invalid enum tag")
                }
                out!(format!("{end}:"))
            }
            "Repeat" | "Array" => {
                let off = self.a.temps[&id];
                if n.kind == "Repeat" {
                    self.visit(x)?;
                    self.local(id, off, "c");
                    let again = self.label();
                    let elem = self.ty(x);
                    out!("push e", format!("mov e, {op}"), format!("{again}:"));
                    if elem.agg() {
                        out!("push a")
                    }
                    self.store(id, &elem);
                    if elem.agg() {
                        out!("pop a")
                    } else {
                        out!(format!("add c, {}", elem.bytes))
                    }
                    out!("sub e, 1", "cmp e, 0", format!("jne {again}"), "pop e")
                } else {
                    for (i, &child) in n.children.iter().enumerate() {
                        self.visit(child)?;
                        self.local(
                            id,
                            off + (i as u32 * self.b.types[&t.element].bytes) as i32,
                            "c",
                        );
                        self.store(id, &self.ty(child))
                    }
                }
                self.local(id, off, "a");
            }
            "Let" => {
                self.visit(x)?;
                let offset = self.a.variables[&id].offset;
                if self.a.temps.get(&x) != Some(&offset) {
                    self.local(id, offset, "c");
                    self.store(id, &t)
                }
                if let Some(old) = self.a.variables[&id].previous {
                    self.a.variables[&old].until = self.pc
                }
                self.a.variables[&id].from = self.pc;
            }
            "Assign" => {
                self.address(x)?;
                self.push(id, "a");
                self.visit(y)?;
                self.pop(id, "c");
                self.store(id, &self.ty(x))
            }
            "Return" => {
                if x != 0 {
                    self.visit(x)?
                }
                self.cleanup(id, 0, x)?;
                out!(format!("jmp {}", self.exit))
            }
            "Call" => {
                if let Some(reason) = self.a.panics.get(&id).cloned() {
                    self.panic(id, &reason)
                } else {
                    self.call(id)?
                }
            }
            "If" => {
                let other = self.label();
                let end = self.label();
                self.visit(x)?;
                emit!(self, x, "cmp a, 0", format!("je {other}"));
                self.visit(y)?;
                if z != 0 {
                    out!(format!("jmp {end}"))
                }
                out!(format!("{other}:"));
                if z != 0 {
                    self.visit(z)?;
                    out!(format!("{end}:"))
                }
            }
            "Loop" | "While" => {
                let start = self.label();
                let end = self.label();
                self.loops
                    .push((start.clone(), end.clone(), self.depth, self.deferred.len()));
                out!(format!("{start}:"));
                if y != 0 {
                    self.visit(x)?;
                    emit!(self, x, "cmp a, 0", format!("je {end}"))
                }
                self.visit(n.last())?;
                out!(format!("jmp {start}"), format!("{end}:"));
                self.loops.pop();
            }
            "Break" | "Continue" => {
                let (start, end, depth, mark) = self.loops.last().unwrap().clone();
                self.cleanup(id, mark, 0)?;
                if self.depth > depth {
                    out!(format!("add sp, {}", (self.depth - depth) * 4))
                }
                out!(format!(
                    "jmp {}",
                    if n.kind == "Break" { end } else { start }
                ))
            }
            "Unary" => {
                if op == "&" {
                    self.address(x)?
                } else {
                    self.visit(x)?;
                    match op {
                        "*" => self.read(id),
                        "-" => out!("mov b, a", "mov a, 0", "sub a, b"),
                        "!" => self.boolean(id, "je", "0"),
                        _ => {}
                    }
                }
            }
            "Binary" => {
                self.visit(x)?;
                if matches!(op, "&&" | "||") {
                    let end = self.label();
                    out!(
                        "cmp a, 0",
                        format!("{} {end}", if op == "&&" { "je" } else { "jne" })
                    );
                    self.visit(y)?;
                    out!(format!("{end}:"))
                } else {
                    let signed = self.ty(x).is("int");
                    self.push(id, "a");
                    self.visit(y)?;
                    out!("mov b, a");
                    self.pop(id, "a");
                    match op {
                        "==" | "!=" | "<" | "<=" | ">" | ">=" => {
                            if signed && !matches!(op, "==" | "!=") {
                                out!("mov c, 1", "shl c, 31", "xor a, c", "xor b, c")
                            }
                            self.boolean(
                                id,
                                match op {
                                    "==" => "je",
                                    "!=" => "jne",
                                    "<" => "jlt",
                                    "<=" => "jle",
                                    ">" => "jgt",
                                    _ => "jge",
                                },
                                "b",
                            );
                        }
                        "/" | "%" if signed => {
                            self.div = true;
                            if op == "%" {
                                out!("push a", "push b")
                            }
                            out!("call __div");
                            if op == "%" {
                                out!("pop b", "mul a, b", "pop c", "sub c, a", "mov a, c")
                            }
                        }
                        ">>" if signed => out!(
                            "mov c, a",
                            "shr c, 31",
                            "push b",
                            "mov b, 0",
                            "sub b, c",
                            "mov c, b",
                            "pop b",
                            "xor a, c",
                            "shr a, b",
                            "xor a, c"
                        ),
                        "%" => out!("mov c, a", "div c, b", "mul c, b", "sub a, c"),
                        _ => {
                            if t.is("pointer") {
                                let stride = self.b.types[&t.element].bytes;
                                if stride != 1 {
                                    out!(format!("mul b, {stride}"))
                                }
                            }
                            let ins = match op {
                                "+" => "add",
                                "-" => "sub",
                                "*" => "mul",
                                "/" => "div",
                                "&" => "and",
                                "|" => "or",
                                "^" => "xor",
                                "<<" => "shl",
                                ">>" => "shr",
                                _ => unreachable!(),
                            };
                            out!(format!("{ins} a, b"))
                        }
                    }
                    if t.is("byte") {
                        self.normalize(id, &t)
                    }
                }
            }
            _ => return Err(n.span.err(format!("Cannot lower {}", n.kind))),
        }
        if let Some(len) = self.a.decay.get(&id) {
            out!(format!("mov b, {len}"))
        }
        Ok(())
    }

    // Local labels are rewritten before assembly. Walk branch successors
    // to check stack balance on all reachable exits and merge points.
    fn embedded(&mut self, body: Id, raw: bool, diverges: bool) -> Result<AssemblyBody> {
        static LABEL: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^([a-zA-Z_][a-zA-Z0-9_]*):").unwrap());
        static OPERAND: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#"'[^']*'|"[^"]*"|\b[a-zA-Z_][a-zA-Z0-9_]*\b"#).unwrap());
        let mut labels = Map::new();
        let mut rows = vec![];
        let mut instructions = vec![];
        let mut written = Set::new();
        for id in self.b.nodes[body].children.clone() {
            let n = self.b.nodes[id].clone();
            let mut line = tokenize(&n.text).map_err(|e| n.span.err(e))?;
            if let Some(m) = LABEL.captures(line) {
                let k = m[1].to_ascii_uppercase();
                if k == "BYTE" || reg(&k).is_ok() || labels.contains_key(&k) {
                    return Err(n.span.err(format!("Duplicate or reserved asm label {k}")));
                }
                let name = self.label();
                rows.push((id, format!("{name}:")));
                labels.insert(k, (name, instructions.len()));
                line = line[m[0].len()..].trim();
            }
            if line.is_empty() {
                continue;
            }
            let (head, tail) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let op = head.to_ascii_uppercase();
            let args = arguments(tail.trim()).map_err(|e| n.span.err(e))?;
            let (op, sets) = if matches!(op.as_str(), "@ASM:PUSH" | "@ASM:POP") {
                if args.is_empty() {
                    return Err(n.span.err(format!("{op} needs at least one register")));
                }
                (
                    &op[5..],
                    args.into_iter().map(|a| vec![a]).collect::<Vec<_>>(),
                )
            } else if op.bytes().all(|c| c.is_ascii_alphabetic()) {
                (op.as_str(), vec![args])
            } else {
                return Err(n
                    .span
                    .err("Expected an instruction, local label, @asm:push or @asm:pop"));
            };
            if code(op).is_none() {
                return Err(n.span.err(format!("Unknown instruction {op}")));
            }
            if op == "IRET" || !raw && matches!(op, "RET" | "CALL") || diverges && op == "RET" {
                return Err(n.span.err(format!("{op} is not allowed in this asm body")));
            }
            for args in sets {
                if !branch(op) && !matches!(op, "PUSH" | "CMP") && !args.is_empty() {
                    let dst = args[0].to_ascii_uppercase();
                    if dst == "PC" || !raw && matches!(dst.as_str(), "SP" | "F") {
                        return Err(n.span.err(format!("Cannot write {dst} in this asm body")));
                    }
                    written.insert(dst.to_ascii_lowercase());
                }
                let mut row = op.to_ascii_lowercase();
                if !args.is_empty() {
                    row.push(' ');
                    row += &args.join(", ")
                }
                instructions.push((id, op.to_string(), args));
                rows.push((id, row));
            }
        }
        for (id, op, args) in &instructions {
            if branch(op)
                && (args.len() != 1 || !labels.contains_key(&args[0].to_ascii_uppercase()))
            {
                return Err(self.b.nodes[*id]
                    .span
                    .err(format!("{op} requires a label in the same asm body")));
            }
        }
        let mut pending = vec![(0, 0, body)];
        let mut depths = Map::new();
        while let Some((i, d, at)) = pending.pop() {
            let loc = self.b.nodes[at].span;
            if i == instructions.len() {
                if raw {
                    return Err(loc.err(
                        "asm fn can fall through. End the function with ret, halt or a loop",
                    ));
                }
                if d != 0 {
                    return Err(loc.err("Unbalanced push/pop at asm exit"));
                }
                continue;
            }
            if let Some(old) = depths.insert(i, d) {
                if old != d {
                    return Err(loc.err("Different stack depths at asm branch"));
                }
                continue;
            }
            let (id, op, args) = &instructions[i];
            if op == "RET" || op == "HALT" {
                continue;
            }
            let next = if raw {
                0
            } else {
                d + match op.as_str() {
                    "PUSH" => 1,
                    "POP" => -1,
                    _ => 0,
                }
            };
            if next < 0 {
                return Err(self.b.nodes[*id]
                    .span
                    .err("Cannot pop outside this asm block"));
            }
            if branch(op) {
                pending.push((labels[&args[0].to_ascii_uppercase()].1, next, *id))
            }
            if op != "JMP" {
                pending.push((i + 1, next, *id))
            }
        }
        for (_, row) in &mut rows {
            if let Some((op, args)) = row.split_once(' ') {
                let renamed = OPERAND.replace_all(args, |m: &regex::Captures| {
                    labels
                        .get(&m[0].to_ascii_uppercase())
                        .map_or_else(|| m[0].to_string(), |x| x.0.clone())
                });
                *row = format!("{op} {renamed}")
            }
        }
        Ok((rows, written))
    }
}
