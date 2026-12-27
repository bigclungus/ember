use super::*;
use ember_compiler::Ty;
use serde_json::Value;

pub struct Frame {
    pub running: bool,
    pub finished: bool,
    pub status: String,
    pub pc: u32,
    pub sp: u32,
    pub regs: Vec<(&'static str, u32)>,
    pub cycles: u64,
    pub instructions: u64,
    pub location: Option<Location>,
    pub asm_line: Option<usize>,
    pub stack: Vec<Call>,
    pub statics: Vec<Variable>,
    pub hardware: Value,
    pub pictures: Vec<Picture>,
    cpu: Cpu,
    output: Arc<Output>,
}

pub struct Call {
    pub name: String,
    pub location: Option<Location>,
    pub locals: Vec<Variable>,
}

#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    pub ty: String,
    pub address: u32,
    pub bytes: u32,
    pub value: String,
    pub count: usize,
}

impl Frame {
    pub(super) fn new(output: Arc<Output>, cpu: Cpu) -> Self {
        let pc = cpu.pc;
        let sp = cpu.sp;
        Self {
            running: false,
            finished: false,
            status: String::new(),
            pc,
            sp,
            regs: vec![
                ("A", cpu.a),
                ("B", cpu.b),
                ("C", cpu.c),
                ("D", cpu.d),
                ("E", cpu.e),
                ("F", cpu.f),
                ("PC", pc),
                ("SP", sp),
                ("S", cpu.s),
                ("CAUSE", cpu.cause),
            ],
            cycles: 0,
            instructions: 0,
            location: output.at(pc).cloned(),
            asm_line: output.asm_line(pc),
            stack: vec![],
            statics: vec![],
            hardware: Value::Null,
            pictures: vec![],
            cpu,
            output,
        }
    }

    /// Read from the immutable display snapshot. Never pop a keyboard FIFO,
    /// advance device clocks, or execute workspace code during inspection.
    pub fn word(&self, address: u32) -> u32 {
        if let Some(values) = self.hardware.get("memory").and_then(Value::as_object)
            && !values.is_empty()
            && let Some(word) = values.get(&address.to_string()).and_then(Value::as_u64)
        {
            return word as u32;
        }
        self.cpu.memory.inspect(address).unwrap_or(0)
    }

    pub fn byte(&self, address: u32) -> u8 {
        (self.word(address & !3) >> ((address & 3) * 8)) as u8
    }

    pub fn top(&self) -> u32 {
        self.cpu.memory.top()
    }

    pub fn lookup(&self, input: &str) -> Option<u32> {
        let text = input.trim().to_ascii_uppercase();
        let n = if let Some(hex) = text.strip_prefix("0X") {
            u32::from_str_radix(hex, 16).ok()?
        } else if let Ok(n) = text.parse::<u32>() {
            n
        } else {
            *self.output.build.program.as_ref()?.symbols.get(&text)?
        };
        (n < self.top()).then_some(n)
    }

    pub(super) fn inspect(&mut self) {
        let build = &self.output.build;
        let Some(a) = &build.analysis else { return };
        let (mut pc, mut fp) = (self.pc, self.cpu.f);
        // A raw function, prologue or epilogue doesn't own a valid frame.
        // Guessing parent F here would display unrelated memory as locals.
        while self.stack.len() < 128 {
            let Some(f) = self.output.function(pc) else {
                break;
            };
            let node = &build.nodes[f.node];
            let mut call = Call {
                name: node.text.clone(),
                location: Some(
                    self.output
                        .at(pc)
                        .cloned()
                        .unwrap_or_else(|| self.output.source(node.span)),
                ),
                locals: Vec::new(),
            };
            if pc < f.frame
                || pc >= f.exit
                || node
                    .children
                    .last()
                    .is_some_and(|&id| build.nodes[id].kind == "AsmBody")
            {
                self.stack.push(call);
                break;
            }
            if fp < self.cpu.memory.stack_bottom() || fp > self.top() - 8 || fp % 4 != 0 {
                break;
            }
            let mut visible = indexmap::IndexMap::new();
            for id in &f.variables {
                let v = &a.variables[id];
                if v.from <= pc && pc < v.until {
                    visible.insert(build.nodes[v.node].text.as_str(), v);
                }
            }
            for (name, v) in visible {
                if let Some(at) = fp.checked_add_signed(v.offset) {
                    call.locals.push(self.variable(name, &v.ty, at));
                }
            }
            self.stack.push(call);
            let parent = self.word(fp);
            if parent <= fp {
                break;
            }
            // Saved PC points immediately after the CALL.
            let Some(site) = self.word(fp + 4).checked_sub(4) else {
                break;
            };
            pc = site;
            fp = parent;
        }
        for (name, &id) in &a.globals {
            if let Some(at) = self.lookup(name) {
                self.statics
                    .push(self.variable(name, &build.nodes[id].declared, at));
            }
        }
    }

    fn variable(&self, name: &str, ty: &str, address: u32) -> Variable {
        let t = self.output.build.types.0.get(ty);
        let (value, count) = if let Some(t) = t {
            self.describe(t, address)
        } else {
            ("Unknown type".into(), 0)
        };
        Variable {
            name: name.into(),
            ty: ty.into(),
            address,
            bytes: t.map_or(0, |t| t.bytes),
            value,
            count,
        }
    }

    fn describe(&self, t: &Ty, at: u32) -> (String, usize) {
        if at.checked_add(t.bytes).is_none_or(|end| end > self.top()) {
            return ("Outside memory".into(), 0);
        }
        if t.bytes != 0 && !t.packed && at % 4 != 0 {
            return ("Unaligned address".into(), 0);
        }
        let n = if t.packed {
            self.byte(at) as u32
        } else {
            self.word(at)
        };
        if t.record() {
            let tag = if let Some(niche) = &t.niche {
                niche.decode(n)
            } else if t.is("enum") {
                n
            } else {
                0
            };
            let Some(shape) = t.shapes.get(tag as usize) else {
                return (format!("Invalid tag {tag}"), 0);
            };
            let count = shape.fields.len();
            let value = if t.niche.is_some() {
                shape.name.clone()
            } else if t.is("enum") {
                format!("{} · tag {tag}", shape.name)
            } else if count == 0 {
                "unit".into()
            } else {
                format!("{count} fields")
            };
            return (value, count);
        }
        let value = match t.kind {
            "array" | "slice" => {
                let (base, count) = if t.is("slice") {
                    (n, self.word(at + 4))
                } else {
                    (at, t.length)
                };
                let element = &self.output.build.types[&t.element];
                if count != 0
                    && count
                        .checked_mul(element.bytes)
                        .and_then(|size| base.checked_add(size))
                        .is_none_or(|end| end > self.top())
                {
                    return (format!("{count} items outside memory"), 0);
                }
                let mut label = format!("{count} items @ {base}");
                if element.is("char") {
                    let chars: String = (0..count.min(64))
                        .map(|i| self.byte(base + i) as char)
                        .collect();
                    label = format!("{chars:?}{} · {label}", if count > 64 { "…" } else { "" });
                }
                return (label, count as usize);
            }
            "pointer" => return (format!("→ @{n}"), usize::from(t.element != "()")),
            "function" => self
                .output
                .function(n)
                .filter(|f| f.entry == n)
                .map_or_else(
                    || format!("fn @{n}"),
                    |f| self.output.build.nodes[f.node].text.clone(),
                ),
            "word" => format!("0x{n:08X}"),
            "int" => (n as i32).to_string(),
            "bool" => (n != 0).to_string(),
            "char" => format!("{:?} ({n})", n as u8 as char),
            "()" => "()".into(),
            _ => n.to_string(),
        };
        (value, 0)
    }
}

impl Variable {
    /// Lazy disclosure bounds the cost of inspecting large arrays or cycles.
    pub fn children(&self, frame: &Frame, start: usize) -> Vec<Variable> {
        if start >= self.count {
            return Vec::new();
        }
        let types = &frame.output.build.types;
        let t = &types[&self.ty];
        let at = self.address;
        let end = start.saturating_add(32).min(self.count);
        if t.record() {
            let tag = if let Some(niche) = &t.niche {
                let bits = if t.packed {
                    frame.byte(at) as u32
                } else {
                    frame.word(at)
                };
                niche.decode(bits) as usize
            } else if t.is("enum") {
                frame.word(at) as usize
            } else {
                0
            };
            t.shapes[tag].fields[start..end]
                .iter()
                .map(|field| frame.variable(&field.name, &field.ty, at + field.offset))
                .collect()
        } else if t.is("pointer") {
            vec![frame.variable(&format!("*{}", self.name), &t.element, frame.word(at))]
        } else {
            let base = if t.is("slice") { frame.word(at) } else { at };
            let stride = types[&t.element].bytes;
            (start..end)
                .map(|i| frame.variable(&format!("[{i}]"), &t.element, base + i as u32 * stride))
                .collect()
        }
    }
}

/// Evaluate on a separate, disconnected machine. The debugger can continue
/// running and the result is read while its synthetic entry frame is live.
pub(super) fn evaluate(output: Output) -> Result<String, String> {
    if let Some((loc, msg)) = output.diagnostics.first() {
        return Err(format!("{}:{}:{} {msg}", loc.path, loc.line, loc.col));
    }
    let analysis = output
        .build
        .analysis
        .as_ref()
        .ok_or("Missing expression analysis")?;
    let v = analysis
        .functions
        .get(analysis.entry_name())
        .and_then(|f| {
            f.variables
                .iter()
                .map(|id| &analysis.variables[id])
                .find(|v| output.build.nodes[v.node].text == "<value>")
        })
        .ok_or("Missing expression result")?
        .clone();
    let p = output.build.program.as_ref().ok_or("No expression image")?;
    let mut sim = Machine::new(&p.words, p.memory_bytes, p.stack_bytes, true, &Files::new())?;
    for steps in 0..100_000 {
        let pc = sim.cpu().pc;
        if pc == v.from {
            let at = sim
                .cpu()
                .f
                .checked_add_signed(v.offset)
                .ok_or("Invalid result location")?;
            let frame = Frame::new(Arc::new(output), sim.cpu().clone());
            let mut result = format!("{steps} instructions\n");
            let mut pending = vec![(0, frame.variable("result", &v.ty, at))];
            while let Some((depth, v)) = pending.pop() {
                result.push_str(&format!(
                    "{}{}: {} = {} · @{} ({} B)\n",
                    "  ".repeat(depth),
                    v.name,
                    v.ty,
                    v.value,
                    v.address,
                    v.bytes
                ));
                if result.len() >= 16_384 {
                    result.push_str("…");
                    break;
                }
                if depth < 6 {
                    pending.extend(
                        v.children(&frame, 0)
                            .into_iter()
                            .rev()
                            .map(|v| (depth + 1, v)),
                    );
                    if v.count > 32 {
                        result.push_str("  Showing first 32 elements\n");
                    }
                }
            }
            return Ok(result);
        }
        let code = sim.tick()?;
        if sim.cpu().parked {
            return Err("WFI cannot wake in an isolated expression".into());
        }
        if code != 1 {
            return Err(run::stop_reason(&output, sim.cpu().pc, code));
        }
    }
    Err("Expression exceeded 100,000 instructions".into())
}
