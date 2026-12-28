use super::*;
use crate::inline::{Dispatch, Plan};
use ember_asm::{arguments, branch, code, reg, tokenize};
use regex::Regex;
use std::sync::LazyLock;
type AssemblyBody = (Vec<(Id, String)>, Set<String>);
// A forwarded address is either the caller's return slot, an absolute
// frame offset, or an assignment address saved before evaluating its RHS.
#[derive(Clone, Copy)]
enum Destination {
    Caller,
    Frame(i32),
    Stack(i32),
}

struct Generator<'a> {
    b: &'a mut Build,
    modules: &'a modules::Modules,
    a: &'a mut Analysis,
    pc: u32,
    serial: usize,
    depth: i32,
    exit: String,
    loops: Vec<(String, String, i32)>,
    output: Vec<String>,
    div: bool,
    indirect: bool,
    variables: Vec<Id>,
    plan: Plan,
    context: usize,
}
macro_rules! emit{($s:expr,$i:expr,$($row:expr),+ $(,)?)=>{{$( $s.emit($i,$row); )+}}}
pub fn generate(b: &mut Build, modules: &modules::Modules) -> Result<String> {
    let mut a = b.analysis.take().unwrap();
    let mut g = Generator {
        b,
        modules,
        a: &mut a,
        pc: 0,
        serial: 0,
        depth: 0,
        exit: String::new(),
        loops: vec![],
        output: vec![],
        div: false,
        indirect: false,
        variables: vec![],
        plan: Plan::default(),
        context: 0,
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
        format!("__{name}")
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
        let entry = self
            .b
            .tests
            .as_ref()
            .and_then(|tests| tests.first())
            .cloned()
            .unwrap_or_else(|| self.a.entry_name().to_owned());
        let main = self.a.functions[&entry].node;
        if self.b.memory_bytes != ember_cpu::STACK_TOP || self.b.stack_bytes != 65536 {
            self.emit(
                main,
                format!(
                    "@conf:memory {}, {}",
                    self.b.memory_bytes, self.b.stack_bytes
                ),
            );
        }
        if self.b.io_base.is_some() {
            // Reserve the 256 writable vector words at byte 4. Drivers install their own handlers.
            let start = self.label();
            self.emit(main, format!("jmp {start}"));
            self.emit(main, "@asm:address 1028");
            self.pc = 1028;
            self.emit(main, format!("{start}:"));
        }
        emit!(
            self,
            main,
            format!("call {}", self.a.functions[&entry].label),
            "halt"
        );
        let original = self.a.functions.clone();
        for (name, f) in &original {
            if !self.a.standalone.contains(&f.node) {
                if self.b.nodes[self.b.nodes[f.node].last()].kind == "AsmBody" {
                    self.embedded(
                        self.b.nodes[f.node].last(),
                        true,
                        self.b.nodes[f.node].declared == "!",
                    )?;
                }
                continue;
            }
            self.plan = Plan::build(self.b, self.a, &original, f)?;
            let name = name.clone();
            let id = f.node;
            let body = self.b.nodes[id].last();
            self.context = 0;
            self.variables = f.variables.clone();
            self.a.functions[&name].slots = self.plan.slots;
            self.a.functions[&name]
                .variables
                .extend_from_slice(&self.plan.locals);
            self.exit = self.label();
            self.plan.frames[0].exit = self.exit.clone();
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
            self.reserve(id, self.plan.slots - word);
            let direct = self.a.producers.contains(&id);
            self.visit_into(body, direct.then_some(Destination::Caller))?;
            self.emit(id, format!("{}:", self.exit));
            let ret = self.b.types[&self.b.nodes[id].declared].clone();
            if ret.agg() && !direct {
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
        if self.a.helpers.contains("heap") {
            emit!(
                self,
                main,
                "__heap:",
                "mov a, __heap_start",
                format!("mov b, {}", self.a.limit),
                "sub b, a",
                "ret"
            )
        }
        if runtime {
            self.emit(main, "; end runtime helpers");
        }
        self.fit(main)?;
        for (id, name) in self.a.literals.clone() {
            self.append(id, &name, self.ascii(id), true)?
        }
        for (name, id) in self.a.globals.clone() {
            self.append(
                id,
                &self.a.global_labels[&name].clone(),
                self.constant(self.b.nodes[id].x())?,
                self.ty(id).packed,
            )?
        }
        if self.a.helpers.contains("heap") {
            // The first free byte follows all padded literals and statics.
            if self.pc > self.a.limit {
                return Err(self.b.nodes[main].span.err("No room for the heap"));
            }
            self.emit(main, "__heap_start:");
        }
        Ok(())
    }
    fn fit(&self, id: Id) -> Result<()> {
        if self.pc > self.a.limit {
            return Err(self.b.nodes[id].span.err(format!("Program exceeds available memory by {} bytes. Code and data need {} bytes, {} available after reserving {} bytes for stack and {} for I/O and alignment ({} total).", self.pc-self.a.limit,self.pc,self.a.limit,self.b.stack_bytes,self.b.memory_bytes-self.b.stack_bytes-self.a.limit,self.b.memory_bytes)));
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
        self.fit(id)?;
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
            "Unit" => vec![],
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
            "Name" if self.a.decay.contains_key(&id) => {
                vec![self.named(id), self.a.decay[&id].to_string()]
            }
            "Name" | "Lambda" => vec![self.named(id)],
            "Sizeof" => vec![self.b.types[&n.declared].bytes.to_string()],
            "Number" => vec![n.num().to_string()],
            "Bool" => vec![if n.text == "true" {
                "1".into()
            } else {
                "0".into()
            }],
            "Unary" if n.text == "&" => {
                let name = &self.b.nodes[n.x()].text;
                let mut words = vec![self.a.global_labels[name].clone()];
                if let Some(len) = self.a.decay.get(&id) {
                    words.push(len.to_string());
                }
                words
            }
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
        self.frame_address(id, offset + self.plan.frames[self.context].base, r)
    }
    fn frame_address(&mut self, id: Id, offset: i32, r: &str) {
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
    fn load_word(&mut self, id: Id, reg: &str, value: u32) {
        if value <= 0xfffff {
            self.emit(id, format!("mov {reg}, {value}"));
        } else {
            emit!(
                self,
                id,
                format!("mov {reg}, {}", value >> 16),
                format!("shl {reg}, 16"),
                format!("or {reg}, {}", value & 65535)
            )
        }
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
        if t.size == 0 || t.agg() {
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
                    let var = self.plan.binding(self.context, *i);
                    if var != *i {
                        // Preserve a source reference for each expansion's live variable.
                        self.a.bindings.insert(self.b.nodes.len(), var);
                        self.b.nodes.push(n);
                    }
                    self.frame_address(id, self.a.variables[&var].offset, "a")
                } else {
                    let name = &self.a.global_labels[&n.text];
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
    fn receiver(&mut self, id: Id, callee: Id, base: Id) -> Result<()> {
        match self.a.borrowed.get(&callee).copied() {
            None => self.visit(base)?,
            Some(None) => self.address(base)?,
            Some(Some(slot)) => {
                self.visit(base)?;
                self.local(id, slot, "c");
                self.store(id, &self.ty(base));
                self.local(id, slot, "a");
            }
        }
        Ok(())
    }

    fn temp(&self, id: Id) -> Destination {
        Destination::Frame(self.a.temps[&id] + self.plan.frames[self.context].base)
    }

    fn destination(&mut self, id: Id, dest: Destination, reg: &str) {
        match dest {
            Destination::Caller if reg == "e" => (),
            Destination::Caller => self.emit(id, format!("mov {reg}, e")),
            Destination::Frame(off) => self.frame_address(id, off, reg),
            Destination::Stack(depth) => {
                let bytes = (self.depth - depth) * 4;
                if bytes <= i16::MAX as i32 {
                    self.emit(id, format!("mov {reg}, [sp + {bytes}]"));
                } else {
                    emit!(
                        self,
                        id,
                        format!("mov {reg}, sp"),
                        format!("add {reg}, {bytes}"),
                        format!("mov {reg}, [{reg}]")
                    );
                }
            }
        }
    }

    // Commit flat records in layout order. Evaluate effectful fields first,
    // in source order, so e.g. swapping fields through an alias is safe.
    // A leading scalar or slice followed by constants stays in A or A:B.
    fn record_into(&mut self, id: Id, dest: Destination) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let t = self.ty(id);
        let mut fields = Vec::new();
        for (i, &init) in n.children.iter().enumerate() {
            let (field, value) = if n.kind == "Tuple" {
                (&t.shapes[0].fields[i], init)
            } else {
                (&self.a.fields[&init], self.b.nodes[init].x())
            };
            fields.push((field.offset, value, self.b.types[&field.ty].size));
        }
        let start = self.depth;
        let mut saved = Map::new();
        let mut dynamic = fields
            .iter()
            .filter(|&&(_, v, _)| {
                !matches!(self.b.nodes[v].kind, "Number" | "Bool" | "Char" | "Sizeof")
            })
            .copied()
            .collect::<Vec<_>>();
        let live = dynamic.pop_if(|f| f.0 == 0).map(|f| f.1);
        for (_, v, words) in dynamic {
            self.visit(v)?;
            self.push(v, "a");
            saved.insert(v, self.depth);
            if words == 2 {
                self.push(v, "b");
            }
        }
        if let Some(v) = live {
            self.visit(v)?;
        }
        fields.sort_by_key(|f| f.0);
        self.destination(id, dest, "c");
        for (off, v, words) in fields {
            if let Some(&depth) = saved.get(&v) {
                for i in 0..words {
                    self.emit(
                        v,
                        format!("mov a, [sp + {}]", (self.depth - depth - i as i32) * 4),
                    );
                    self.emit(v, format!("mov [c + {}], a", off + i * 4));
                }
            } else {
                if Some(v) != live {
                    self.visit(v)?;
                }
                self.emit(v, format!("mov [c + {off}], a"));
                if words == 2 {
                    self.emit(v, format!("mov [c + {}], b", off + 4));
                }
            }
        }
        if self.depth > start {
            self.emit(id, format!("add sp, {}", (self.depth - start) * 4));
            self.depth = start;
        }
        self.emit(id, "mov a, c");
        Ok(())
    }

    fn expand_call(
        &mut self,
        id: Id,
        child: usize,
        callee: Id,
        receiver: Option<Id>,
        args: &[Id],
        dest: Option<Destination>,
    ) -> Result<()> {
        let def = self.b.nodes[self.plan.frames[child].function].clone();
        let (body, params) = def.children.split_last().unwrap();
        // Evaluate arguments once, left to right, in the caller. Known
        // callbacks have no runtime representation or evaluation effects.
        for (i, &param) in params.iter().enumerate() {
            if self.plan.frames[child].skip(param) {
                continue;
            }
            if i == 0
                && let Some(base) = receiver
            {
                self.receiver(id, callee, base)?;
            } else {
                self.visit(args[i - receiver.is_some() as usize])?;
            }
            let slot = self.plan.binding(child, param);
            self.frame_address(id, self.a.variables[&slot].offset, "c");
            self.store(id, &self.ty(param));
        }
        let exit = self.label();
        self.plan.frames[child].exit = exit.clone();
        self.plan.frames[child].depth = self.depth;
        let parent = std::mem::replace(&mut self.context, child);
        let vars: Vec<_> = self.plan.frames[child]
            .variables
            .values()
            .copied()
            .collect();
        let outer = std::mem::replace(&mut self.variables, vars);
        for &param in params {
            if !self.plan.frames[child].skip(param) {
                let slot = self.plan.binding(child, param);
                self.a.variables[&slot].from = self.pc;
            }
        }
        self.emit(id, format!("; inline {}", def.text));
        let direct = self.a.producers.contains(&self.plan.frames[child].function);
        self.visit_into(*body, dest.filter(|_| direct))?;
        self.emit(id, format!("{exit}:"));
        for var in &self.variables {
            let bind = &mut self.a.variables[var];
            if bind.until == 0 {
                bind.until = self.pc
            }
        }
        self.variables = outer;
        self.context = parent;
        let t = self.ty(id);
        if let Some(dest) = dest.filter(|_| !direct) {
            self.destination(id, dest, "c");
            self.store(id, &t);
            self.destination(id, dest, "a");
        }
        Ok(())
    }

    fn call(&mut self, id: Id, dest: Option<Destination>) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let callee = n.x();
        let target = &self.b.nodes[callee];
        let receiver = self.a.receivers.get(&callee).copied();
        let dispatch = self.plan.frames[self.context].calls.get(&id).copied();
        let direct = dispatch.is_some()
            || target.kind == "Lambda"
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
        if let Some(Dispatch::Inline(child)) = dispatch {
            return self.expand_call(id, child, callee, receiver, args, dest);
        }
        let count = receiver.is_some() as u32 + args.iter().map(|&c| self.ty(c).size).sum::<u32>();
        let returning = dest.is_some();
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
            self.receiver(id, callee, base)?;
            self.emit(id, "mov [sp], a");
            i = 1;
        }
        for &arg in args {
            self.visit(arg)?;
            let t = self.ty(arg);
            if t.size == 0 {
                continue;
            }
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
        if let Some(dest) = dest {
            self.destination(id, dest, "e")
        }
        for r in ["a", "b", "c"].into_iter().take(count as usize) {
            self.pop(id, r)
        }
        match dispatch {
            Some(Dispatch::Assembly(def)) => {
                let body = self.b.nodes[def].last();
                let (rows, _) = self.embedded(body, true, self.b.nodes[def].declared == "!")?;
                // Preserve the raw ABI, including the position of spilled
                // arguments relative to the return word, without a CALL.
                let done = self.label();
                let uses_sp = rows.iter().any(|(_, row)| {
                    row.split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|s| s.eq_ignore_ascii_case("sp"))
                });
                if uses_sp {
                    emit!(
                        self,
                        id,
                        "push d",
                        "push d",
                        format!("mov d, {done}"),
                        "mov [sp + 4], d",
                        "pop d"
                    );
                }
                for (at, row) in rows {
                    if row == "ret" {
                        self.emit(at, format!("jmp {done}"))
                    } else {
                        self.emit(at, row)
                    }
                }
                self.emit(id, format!("{done}:"));
                if uses_sp {
                    self.emit(id, "add sp, 4");
                }
            }
            Some(Dispatch::Direct(def)) => {
                let label = &self.a.functions[&self.b.nodes[def].text].label;
                self.emit(id, format!("call {label}"));
            }
            _ => {
                let label = if direct {
                    self.named(callee)
                } else {
                    "__invoke".into()
                };
                self.emit(id, format!("call {label}"));
            }
        }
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
    fn start_binding(&mut self, name: Id) {
        if let Some(old) = self.a.variables[&name].previous
            && !self.plan.frames[self.context].skip(old)
        {
            let old = self.plan.binding(self.context, old);
            self.a.variables[&old].until = self.pc;
        }
        let var = self.plan.binding(self.context, name);
        self.a.variables[&var].from = self.pc;
    }
    fn visit(&mut self, id: Id) -> Result<()> {
        self.visit_into(id, None)
    }
    fn visit_into(&mut self, id: Id, dest: Option<Destination>) -> Result<()> {
        self.fit(id)?;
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
            "Block" => {
                let last = n.children.last().copied();
                for child in n.children {
                    self.visit_into(child, dest.filter(|_| Some(child) == last))?
                }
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
            "Number" => self.load_word(id, "a", n.num()),
            "Name" if t.is("()") => {}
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
            "Construct" | "Tuple" if dest.is_some() => self.record_into(id, dest.unwrap())?,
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
                    self.load_word(id, "a", tag);
                    out!("mov [c], a")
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
            "Switch" | "Match" => {
                self.visit(x)?;
                // A already holds the enum address for both a value and a pointer.
                let subject = self.b.types.switch_subject(&self.a.types[&x]).clone();
                let is_enum = subject.is("enum");
                let matching = n.kind == "Match";
                let by_pointer = matching && self.ty(x).is("pointer");
                if is_enum {
                    let off = self.a.temps[&id];
                    self.local(id, off, "c");
                    if by_pointer {
                        out!("mov [c], a");
                    } else {
                        self.store(id, &subject);
                        self.local(id, off, "a");
                    }
                    if subject.packed {
                        out!("mov a, byte [a]")
                    } else {
                        out!("mov a, [a]")
                    }
                    if let Some(niche) = &subject.niche {
                        // Decode once so payload-first and wildcard arms work
                        // in any order. Leave the snapshot untouched.
                        let done = self.label();
                        for &(bits, index) in &niche.empty {
                            let next = self.label();
                            self.load_word(id, "b", bits);
                            out!(
                                "cmp a, b",
                                format!("jne {next}"),
                                format!("mov a, {index}"),
                                format!("jmp {done}"),
                                format!("{next}:")
                            );
                        }
                        out!(format!("mov a, {}", niche.payload), format!("{done}:"));
                    }
                }
                let end = self.label();
                for &aid in &n.children[1..] {
                    let next = self.label();
                    let arm = self.b.nodes[aid].clone();
                    if let Some(&tag) = self.a.tags.get(&aid) {
                        // CMP immediates have 20 bits. Preserve the subject in A across misses.
                        if tag <= 0xfffff {
                            self.emit(aid, format!("cmp a, {tag}"));
                        } else {
                            self.load_word(aid, "b", tag);
                            self.emit(aid, "cmp a, b");
                        }
                        self.emit(aid, format!("jne {next}"));
                    }
                    let names = if matching {
                        Build::pattern_names(&self.b.nodes, arm.x())
                    } else if is_enum {
                        vec![arm.x()]
                    } else {
                        vec![]
                    };
                    for &name in &names {
                        if by_pointer {
                            self.local(name, self.a.temps[&id], "a");
                            self.emit(name, "mov a, [a]");
                            let delta = self.a.projections[&name];
                            if delta != 0 {
                                self.load_word(name, "b", delta);
                                self.emit(name, "add a, b");
                            }
                            self.local(name, self.a.variables[&name].offset, "c");
                            self.emit(name, "mov [c], a");
                        }
                        self.start_binding(name);
                    }
                    self.visit(arm.y())?;
                    if n.form != "letElse" {
                        for name in names {
                            let var = self.plan.binding(self.context, name);
                            self.a.variables[&var].until = self.pc;
                        }
                    }
                    emit!(self, aid, format!("jmp {end}"), format!("{next}:"));
                }
                if self.b.nodes[n.last()].text != "_" {
                    self.panic(id, "Invalid enum tag")
                }
                out!(format!("{end}:"))
            }
            "Repeat" | "Array" => {
                let output = dest.unwrap_or_else(|| self.temp(id));
                if n.kind == "Repeat" && t.size == 0 {
                    // The initializer still runs once, even when there are no bytes to copy.
                    self.visit(x)?;
                } else if n.kind == "Repeat" {
                    self.visit(x)?;
                    self.destination(id, output, "c");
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
                            self.a.temps[&id] + (i as u32 * self.b.types[&t.element].bytes) as i32,
                            "c",
                        );
                        self.store(id, &self.ty(child))
                    }
                }
                self.destination(id, output, "a");
            }
            "Let" => {
                self.visit(x)?;
                let offset = if y == 0 {
                    self.a.variables[&id].offset
                } else {
                    self.a.temps[&id]
                };
                if t.size != 0 && self.a.temps.get(&x) != Some(&offset) {
                    self.local(id, offset, "c");
                    self.store(id, &t)
                }
                for name in self.b.let_bindings(id) {
                    self.start_binding(name);
                }
            }
            "Assign" => {
                self.address(x)?;
                self.push(id, "a");
                if self.a.destinations.contains(&y) {
                    self.visit_into(y, Some(Destination::Stack(self.depth)))?;
                    self.pop(id, "c");
                } else {
                    self.visit(y)?;
                    self.pop(id, "c");
                    self.store(id, &self.ty(x))
                }
            }
            "Return" => {
                if x != 0 {
                    self.visit_into(x, dest)?
                }
                let target = self.a.returns[&id];
                let mut ctx = self.context;
                while self.plan.frames[ctx].function != target {
                    ctx = self.plan.frames[ctx].lexical.ok_or_else(|| {
                        n.span
                            .err("Return cannot cross a function pointer boundary")
                    })?;
                }
                let depth = self.plan.frames[ctx].depth;
                if self.depth > depth && ctx != 0 {
                    out!(format!("add sp, {}", (self.depth - depth) * 4))
                }
                out!(format!("jmp {}", self.plan.frames[ctx].exit))
            }
            "Call" => {
                if let Some(reason) = self.a.panics.get(&id).cloned() {
                    let ok = if n.children.len() == 3 {
                        self.visit(y)?;
                        let ok = self.label();
                        emit!(self, id, "cmp a, 0", format!("jne {ok}"));
                        Some(ok)
                    } else {
                        None
                    };
                    let message = if ok.is_some() { z } else { y };
                    if message != 0 && self.b.nodes[message].kind != "String" {
                        // Leave the slice in A:B for the debugger at the HALT.
                        self.visit(message)?;
                        self.b.dynamic_panics.insert(self.pc);
                    }
                    self.panic(id, &reason);
                    if let Some(ok) = ok {
                        self.emit(id, format!("{ok}:"))
                    }
                } else {
                    let frame = &self.plan.frames[self.context];
                    if let Some(&off) = frame.scratch.get(&id) {
                        // Unknown and raw callees may write before reading
                        // their inputs. Isolate them from the final location.
                        self.call(id, Some(Destination::Frame(off)))?;
                        let dest = dest.unwrap();
                        self.destination(id, dest, "c");
                        self.store(id, &t);
                        self.destination(id, dest, "a");
                    } else {
                        let slot = dest.or_else(|| t.agg().then(|| self.temp(id)));
                        self.call(id, slot)?
                    }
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
                self.loops.push((start.clone(), end.clone(), self.depth));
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
                let (start, end, depth) = self.loops.last().unwrap().clone();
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
                    let operand = self.ty(x);
                    let signed = operand.is("int");
                    // Enum values are addresses. Snapshot the left tag before
                    // evaluating the right operand, which may mutate the left.
                    if operand.is("enum") {
                        out!("mov a, [a]");
                    }
                    self.push(id, "a");
                    self.visit(y)?;
                    if operand.is("enum") {
                        out!("mov b, [a]");
                    } else {
                        out!("mov b, a");
                    }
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
        let mut labels = Map::new();
        let mut rows = vec![];
        let mut instructions = vec![];
        let mut written = Set::new();
        let caller = if raw {
            self.a
                .functions
                .iter()
                .find(|(_, f)| self.b.nodes[f.node].last() == body)
                .map(|(key, f)| (key.clone(), self.b.nodes[f.node].inline))
        } else {
            None
        };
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
            if !raw && matches!(op, "IRET" | "RET" | "CALL")
                || diverges && op == "RET"
                || op == "IRET" && caller.as_ref().is_some_and(|(_, inline)| *inline)
            {
                return Err(n.span.err(format!("{op} is not allowed in this asm body")));
            }
            for args in sets {
                if !branch(op) && !matches!(op, "PUSH" | "CMP" | "INT") && !args.is_empty() {
                    let dst = args[0].to_ascii_uppercase();
                    if dst == "CAUSE" {
                        return Err(n.span.err("CAUSE is read-only"));
                    }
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
        // In a raw function CALL may also name an emitted Ember function.
        // Local labels take precedence and retain normal control-flow validation.
        let mut external = Map::new();
        for (id, op, args) in &instructions {
            if raw
                && op == "CALL"
                && args.len() == 1
                && !labels.contains_key(&args[0].to_ascii_uppercase())
            {
                let owner = self.b.nodes[body].span;
                let name = &args[0];
                let qualified = caller
                    .as_ref()
                    .and_then(|(k, _)| k.rsplit_once("::"))
                    .map(|(module, _)| format!("{module}::{name}"));
                if let Some(f) = qualified
                    .as_ref()
                    .and_then(|k| self.a.functions.get(k))
                    .or_else(|| self.a.functions.get(name))
                {
                    if !self.a.standalone.contains(&f.node) {
                        return Err(owner.err("Raw CALL needs a standalone function"));
                    }
                    external.insert(*id, f.label.clone());
                    continue;
                }
            }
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
                        "asm fn can fall through. End the function with ret, iret, halt or a loop",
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
            if op == "RET" || op == "IRET" || op == "HALT" {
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
            if branch(op) && !external.contains_key(id) {
                pending.push((labels[&args[0].to_ascii_uppercase()].1, next, *id))
            }
            if op != "JMP" {
                pending.push((i + 1, next, *id))
            }
        }
        for (id, row) in &mut rows {
            if row.starts_with("call ")
                && let Some(label) = external.get(id)
            {
                *row = format!("call {label}");
                continue;
            }
            if let Some((op, args)) = row.split_once(' ') {
                let line = &self.b.nodes[*id];
                let scope = line.global.as_deref().unwrap_or_default();
                let renamed = modules::ASM_OPERAND.replace_all(args, |m: &regex::Captures| {
                    let name = &m[0];
                    let upper = name.to_ascii_uppercase();
                    if let Some((label, _)) = labels.get(&upper) {
                        return label.clone();
                    }
                    if upper != "BYTE"
                        && !ember_asm::REGS.contains(&upper.as_str())
                        && let Some(key) = self.modules.asm_name(scope, name, line.span)
                        && let Some(label) = self.a.global_labels.get(&key)
                    {
                        return label.clone();
                    }
                    name.to_string()
                });
                *row = format!("{op} {renamed}")
            }
        }
        Ok((rows, written))
    }
}
