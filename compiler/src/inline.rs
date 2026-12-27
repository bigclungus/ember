//! Inline after specialization. Each expansion gets its own binding locations
//! in the caller's frame. The typed tree stays intact for the IDE.
use super::*;

fn known<'a>(b: &Build, a: &'a Analysis, id: Id) -> Option<&'a Function> {
    let n = &b.nodes[id];
    if a.bindings.contains_key(&id)
        || (!matches!(n.kind, "Name" | "Lambda") && !a.receivers.contains_key(&id))
    {
        return None;
    }
    a.functions.get(a.targets.get(&id).unwrap_or(&n.text))
}

// Enforce escape rules even for functions whose only callers use pointers.
// A switch, assignment or indirect argument is not a forwarding site.
pub fn validate(b: &Build, a: &Analysis) -> Result<Set<Id>> {
    let mut params = Set::new();
    let mut direct = Set::new();
    let mut required = Set::new();
    let mut edges: Map<Id, Vec<Id>> = Map::new();
    for f in a.functions.values() {
        let n = &b.nodes[f.node];
        if n.inline && b.nodes[n.last()].kind != "AsmBody" {
            for &p in &n.children[..n.children.len() - 1] {
                if !b.nodes[p].noinline && b.types[&b.nodes[p].declared].is("function") {
                    params.insert(p);
                }
            }
        }
        if !n.inline && !a.inline_inputs.contains_key(&f.node) {
            required.insert(f.node);
        }
    }
    if let Some(f) = a.functions.get(a.entry_name()) {
        required.insert(f.node);
    }
    for f in a.functions.values() {
        let mut pending = vec![b.nodes[f.node].last()];
        while let Some(id) = pending.pop() {
            let n = &b.nodes[id];
            if n.kind == "Lambda" {
                continue;
            }
            if n.kind == "Call" {
                direct.insert(n.x());
                if let Some(target) = known(b, a, n.x())
                    && b.nodes[target.node].inline
                {
                    edges.entry(f.node).or_default().push(target.node);
                }
            }
            pending.extend(&n.children);
        }
    }
    for (&id, &var) in &a.bindings {
        if id != var
            && params.contains(&var)
            && !direct.contains(&id)
            && !a.inline_inputs.contains_key(&id)
        {
            return Err(b.nodes[id].span.err(format!("Inline callback {} cannot escape. Call it directly, pass it to another inline callback parameter, or declare the parameter noinline",b.nodes[var].text)));
        }
    }
    for &id in a.types.keys() {
        if b.nodes[id].kind == "Name"
            && !direct.contains(&id)
            && !a.inline_inputs.contains_key(&id)
            && let Some(f) = known(b, a, id)
        {
            required.insert(f.node);
        }
    }
    fn visit(
        id: Id,
        b: &Build,
        edges: &Map<Id, Vec<Id>>,
        active: &mut Set<Id>,
        done: &mut Set<Id>,
    ) -> Result<()> {
        if done.contains(&id) {
            return Ok(());
        }
        if !active.insert(id) {
            return Err(b.nodes[id].span.err(format!(
                "Recursive inline cycle through {}. Remove inline from a function in this cycle",
                b.nodes[id].text
            )));
        }
        if active.len() > 64 {
            return Err(b.nodes[id].span.err("Inline nesting exceeds 64 calls"));
        }
        if let Some(children) = edges.get(&id) {
            for &child in children {
                visit(child, b, edges, active, done)?;
            }
        }
        active.shift_remove(&id);
        done.insert(id);
        Ok(())
    }
    let mut done = Set::new();
    for &id in edges.keys() {
        visit(id, b, &edges, &mut Set::new(), &mut done)?;
    }
    Ok(required)
}

// A callback carries its defining expansion while the compiler works.
// No closure object or extra frame is created on the target machine.
#[derive(Clone, Copy)]
struct Callback {
    function: Id,
    owner: usize,
}
#[derive(Clone, Copy)]
pub enum Dispatch {
    Inline(usize),
    Direct(Id),
    Assembly(Id),
}

#[derive(Default)]
pub struct Frame {
    pub function: Id,
    pub base: i32,
    pub variables: Map<Id, Id>,
    pub calls: Map<Id, Dispatch>,
    // Absolute FP offsets for calls that cannot take the final destination.
    pub scratch: Map<Id, i32>,
    callbacks: Map<Id, Callback>,
    pub lexical: Option<usize>,
    pub exit: String,
    pub depth: i32,
}
impl Frame {
    pub fn skip(&self, param: Id) -> bool {
        self.callbacks.contains_key(&param)
    }
}
#[derive(Default)]
pub struct Plan {
    pub frames: Vec<Frame>,
    pub slots: u32,
    pub locals: Vec<Id>,
}
impl Plan {
    fn callback(&self, mut ctx: usize, id: Id, b: &Build, a: &Analysis) -> Option<Callback> {
        if let Some(f) = known(b, a, id) {
            return Some(Callback {
                function: f.node,
                owner: ctx,
            });
        }
        let var = a.bindings.get(&id)?;
        loop {
            let frame = &self.frames[ctx];
            if let Some(c) = frame.callbacks.get(var) {
                return Some(*c);
            }
            ctx = frame.lexical?;
        }
    }
    pub fn binding(&self, mut ctx: usize, id: Id) -> Id {
        loop {
            let f = &self.frames[ctx];
            if let Some(&var) = f.variables.get(&id) {
                return var;
            }
            let Some(parent) = f.lexical else { return id };
            ctx = parent;
        }
    }
    pub fn build(
        b: &mut Build,
        a: &mut Analysis,
        original: &Map<String, Function>,
        root: &Function,
    ) -> Result<Self> {
        let mut plan = Self {
            slots: root.slots,
            ..Default::default()
        };
        plan.frames.push(Frame {
            function: root.node,
            ..Default::default()
        });
        plan.walk(0, b, a, original, 0)?;
        Ok(plan)
    }
    fn walk(
        &mut self,
        ctx: usize,
        b: &mut Build,
        a: &mut Analysis,
        original: &Map<String, Function>,
        depth: usize,
    ) -> Result<()> {
        let mut pending = vec![b.nodes[self.frames[ctx].function].last()];
        while let Some(id) = pending.pop() {
            let n = &b.nodes[id];
            if n.kind == "Lambda" {
                continue;
            }
            pending.extend(&n.children);
            if n.kind != "Call" {
                continue;
            }
            let callee = n.x();
            let callback = self.callback(ctx, callee, b, a);
            // The same inline parameter may resolve to an Ember constructor
            // in one expansion and an unknown pointer or raw ASM in another.
            if a.destinations.contains(&id)
                && !callback.is_some_and(|cb| a.producers.contains(&cb.function))
            {
                self.slots += b.types[&a.types[&id]].size;
                if self.slots > b.stack_bytes / 4 - 2 {
                    return Err(n.span.err(format!(
                        "Frame needs {} bytes including saved F and return PC, stack has {} bytes",
                        (self.slots + 2) * 4,
                        b.stack_bytes
                    )));
                }
                self.frames[ctx]
                    .scratch
                    .insert(id, -(self.slots as i32) * 4);
            }
            let Some(cb) = callback else {
                continue;
            };
            let def = &b.nodes[cb.function];
            let literal = a.inline_inputs.contains_key(&cb.function);
            if !def.inline && !literal {
                if a.bindings.contains_key(&callee) {
                    self.frames[ctx]
                        .calls
                        .insert(id, Dispatch::Direct(cb.function));
                }
                continue;
            }
            if b.nodes[def.last()].kind == "AsmBody" {
                self.frames[ctx]
                    .calls
                    .insert(id, Dispatch::Assembly(cb.function));
                continue;
            }
            if depth >= 64 || self.frames.len() > 8192 || b.nodes.len() > 300000 {
                return Err(n
                    .span
                    .err("Inline expansion limit exceeded. Check for recursive callbacks"));
            }
            let f = &original[&def.text];
            let mut frame = Frame {
                function: cb.function,
                base: -(self.slots as i32) * 4,
                lexical: literal.then_some(cb.owner),
                ..Default::default()
            };
            let implicit = a.receivers.contains_key(&callee) && b.nodes[callee].kind == "Field";
            for (&param, &arg) in def
                .children
                .iter()
                .skip(implicit as usize)
                .zip(&n.children[1..])
            {
                if a.inline_inputs.contains_key(&arg)
                    && let Some(c) = self.callback(ctx, arg, b, a)
                {
                    frame.callbacks.insert(param, c);
                }
            }
            self.slots += f.slots - frame.callbacks.len() as u32;
            if self.slots > b.stack_bytes / 4 - 2 {
                return Err(n.span.err(format!("Inlining {} needs a {} byte frame including saved F and PC, stack has {} bytes",def.text,(self.slots+2)*4,b.stack_bytes)));
            }
            for &v in &f.variables {
                // A statically known callback needs neither a spill slot nor
                // a debugger entry. Later variables and temps shift up one word.
                if frame.skip(v) {
                    frame.base += 4;
                    continue;
                }
                let mut var = a.variables[&v].clone();
                var.node = b.nodes.len();
                b.nodes.push(b.nodes[v].clone());
                var.offset += frame.base;
                var.from = 0;
                var.until = 0;
                frame.variables.insert(v, var.node);
                self.locals.push(var.node);
                a.types.insert(var.node, var.ty.clone());
                a.variables.insert(var.node, var);
            }
            let child = self.frames.len();
            self.frames[ctx].calls.insert(id, Dispatch::Inline(child));
            self.frames.push(frame);
            self.walk(child, b, a, original, depth + 1)?;
        }
        Ok(())
    }
}
