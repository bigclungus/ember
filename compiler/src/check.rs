use super::*;
mod infer;
mod methods;
mod templates;

fn pattern_fields<'a>(
    nodes: &[Node],
    pattern: Id,
    shape: &'a Shape,
) -> Result<Vec<(Id, &'a Member)>> {
    let mut fields = vec![];
    let pat = &nodes[pattern];
    if pat.form != shape.form {
        return Err(pat
            .span
            .err(format!("{} requires a {} pattern", pat.text, shape.form)));
    }
    let mut remaining: Map<_, _> = shape.fields.iter().map(|f| (f.name.as_str(), f)).collect();
    for &item in &pat.children {
        let field = &nodes[item];
        let f = remaining.shift_remove(field.text.as_str()).ok_or_else(|| {
            field.span.err(format!(
                "Unknown or duplicate field {} on {}",
                field.text, pat.text
            ))
        })?;
        fields.push((field.x(), f));
    }
    if !remaining.is_empty() {
        return Err(pat.span.err(format!(
            "Missing fields on {}: {}. Use _ to ignore a field",
            pat.text,
            remaining.into_keys().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(fields)
}

#[derive(Default, Serialize, Debug)]
pub struct Analysis {
    pub functions: Map<String, Function>,
    #[serde(skip)]
    pub(crate) standalone: Set<Id>,
    #[serde(skip)]
    pub(crate) inline_inputs: Map<Id, String>,
    #[serde(skip)]
    pub(crate) returns: Map<Id, Id>,
    pub templates: Map<String, Id>,
    pub records: Map<String, Id>,
    pub globals: Map<String, Id>,
    pub global_labels: Map<String, String>,
    pub types: Map<Id, String>,
    pub bindings: Map<Id, Id>,
    pub variables: Map<Id, Binding>,
    pub targets: Map<Id, String>,
    pub receivers: Map<Id, Id>,
    #[serde(skip)]
    pub borrowed: Map<Id, Option<i32>>,
    pub temps: Map<Id, i32>,
    // Byte offset from the matched pointer, before inline frame relocation.
    #[serde(skip)]
    pub(crate) projections: Map<Id, u32>,
    // Single-exit producers that can commit an aggregate to an arbitrary
    // address after evaluating all reads. Calls are resolved per expansion.
    #[serde(skip)]
    pub(crate) producers: Set<Id>,
    #[serde(skip)]
    pub(crate) destinations: Set<Id>,
    pub fields: Map<Id, Member>,
    pub tags: Map<Id, u32>,
    pub decay: Map<Id, u32>,
    pub helpers: Set<String>,
    pub literals: Map<Id, String>,
    pub panics: Map<Id, String>,
    pub limit: u32,
}
impl Analysis {
    pub fn entry_name(&self) -> &'static str {
        if self.functions.contains_key(PROBE) {
            PROBE
        } else {
            "main"
        }
    }
}
#[derive(Default, Serialize, Debug, Clone)]
pub struct Function {
    pub node: Id,
    pub label: String,
    pub template: Option<Id>,
    pub ty: String,
    pub depth: usize,
    pub sites: Vec<Id>,
    pub variables: Vec<Id>,
    pub slots: u32,
    pub entry: u32,
    pub frame: u32,
    pub exit: u32,
    pub end: u32,
}
#[derive(Serialize, Debug, Clone)]
pub struct Binding {
    pub node: Id,
    pub ty: String,
    pub scope: Id,
    pub offset: i32,
    pub from: u32,
    pub until: u32,
    pub previous: Option<Id>,
}
struct Checker<'a> {
    b: &'a mut Build,
    a: Analysis,
    root: Id,
    checked: Set<Id>,
    failed: Map<Id, Diagnostic>,
    methods: Map<String, Vec<Id>>,
    env: Vec<Map<String, Id>>,
    boundary: usize,
    lambda_parents: Map<Id, Id>,
    return_counts: Map<Id, usize>,
    loops: Vec<bool>,
    static_init: bool,
    current: String,
    instances: usize,
    depth: usize,
}
pub fn analyze(b: &mut Build, root: Id) -> Result<Analysis> {
    let mut c = Checker {
        b,
        a: Analysis::default(),
        root,
        checked: Set::new(),
        failed: Map::new(),
        methods: Map::new(),
        env: vec![],
        boundary: 0,
        lambda_parents: Map::new(),
        return_counts: Map::new(),
        loops: vec![],
        static_init: false,
        current: String::new(),
        instances: 0,
        depth: 0,
    };
    c.register_all(root)?;
    if c.b.library {
        c.check_statics(root);
    }
    // Specializations extend this list. Checking a body can also resolve
    // a later function if a call needs its inferred return type.
    let mut i = 0;
    while i < c.a.functions.len() && !c.b.full() {
        let name = c.a.functions.get_index(i).unwrap().0.clone();
        c.check_named(&name);
        i += 1;
    }
    templates::check(&mut c);
    c.b.checkpoint()?;
    Ok(c.a)
}
impl Checker<'_> {
    fn err(&self, id: Id, text: impl Into<String>) -> Diagnostic {
        self.b.nodes[id].span.err(text)
    }
    fn register(&mut self, node: Id, label: String, depth: usize, template: Option<Id>) {
        let n = &self.b.nodes[node];
        self.a.functions.insert(
            n.text.clone(),
            Function {
                node,
                label,
                depth,
                template,
                ..Default::default()
            },
        );
        if !n.declared.is_empty() {
            self.publish_signature(node);
        }
    }
    fn register_all(&mut self, root: Id) -> Result<()> {
        let mut addr = self.b.memory_bytes - self.b.stack_bytes;
        if let Some(base) = self.b.io_base {
            if base >= addr || base % 4 != 0 {
                return Err(self.err(root,"Board I/O base must be aligned and below the stack. Check Hardware and @!memory"));
            }
            addr = base;
        }
        let mut names = Set::<String>::new();
        for id in self.b.nodes[root].children.clone() {
            let n = self.b.nodes[id].clone();
            let name = n.text.clone();
            if n.kind == "TypeAlias" {
                self.a.types.insert(id, n.declared);
                continue;
            }
            if n.kind == "Function" && !n.owner.is_empty() {
                self.register_method(id)?;
            }
            if matches!(n.kind, "Struct" | "Enum") {
                self.a.records.insert(name, id);
                self.a.types.insert(id, n.declared);
                continue;
            }
            if !names.insert(name.to_ascii_uppercase()) {
                return Err(n.span.err(format!("Duplicate global {name}")));
            }
            match n.kind {
                "Function" => {
                    if n.type_params.is_empty() {
                        let label = if name.contains("::") || name == PROBE {
                            format!("__method_{id}")
                        } else {
                            format!("fn_{name}")
                        };
                        self.register(id, label, 0, None)
                    } else {
                        self.a.templates.insert(name, id);
                    }
                }
                "Static" => {
                    if !value(&n.declared) {
                        return Err(n.span.err("A static needs a value type"));
                    }
                    let label = if name.contains("::") {
                        format!("__global_{id}")
                    } else {
                        format!("__var_{name}")
                    };
                    self.a.global_labels.insert(name.clone(), label);
                    self.a.globals.insert(name, id);
                    self.a.types.insert(id, n.declared);
                }
                _ => return Err(self.err(id, "Expected a top-level declaration")),
            }
        }
        self.a.limit = addr & !3;
        if !self.b.library && !self.a.functions.contains_key(PROBE) {
            self.check_main(root)?;
        }
        Ok(())
    }
    fn check_main(&mut self, at: Id) -> Result<()> {
        let name = "main";
        if let Some(&id) = self.a.templates.get(name) {
            return Err(self.err(id, format!("{name} cannot be a generic entry point")));
        }
        let f = self
            .a
            .functions
            .get(name)
            .ok_or_else(|| self.err(at, format!("Missing function {name}")))?;
        let id = f.node;
        if self.b.nodes[id].declared.is_empty() {
            self.set_result(id, "()".into());
        }
        let n = &self.b.nodes[id];
        if n.children.len() != 1 || !matches!(n.declared.as_str(), "()" | "!") {
            return Err(n
                .span
                .err(format!("{name} must have no parameters and return ()")));
        }
        Ok(())
    }
    fn instantiate(&mut self, id: Id, map: &Map<String, String>) -> Result<Id> {
        if self.b.nodes.len() > 300000 {
            return Err(self.err(id, "Generic specialization limit exceeded"));
        }
        let mut n = self.b.nodes[id].clone();
        for c in &mut n.children {
            *c = self.instantiate(*c, map)?
        }
        for t in n
            .type_args
            .iter_mut()
            .chain(std::iter::once(&mut n.declared))
            .filter(|t| !t.is_empty())
        {
            *t = self.b.types.substitute(t, map, n.span)?;
            self.b.types.layout(t, n.span)?;
        }
        if !n.owner.is_empty() && !n.open_owner {
            n.owner = self.b.types.substitute(&n.owner, map, n.span)?;
            self.b.types.layout(&n.owner, n.span)?;
        }
        if !n.declared.is_empty() {
            n.annotation = n.declared.clone();
            match n.kind {
                "Cast" | "Sizeof" => n.text = n.declared.clone(),
                "Construct" => {
                    n.text = n.declared.clone();
                    if !n.value.is_empty() {
                        n.text += &format!("::{}", n.value)
                    }
                }
                _ => {}
            }
        }
        n.type_params.clear();
        self.b.nodes.push(n);
        Ok(self.b.nodes.len() - 1)
    }
    fn specialize(&mut self, id: Id, template: Id, args: Vec<String>) -> Result<String> {
        let n = self.b.nodes[id].clone();
        let params = &self.b.nodes[template].type_params;
        let op = self.b.nodes[template].text.clone();
        if args.is_empty() {
            return Err(n.span.err(format!(
                "Specify type arguments for {op}<{}>",
                params.join(", ")
            )));
        }
        if args.len() != params.len() {
            return Err(n.span.err(format!(
                "{op} expects {} type arguments, got {}",
                params.len(),
                args.len()
            )));
        }
        if args.iter().any(|a| !value(a)) {
            return Err(n.span.err("Type arguments must be value types"));
        }
        let map: Map<String, String> = params.iter().cloned().zip(args.iter().cloned()).collect();
        let def = &self.b.nodes[template];
        let name = if !def.owner.is_empty() {
            let owner = self.b.types.substitute(&def.owner, &map, n.span)?;
            if n.open_owner && !methods::overlaps(&self.b.types, &n.owner, &owner) {
                return Err(n.span.err(format!("Expected {}, got {owner}", n.owner)));
            }
            let mut key = format!("{owner}::{}", op.rsplit_once("::").unwrap().1);
            let method = &args[def.impl_params..];
            if !method.is_empty() {
                key.push_str(&format!("<{}>", method.join(", ")));
            }
            key
        } else {
            format!("{op}<{}>", args.join(", "))
        };
        if !self.a.functions.contains_key(&name) {
            let depth = self.a.functions.get(&self.current).map_or(0, |f| f.depth);
            if depth >= 64 || self.instances >= 512 {
                return Err(n.span.err(format!(
                    "Generic specialization limit exceeded in {op}. Check for expanding recursion."
                )));
            }

            let node = self.instantiate(template, &map)?;
            self.b.nodes[node].text = name.clone();
            self.register(
                node,
                format!(
                    "__mono_{}_{}",
                    self.instances,
                    op.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
                ),
                depth + 1,
                Some(template),
            );
            self.instances += 1;
        }
        self.a.functions[&name].sites.push(id);
        self.a.targets.insert(id, name.clone());
        self.function_type(&name, id)
    }

    // A reference needs a complete signature. For an inferred result, check
    // the body on first use, independently of the caller's locals and hints.
    fn function_type(&mut self, name: &str, at: Id) -> Result<String> {
        let f = &self.a.functions[name];
        if f.ty.is_empty() {
            if self.checked.contains(&f.node) && !self.failed.contains_key(&f.node) {
                return Err(self.err(at, format!("Cannot infer the return type of recursive function {name}. Add an explicit return type")));
            }
            let node = f.node;
            self.check_named(name);
            if let Some(e) = self.failed.get(&node) {
                return Err(e.clone());
            }
        }
        Ok(self.a.functions[name].ty.clone())
    }

    fn check_named(&mut self, name: &str) {
        let f = &self.a.functions[name];
        let id = f.node;
        if self.b.nodes[id].kind == "Lambda" || !self.checked.insert(id) {
            return;
        }
        let current = std::mem::replace(&mut self.current, name.into());
        let env = std::mem::take(&mut self.env);
        let boundary = std::mem::take(&mut self.boundary);
        let loops = std::mem::take(&mut self.loops);
        let was_static = std::mem::take(&mut self.static_init);
        if let Err(e) = self.check_function(id) {
            let e = self.report(e);
            self.failed.insert(id, e);
        }
        self.current = current;
        self.env = env;
        self.boundary = boundary;
        self.loops = loops;
        self.static_init = was_static;
    }

    fn report(&mut self, mut error: Diagnostic) -> Diagnostic {
        // A failed dependency can propagate through several callers.
        // Keep its original specialization context.
        if self
            .a
            .functions
            .get(&self.current)
            .is_some_and(|f| f.template.is_some())
            && !self
                .b
                .diagnostics
                .iter()
                .any(|d| d.at.start == error.at.start && d.reason == error.reason)
        {
            error.reason = format!("In {} · {}", self.current, error.reason);
        }
        self.b.report(error.clone());
        error
    }

    fn set_result(&mut self, id: Id, ret: String) {
        let n = &mut self.b.nodes[id];
        n.declared = ret.clone();
        n.annotation = ret;
        self.publish_signature(id);
    }

    fn publish_signature(&mut self, id: Id) {
        let n = &self.b.nodes[id];
        let args = n.children[..n.children.len() - 1]
            .iter()
            .map(|&p| self.b.nodes[p].declared.clone())
            .collect();
        let ty = self.b.types.signature(args, &n.declared);
        self.a.functions[&n.text].ty = ty.clone();
        self.a.types.insert(id, ty);
    }

    fn check_function(&mut self, id: Id) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let body = n.last();
        self.env = vec![Map::new()];
        if !self.b.library && n.text == self.a.entry_name() {
            self.check_statics(self.root);
        }
        let raw = self.b.nodes[body].kind == "AsmBody";
        for &id in &n.children[..n.children.len() - 1] {
            let p = self.b.nodes[id].clone();
            self.declare(id, &p.declared, body, raw.then_some(0))?;
        }
        if raw {
            return Ok(());
        }
        let tail = self.expr(body, body, &n.declared)?;
        // Explicit returns may already have supplied the first result type.
        let ret = self.b.nodes[id].declared.clone();
        if !ret.is_empty() {
            self.expect(body, &tail, &ret)?;
        }
        if n.declared.is_empty() {
            self.set_result(id, if ret.is_empty() { tail } else { ret });
        }
        if n.form == "deref" && !self.b.types[&self.b.nodes[id].declared].is("pointer") {
            return Err(n.span.err("@deref must return a pointer"));
        }
        self.allocate(body)
    }
    fn check_statics(&mut self, root: Id) {
        self.static_init = true;
        for g in self.a.globals.values().copied().collect::<Vec<_>>() {
            let global = self.b.nodes[g].clone();
            if let Err(e) = self.require(global.x(), root, &global.declared) {
                self.b.report(e);
                if self.b.full() {
                    break;
                }
            }
        }
        self.static_init = false;
    }
    fn allocate(&mut self, body: Id) -> Result<()> {
        let function = self.a.functions[&self.current].node;
        let mut tail = body;
        while self.b.nodes[tail].kind == "Block" && !self.b.nodes[tail].children.is_empty() {
            tail = self.b.nodes[tail].last();
        }
        // Only a final return or implicit tail may commit directly. Count
        // nonlocal returns against their lexical target, not the lambda.
        let explicit = self.a.returns.get(&tail) == Some(&function);
        let result = if explicit {
            self.b.nodes[tail].x()
        } else {
            tail
        };
        if self.return_counts.get(&function).copied().unwrap_or(0) == usize::from(explicit)
            && (explicit || self.b.types[&self.a.types[&body]].agg())
            && result != 0
            && self.can_commit(result)
        {
            self.a.producers.insert(function);
            self.a.destinations.insert(result);
        }
        self.allocate_expr(body)
    }

    fn can_commit(&self, id: Id) -> bool {
        let n = &self.b.nodes[id];
        let Some(ty) = self.a.types.get(&id) else {
            return false;
        };
        let t = &self.b.types[ty];
        if !t.agg() || t.size == 0 {
            return false;
        }
        match n.kind {
            "Call" => true,
            "Construct" | "Tuple" => {
                // Field and spill offsets are signed 16-bit immediates.
                !t.is("enum")
                    && !t.packed
                    && t.bytes <= i16::MAX as u32
                    && t.shapes[0].fields.iter().all(|f| {
                        let field = &self.b.types[&f.ty];
                        !field.agg() && field.size > 0
                    })
            }
            "Repeat" => !self.b.types[&t.element].agg(),
            _ => false,
        }
    }

    fn allocate_expr(&mut self, id: Id) -> Result<()> {
        let node = &self.b.nodes[id];
        if node.kind == "Lambda" {
            return Ok(());
        }
        if node.kind == "Assign" && self.can_commit(node.y()) {
            self.a.destinations.insert(node.y());
        }
        if matches!(
            node.kind,
            "Array" | "Repeat" | "Construct" | "Tuple" | "Call"
        ) && self.b.types[&self.a.types[&id]].agg()
            && !self.a.destinations.contains(&id)
            && !self.a.temps.contains_key(&id)
        {
            let offset = self.reserve(id, &self.a.types[&id].clone())?;
            self.a.temps.insert(id, offset);
        }
        for child in self.b.nodes[id].children.clone() {
            self.allocate_expr(child)?;
        }
        Ok(())
    }
    fn reserve(&mut self, id: Id, ty: &str) -> Result<i32> {
        let f = &mut self.a.functions[&self.current];
        f.slots += self.b.types[ty].size;
        if f.slots > self.b.stack_bytes / 4 - 2 {
            let required = (f.slots + 2) * 4;
            return Err(self.err(id, format!("Frame needs {required} bytes including saved F and return PC, stack has {} bytes",self.b.stack_bytes)));
        }
        Ok(-(f.slots as i32) * 4)
    }
    fn declare(&mut self, id: Id, ty: &str, scope: Id, offset: Option<i32>) -> Result<()> {
        let n = self.b.nodes[id].clone();
        let previous = self.env.last().unwrap().get(&n.text).copied();
        if previous.is_some() && !matches!(n.kind, "Let" | "LetName") {
            return Err(n.span.err(format!("Duplicate parameter {}", n.text)));
        }
        if !value(ty) {
            return Err(n.span.err("A variable must hold a value"));
        }
        let offset = if let Some(x) = offset {
            x
        } else {
            self.reserve(id, ty)?
        };
        self.env.last_mut().unwrap().insert(n.text, id);
        self.a.variables.insert(
            id,
            Binding {
                node: id,
                ty: ty.into(),
                scope,
                offset,
                from: 0,
                until: 0,
                previous,
            },
        );
        self.a.bindings.insert(id, id);
        self.a.types.insert(id, ty.into());
        self.a.functions[&self.current].variables.push(id);
        Ok(())
    }
    // Bind a field of the local copy or a pointer into the original value.
    // tuple fields are word-aligned, while array elements may be packed.
    fn bind_pattern(
        &mut self,
        id: Id,
        ty: &str,
        scope: Id,
        offset: i32,
        by_pointer: bool,
    ) -> Result<()> {
        let n = &self.b.nodes[id];
        if n.kind == "LetName" {
            if by_pointer {
                let ptr = self.b.types.ptr(ty);
                self.a.projections.insert(id, offset as u32);
                return self.declare(id, &ptr, scope, None);
            }
            return self.declare(id, ty, scope, Some(offset));
        }
        self.a.types.insert(id, ty.into());
        if n.kind == "Ignore" {
            return Ok(());
        }
        let t = &self.b.types[ty];
        let count = n.children.len();
        let array = n.kind == "ArrayPattern";
        let expected = if array {
            if !t.is("array") {
                return Err(n.span.err(format!(
                    "Expected a fixed-size array to destructure, got {ty}"
                )));
            }
            t.length as usize
        } else if t.is("tuple") || t.is("()") {
            t.args.len()
        } else {
            return Err(n
                .span
                .err(format!("Expected a tuple to destructure, got {ty}")));
        };
        if count != expected {
            let noun = if expected == 1 {
                "position"
            } else {
                "positions"
            };
            let hint = if count < expected {
                ". Use _ to skip a position"
            } else {
                ""
            };
            return Err(n.span.err(format!(
                "Destructuring {ty} needs {expected} {noun}, got {count}{hint}"
            )));
        }
        for (i, child) in n.children.clone().into_iter().enumerate() {
            let t = &self.b.types[ty];
            let (name, delta) = if array {
                (t.element.clone(), self.b.types[&t.element].bytes * i as u32)
            } else {
                let field = &t.shapes[0].fields[i];
                (field.ty.clone(), field.offset)
            };
            self.bind_pattern(child, &name, scope, offset + delta as i32, by_pointer)?;
        }
        Ok(())
    }
    fn bind_variant(
        &mut self,
        pattern: Id,
        shape: &Shape,
        scope: Id,
        offset: i32,
        by_pointer: bool,
    ) -> Result<()> {
        for (id, field) in pattern_fields(&self.b.nodes, pattern, shape)? {
            self.bind_pattern(
                id,
                &field.ty,
                scope,
                offset + field.offset as i32,
                by_pointer,
            )?;
        }
        Ok(())
    }

    fn find(&self, s: &str) -> Option<Id> {
        self.env[self.boundary..]
            .iter()
            .rev()
            .find_map(|scope| scope.get(s).copied())
    }
    fn lvalue(&self, id: Id) -> bool {
        let n = &self.b.nodes[id];
        let op = &n.text;
        match n.kind {
            "Index" => true,
            "Field" => self.a.fields.contains_key(&id),
            "Unary" => op == "*",
            "Name" => !n.absolute && self.find(op).is_some() || self.a.globals.contains_key(op),
            _ => false,
        }
    }
    fn expect(&self, id: Id, actual: &str, expected: &str) -> Result<()> {
        if actual != "!" && actual != expected {
            return Err(self.err(id, format!("Expected {expected}, got {actual}")));
        }
        Ok(())
    }
    fn switch_key(&mut self, arm: &Node, scope: Id, subject: &str, keyword: &str) -> Result<u32> {
        let t = &self.b.types[subject];
        let pattern = self.b.nodes[arm.x()].clone();
        if pattern.kind == "Bool" && t.is("bool") {
            self.require(arm.x(), scope, subject)?;
            return Ok(u32::from(pattern.text == "true"));
        }
        if pattern.kind == "Bind"
            || t.is("bool")
            || pattern.kind == "Bool"
            || t.is("char") != (pattern.kind == "Char")
        {
            let need = if t.is("bool") {
                "true or false"
            } else if t.is("char") {
                "a character literal"
            } else {
                "an integer literal"
            };
            return Err(arm.span.err(format!(
                "{keyword} on {subject} expects {need} or _, got {}",
                arm.text
            )));
        }
        if pattern.kind == "Unary" && !t.is("int") {
            return Err(pattern.span.err(format!(
                "Negative {keyword} case is not valid for {subject}"
            )));
        }
        self.require(arm.x(), scope, subject)?;
        let key = match pattern.kind {
            "Char" => pattern.value.as_bytes()[0] as u32,
            "Unary" => self.b.nodes[pattern.x()].num().wrapping_neg(),
            _ => pattern.num(),
        };
        Ok(key)
    }
    fn require(&mut self, id: Id, scope: Id, ty: &str) -> Result<()> {
        let t = self.expr(id, scope, ty)?;
        self.expect(id, &t, ty)
    }
    fn expr(&mut self, id: Id, scope: Id, hint: &str) -> Result<String> {
        if self.depth > 200 {
            return Err(self.err(id, "Expression too deep"));
        }
        self.depth += 1;
        let r = self.inner(id, scope, hint);
        self.depth -= 1;
        r
    }
    // A noncapturing lambda is a function with its own stack frame. Check
    // it immediately, since the surrounding expression may need its result.
    // Mark literal callbacks before generic inference can visit their bodies.
    fn mark_callbacks(&mut self, def: Id, args: &[Id], skip: usize) {
        let f = &self.b.nodes[def];
        if !f.inline || self.b.nodes[f.last()].kind == "AsmBody" {
            return;
        }
        let label = f
            .text
            .rsplit("::")
            .next()
            .unwrap()
            .split('<')
            .next()
            .unwrap();
        for (&param, &arg) in f.children[..f.children.len() - 1]
            .iter()
            .skip(skip)
            .zip(args)
        {
            let p = &self.b.nodes[param];
            if !p.noinline && self.b.types[&p.declared].is("function") {
                self.a.inline_inputs.insert(arg, label.to_string());
            }
        }
    }
    fn lambda(&mut self, id: Id, hint: &Ty) -> Result<String> {
        // A generic callback may have concrete inputs but an unknown
        // result. Infer that result from the body just like a free lambda.
        let mut hint = hint.clone();
        if hint.is("function") && self.b.types[&hint.result].symbolic {
            hint.result.clear();
        }
        let mut n = self.b.nodes[id].clone();
        if n.kind == "Block" {
            n.form = "";
            self.b.nodes.push(n.clone());
            n.kind = "Lambda";
            n.children = vec![self.b.nodes.len() - 1];
            n.form = "implicit";
        }
        if n.form == "implicit" {
            match hint.args.len() {
                0 => (),
                1 => {
                    let param = self.b.nodes.len();
                    self.b.nodes.push(Node {
                        kind: "Parameter",
                        text: "it".into(),
                        span: Span {
                            end: n.span.start + 1,
                            ..n.span
                        },
                        ..Default::default()
                    });
                    n.children.insert(0, param);
                }
                _ => return Err(n.span.err(
                    "Name the lambda parameters before ->. Implicit it needs exactly one parameter",
                )),
            }
        }
        let (&body, params) = n.children.split_last().unwrap();
        if hint.is("function") && hint.args.len() != params.len() {
            return Err(n.span.err(format!(
                "Expected {} lambda parameter(s), got {}",
                hint.args.len(),
                params.len()
            )));
        }
        let mut args = vec![];
        for (i, &p) in params.iter().enumerate() {
            let arg = &mut self.b.nodes[p];
            if arg.declared.is_empty() {
                arg.declared = hint
                    .args
                    .get(i)
                    .filter(|t| !self.b.types[t].symbolic)
                    .cloned()
                    .ok_or_else(|| {
                        arg.span.err(format!(
                        "Cannot infer type of {}. Annotate the parameter or the function pointer",
                        arg.text
                    ))
                    })?;
            } else if let Some(expected) = hint.args.get(i)
                && !self.b.types[expected].symbolic
                && expected != &arg.declared
            {
                return Err(arg
                    .span
                    .err(format!("Expected {expected}, got {}", arg.declared)));
            }
            args.push(arg.declared.clone());
        }
        let name = format!("<lambda {id}>");
        n.text = name.clone();
        n.declared = hint.result.clone();
        self.b.nodes[id] = n.clone();
        let depth = self.a.functions.get(&self.current).map_or(0, |f| f.depth);
        self.a.functions.insert(
            name.clone(),
            Function {
                node: id,
                label: format!("__lambda_{id}"),
                depth,
                ..Default::default()
            },
        );
        let outer = std::mem::replace(&mut self.current, name.clone());
        let loops = std::mem::take(&mut self.loops);
        let was_static = std::mem::take(&mut self.static_init);
        let boundary = self.boundary;
        let frames = self.env.len();
        if self.a.inline_inputs.contains_key(&id) {
            self.lambda_parents
                .insert(id, self.a.functions[&outer].node);
        } else {
            self.boundary = frames;
        }
        self.env.push(Map::new());
        let checked = (|| -> Result<String> {
            for (&p, ty) in params.iter().zip(&args) {
                self.declare(p, ty, body, None)?;
            }
            let tail = self.expr(body, body, &hint.result)?;
            let mut ret = self.b.nodes[id].declared.clone();
            if ret.is_empty() {
                ret = tail
            } else {
                self.expect(body, &tail, &ret)?
            }
            self.b.nodes[id].declared = ret.clone();
            self.allocate(body)?;

            Ok(ret)
        })();
        self.env.truncate(frames);
        self.boundary = boundary;
        self.static_init = was_static;
        self.loops = loops;
        self.current = outer;
        let ret = checked?;
        let ty = self.b.types.signature(args, &ret);
        self.a.functions[&name].ty = ty.clone();
        self.a.types.insert(id, ty.clone());
        Ok(ty)
    }

    // A visible item is a fallback for an unqualified value name.
    // Do this after local bindings are known, including inside generic instances.
    fn resolve_value(&mut self, id: Id) -> Result<()> {
        if self.b.nodes[id].kind != "Name" {
            return Ok(());
        }
        if let Some(global) = self.b.nodes[id].global.take() {
            let local = &self.b.nodes[id].text;
            if !self.env.iter().any(|e| e.contains_key(local)) {
                self.b.nodes[id].text = global;
                self.b.nodes[id].absolute = true;
            }
        }
        let n = &self.b.nodes[id];
        if let Some(reason) = self.b.ambiguous_globs.get(&n.text)
            && (n.absolute || self.find(&n.text).is_none())
        {
            return Err(n.span.err(reason.clone()));
        }
        Ok(())
    }

    fn inner(&mut self, id: Id, scope: Id, hint: &str) -> Result<String> {
        self.resolve_value(id)?;
        self.resolve_associated(id)?;
        if matches!(self.b.nodes[id].kind, "Call" | "Assign" | "Unary") {
            self.resolve_value(self.b.nodes[id].x())?;
            self.resolve_associated(self.b.nodes[id].x())?;
        }
        let n = self.b.nodes[id].clone();
        let op = n.text.as_str();
        let (x, y, z) = (n.x(), n.y(), n.z());
        let left = self.b.nodes[x].clone();
        let hint_ty = self.b.types.0.get(hint).cloned().unwrap_or_default();
        if n.kind == "Lambda"
            || n.kind == "Block" && n.form == "expression" && hint_ty.is("function")
        {
            return self.lambda(id, &hint_ty);
        }
        if n.kind == "Name"
            && !n.absolute
            && self.boundary != 0
            && self.find(op).is_none()
            && self.env[..self.boundary].iter().any(|e| e.contains_key(op))
        {
            return Err(n.span.err(format!(
                "Lambda cannot capture local {op}. Only a lambda passed directly to an inline callback can capture. Pass {op} explicitly for a stored or noinline callback"
            )));
        }
        if self.static_init
            && !matches!(
                n.kind,
                "Construct"
                    | "Tuple"
                    | "Array"
                    | "Repeat"
                    | "Sizeof"
                    | "Unit"
                    | "Number"
                    | "Char"
                    | "Bool"
                    | "String"
                    | "Name"
                    | "Unary"
                    | "Cast"
            )
        {
            return Err(n.span.err("A static initializer must be constant"));
        }
        let mut result = String::from("()");
        match n.kind {
            "Asm" => {
                let mut seen = Set::new();
                for &arg in &n.children[..n.children.len() - 1] {
                    let a = self.b.nodes[arg].clone();
                    if !seen.insert(a.text.clone()) {
                        return Err(a
                            .span
                            .err(format!("Duplicate asm input register {}", a.text)));
                    }
                    let ty = self.expr(a.x(), scope, "")?;
                    if self.b.types[&ty].size != 1 || self.b.types[&ty].agg() {
                        return Err(a
                            .span
                            .err(format!("An asm input must fit in one register. Got {ty}")));
                    }
                    self.a.types.insert(arg, ty);
                }
                if !op.is_empty() {
                    result = "Uint".into()
                }
            }
            "Block" => {
                self.env.push(Map::new());
                let mut first = None;
                for &child in &n.children {
                    let (frames, loops) = (self.env.len(), self.loops.len());
                    match self.expr(child, id, if child == n.last() { hint } else { "" }) {
                        Ok(t) => {
                            if result != "!" {
                                result = t
                            }
                        }
                        Err(e) => {
                            self.env.truncate(frames);
                            self.loops.truncate(loops);
                            let e = self.report(e);
                            if self.b.nodes[child].kind == "Let" {
                                // Preserve shadowing, but reuse the original error
                                // instead of claiming a failed binding is unknown.
                                for name in self.b.let_bindings(child) {
                                    self.env
                                        .last_mut()
                                        .unwrap()
                                        .insert(self.b.nodes[name].text.clone(), name);
                                    self.failed.insert(name, e.clone());
                                }
                            }
                            first.get_or_insert(e);
                            if self.b.full() {
                                break;
                            }
                        }
                    }
                }
                self.env.pop();
                if let Some(e) = first {
                    return Err(e);
                }
            }
            "Sizeof" => result = "Uint".into(),
            "Number" => {
                result = if hint_ty.accepts_integer_literal() {
                    hint
                } else {
                    "Uint"
                }
                .into();
                if ember_asm::number(op).is_err()
                    || n.num()
                        > match result.as_str() {
                            "Byte" => 255,
                            "Int" => 0x7fffffff,
                            _ => u32::MAX,
                        }
                {
                    return Err(n.span.err(format!("Integer out of range for {result}")));
                }
            }
            "Char" => result = "Char".into(),
            "Bool" => result = "Bool".into(),
            "String" => {
                result = if hint_ty.is("array") {
                    if n.value.is_empty() {
                        return Err(n.span.err("An empty string requires a slice"));
                    }
                    self.b.types.array("Char", n.value.len() as u32)
                } else {
                    self.b.types.slice("Char")
                };
                if !self.static_init || !hint_ty.is("array") {
                    self.a
                        .literals
                        .insert(id, format!("__str_{}", self.a.literals.len()));
                }
            }
            "Name" => {
                let binding = if n.absolute { None } else { self.find(op) };
                result = if let Some(&template) =
                    self.a.templates.get(op).filter(|_| binding.is_none())
                {
                    let args = if n.type_args.is_empty() || !n.owner.is_empty() {
                        self.infer_function(id, template, scope, hint, None)?
                    } else {
                        n.type_args.clone()
                    };
                    self.specialize(id, template, args)?
                } else if !n.type_args.is_empty() {
                    return Err(n.span.err(format!("{op} is not a generic function")));
                } else if let Some(var) = binding {
                    if let Some(e) = self.failed.get(&var) {
                        return Err(e.clone());
                    }
                    self.a.bindings.insert(id, var);
                    self.a.variables[&var].ty.clone()
                } else if let Some(&g) = self.a.globals.get(op) {
                    if self.static_init {
                        return Err(n.span.err("A static cannot read another variable"));
                    }
                    self.b.nodes[g].declared.clone()
                } else if self.a.functions.contains_key(op) {
                    self.function_type(op, id)?
                } else if op == "heap" {
                    self.a.helpers.insert(op.into());
                    let bytes = self.b.types.slice("Byte");
                    self.b.types.signature(vec![], &bytes)
                } else {
                    return Err(n.span.err(format!("Unknown variable {op}")));
                };
            }
            "Let" => {
                let t = self.expr(x, scope, &n.declared)?;
                if !n.declared.is_empty() {
                    self.expect(x, &t, &n.declared)?
                }
                if op == PROBE && !value(&t) {
                    return Err(self.err(id, "Choose an expression that returns a value"));
                }
                // Reserve the local once. Its initializer can share the slot.
                let offset = if y == 0 {
                    self.declare(id, &t, scope, None)?;
                    self.a.variables[&id].offset
                } else {
                    let offset = self.reserve(id, &t)?;
                    self.bind_pattern(y, &t, scope, offset, false)?;
                    self.a.temps.insert(id, offset);
                    self.a.types.insert(id, t.clone());
                    offset
                };
                if matches!(left.kind, "Construct" | "Tuple" | "Array" | "Repeat")
                    || (left.kind == "Call" && self.b.types[&t].agg())
                {
                    self.a.temps.insert(x, offset);
                }
                return Ok(result);
            }
            "Discard" => {
                if self.expr(x, scope, "")? == "!" {
                    result = "!".into()
                }
            }
            "Return" => {
                let mut target = self.a.functions[&self.current].node;
                if op.is_empty() {
                    while let Some(&parent) = self.lambda_parents.get(&target) {
                        target = parent
                    }
                } else {
                    loop {
                        if self.a.inline_inputs.get(&target) == Some(&n.text) {
                            break;
                        }
                        let Some(&parent) = self.lambda_parents.get(&target) else {
                            return Err(n.span.err(format!(
                                "return@{op} needs an enclosing inline callback passed to {op}"
                            )));
                        };
                        target = parent;
                    }
                }
                self.a.returns.insert(id, target);
                *self.return_counts.entry(target).or_default() += 1;
                let ret = self.b.nodes[target].declared.clone();
                if ret == "!" {
                    return Err(n.span.err("A diverging function cannot return"));
                }
                let t = if x != 0 {
                    self.expr(x, scope, &ret)?
                } else {
                    "()".into()
                };
                if ret.is_empty() && t != "!" {
                    self.b.nodes[target].declared = t;
                } else {
                    self.expect(id, &t, &ret)?;
                }
                result = "!".into()
            }
            "Call" => {
                let name = left.text.as_str();
                let unknown = left.kind == "Name"
                    && (left.absolute || self.find(name).is_none())
                    && !self.a.functions.contains_key(name)
                    && !self.a.templates.contains_key(name)
                    && !self.a.globals.contains_key(name)
                    && name != "heap";
                if unknown && matches!(name, "assert" | "panic") && left.type_args.is_empty() {
                    let assertion = name == "assert";
                    let mut args = vec![];
                    if assertion {
                        if n.children.len() != 3 {
                            return Err(n.span.err("Use assert(condition: Bool, message: &Char)"));
                        }
                        self.require(y, scope, "Bool")?;
                        args.push("Bool".into());
                    } else if n.children.len() > 2 {
                        return Err(n.span.err("Use panic() or panic(message: &Char)"));
                    }
                    let message = if assertion { z } else { y };
                    let mut reason = String::new();
                    if message != 0 {
                        let ty = self.b.types.slice("Char");
                        if self.b.nodes[message].kind == "String" {
                            // Keep literal messages in debug metadata only.
                            reason = self.b.nodes[message].value.clone();
                            self.a.types.insert(message, ty.clone());
                        } else {
                            self.require(message, scope, &ty)?;
                        }
                        args.push(ty);
                    }
                    if assertion && reason.is_empty() {
                        reason = "Assertion failed".into();
                    }
                    self.a.panics.insert(id, reason);
                    result = if assertion { "()" } else { "!" }.into();
                    self.a
                        .types
                        .insert(x, self.b.types.signature(args, &result));
                } else {
                    if unknown {
                        return Err(left.span.err(format!("Unknown function {name}")));
                    }
                    let callee = if let Some(template) = self.implicit_template(&left) {
                        let args =
                            self.infer_function(x, template, scope, hint, Some(&n.children[1..]))?;
                        let ty = self.specialize(x, template, args)?;
                        self.a.types.insert(x, ty.clone());
                        ty
                    } else {
                        match self.method(x, scope, hint, &n.children[1..])? {
                            Some(ty) => ty,
                            None => self.expr(x, scope, "")?,
                        }
                    };
                    let implicit = self.a.receivers.contains_key(&x) as usize;
                    if !self.a.bindings.contains_key(&x)
                        && (left.kind == "Name" || implicit == 1)
                        && let Some(def) = self
                            .a
                            .functions
                            .get(self.a.targets.get(&x).unwrap_or(&left.text))
                    {
                        self.mark_callbacks(def.node, &n.children[1..], implicit);
                    }
                    let f = self.b.types[&callee].clone();
                    if !f.is("function") {
                        return Err(left.span.err("Expected a function"));
                    }
                    if f.args.len() + 1 != n.children.len() + implicit {
                        return Err(n.span.err(format!(
                            "{name} expects {} arguments",
                            f.args.len() - implicit
                        )));
                    }
                    if n.form == "trailing"
                        && !f
                            .args
                            .last()
                            .is_some_and(|t| self.b.types[t].is("function"))
                    {
                        return Err(n
                            .span
                            .err("Trailing lambda requires a final function pointer parameter"));
                    }
                    // Type::method(value, ...) borrows the first argument
                    // exactly when the declared parameter is implicit self.
                    // Ordinary *T parameters continue to require explicit &.
                    let explicit = left.kind == "Name"
                        && !left.owner.is_empty()
                        && self
                            .a
                            .functions
                            .get(self.a.targets.get(&x).map_or(name, String::as_str))
                            .is_some_and(|fun| {
                                let p = &self.b.nodes[self.b.nodes[fun.node].x()];
                                p.kind == "Parameter" && p.text == "self"
                            });
                    for (&arg, want) in n.children[1..]
                        .iter()
                        .zip(f.args.into_iter().skip(implicit))
                    {
                        let actual = self.argument(arg, scope, &want)?;
                        if arg == y && explicit && self.b.types[&want].element == actual {
                            self.borrow_receiver(x, arg, &actual)?;
                            continue;
                        }
                        self.expect(arg, &actual, &want)?;
                    }
                    result = f.result;
                }
            }
            "If" => {
                self.require(x, scope, "Bool")?;
                let a = self.expr(y, scope, hint)?;
                let b = if z != 0 {
                    self.expr(
                        z,
                        scope,
                        if hint.is_empty() && a != "!" {
                            &a
                        } else {
                            hint
                        },
                    )?
                } else {
                    "()".into()
                };
                result = if a == "!" { b.clone() } else { a };
                self.expect(if z != 0 { z } else { y }, &b, &result)?;
            }
            "Loop" | "While" => {
                if y != 0 {
                    self.require(x, scope, "Bool")?
                }
                self.loops.push(false);
                self.expr(n.last(), scope, "")?;
                if !self.loops.pop().unwrap() && y == 0 {
                    result = "!".into()
                }
            }
            "Break" | "Continue" => {
                let Some(last) = self.loops.last_mut() else {
                    return Err(n.span.err(format!("{} outside a loop", n.kind)));
                };
                if n.kind == "Break" {
                    *last = true
                }
                result = "!".into()
            }
            "Assign" => {
                if left.kind != "Field" && !self.lvalue(x) {
                    return Err(left.span.err("Expected a variable, index or dereference"));
                }
                let ty = self.expr(x, scope, "")?;
                if left.kind == "Field" && !self.a.fields.contains_key(&x) {
                    return Err(left.span.err(format!("Field {} is read only", left.text)));
                }
                self.require(y, scope, &ty)?;
            }
            "Cast" => {
                result = n.declared.clone();
                let target = self.b.types[&result].clone();
                let from = self.expr(x, scope, "")?;
                let t = &self.b.types[&from];
                if !t.cast(&target) {
                    let advice=match (t.kind,target.kind){
 _ if from==result=>" Remove the redundant cast.".into(),
 ("pointer","slice") if self.b.types[&t.element].is("array")&&self.b.types[&t.element].element==target.element=>" An array pointer converts implicitly where this slice is expected. Remove the cast.".into(),
 ("pointer","slice")=>" A raw pointer has no slice length.".into(),
 ("array"|"slice","pointer")=>format!(" Use .ptr for a pointer to the first element (*{}).",t.element),
 ("slice","slice")=>" Convert the elements individually.".into(),
 ("array","slice") if t.element==target.element=>" Use a range such as array[..] to create a slice.".into(),
 (_,"pointer") if t.accepts_integer_literal()||t.narrow()=>" Only Uint can be used as a numeric address.".into(),
 ("pointer",_) if target.accepts_integer_literal()||target.narrow()=>" A raw address can only be converted directly to Uint.".into(),
 _=>String::new()};
                    return Err(n
                        .span
                        .err(format!("Cannot cast {from} to {result}.{advice}")));
                }
                if self.static_init && t.is("array") && left.kind != "Name" {
                    return Err(n
                        .span
                        .err("Give the array storage before taking its address"));
                }
            }
            "Unary" if self.static_init && op == "&" => {
                // Resolve storage directly. Evaluating the Name would instead
                // try to read a variable, which is not a constant expression.
                if left.kind != "Name" || !left.type_args.is_empty() {
                    return Err(left
                        .span
                        .err("Expected the name of a static after & in a static initializer"));
                }
                let Some(&global) = self.a.globals.get(&left.text) else {
                    return Err(left
                        .span
                        .err(format!("Expected a static variable, got {}", left.text)));
                };
                let ty = self.b.nodes[global].declared.clone();
                self.a.types.insert(x, ty.clone());
                result = self.b.types.ptr(&ty);
            }
            "Unary" => {
                if self.static_init && op != "-" {
                    return Err(n.span.err("Expected a constant"));
                }
                if op == "-" && left.kind == "Number" && left.num() == 2147483648 {
                    self.a.types.insert(x, "Uint".into());
                    result = "Int".into()
                } else {
                    let t = self.expr(
                        x,
                        scope,
                        match op {
                            "-" => "Int",
                            "&" if hint_ty.is("pointer") => &hint_ty.element,
                            _ => "",
                        },
                    )?;
                    result = match op {
                        "*" => {
                            if self.b.types[&t].is("pointer") {
                                self.b.types[&t].element.clone()
                            } else if let Some(call) = self.deref_call(x, scope, n.span)? {
                                self.b.nodes[id].children[0] = call;
                                self.b.types[&self.a.types[&call]].element.clone()
                            } else {
                                return Err(left
                                    .span
                                    .err("Expected a pointer or a type with @deref"));
                            }
                        }
                        "&" => {
                            if left.kind == "Range" {
                                return Err(n.span.err(
                                    "A range already produces a slice. Remove the leading &",
                                ));
                            }
                            if !self.lvalue(x) && !matches!(left.kind, "Array" | "Repeat") {
                                return Err(n.span.err("Expected an addressable value"));
                            }
                            self.b.types.ptr(&t)
                        }
                        _ => {
                            self.expect(x, &t, if op == "!" { "Bool" } else { "Int" })?;
                            t
                        }
                    }
                }
            }
            "Array" | "Repeat" => {
                let elem = self.expr(x, scope, &hint_ty.element)?;
                let count = if n.kind == "Repeat" {
                    n.num()
                } else {
                    n.children.len() as u32
                };
                if !value(&elem) || count.saturating_mul(self.b.types[&elem].bytes) > STACK_TOP {
                    return Err(n.span.err("Invalid array size"));
                }
                for &child in &n.children[1..] {
                    self.require(child, scope, &elem)?
                }
                result = self.b.types.array(&elem, count)
            }
            "Construct" => {
                result = self.infer_record(&n, scope, hint)?;
                let t = &self.b.types[&result];
                let shape = t
                    .shapes
                    .iter()
                    .find(|s| !t.is("enum") || s.name == n.value)
                    .ok_or_else(|| n.span.err(format!("Unknown variant {op}")))?;
                if shape.form != n.form {
                    return Err(n
                        .span
                        .err(format!("{op} requires {} construction", shape.form)));
                }
                if let Some(tag) = shape.tag {
                    // Payloads occupy the entire value. Only empty variants
                    // need an explicit representation written by the constructor.
                    let bits = match &t.niche {
                        None => Some(tag),
                        Some(niche) => niche
                            .empty
                            .iter()
                            .find(|(_, index)| *index == tag)
                            .map(|p| p.0),
                    };
                    if let Some(bits) = bits {
                        self.a.tags.insert(id, bits);
                    }
                }
                let mut missing: Map<_, _> = shape
                    .fields
                    .iter()
                    .map(|f| (f.name.clone(), f.clone()))
                    .collect();
                for &init in &n.children {
                    let arg = &self.b.nodes[init];
                    let f = missing.shift_remove(&arg.text).ok_or_else(|| {
                        arg.span
                            .err(format!("Unknown or duplicate field {} on {op}", arg.text))
                    })?;
                    self.a.fields.insert(init, f.clone());
                    self.a.types.insert(init, f.ty.clone());
                    let expr = arg.x();
                    let actual = self.argument(expr, scope, &f.ty)?;
                    self.expect(expr, &actual, &f.ty)?;
                }
                if !missing.is_empty() {
                    return Err(n.span.err(format!(
                        "Missing fields on {op}: {}",
                        missing.into_keys().collect::<Vec<_>>().join(", ")
                    )));
                }
            }
            "Tuple" => {
                let mut items = vec![];
                for (i, &v) in n.children.iter().enumerate() {
                    let t = self.expr(v, scope, hint_ty.args.get(i).map_or("", String::as_str))?;
                    if !value(&t) {
                        return Err(n.span.err("Expected a value in each tuple position"));
                    }
                    items.push(t);
                }
                result = self.b.types.tuple(items)
            }
            "Switch" | "Match" => {
                let matching = n.kind == "Match";
                let keyword = if matching { "match" } else { "switch" };
                let let_else = n.form == "letElse";
                let mut outer_bindings = None;
                let input = self.expr(x, scope, "")?;
                let by_pointer = matching && self.b.types[&input].is("pointer");
                let t = self.b.types.switch_subject(&input).clone();
                let subject = t.name.clone();
                let is_enum = t.is("enum");
                let boolean = matching && t.is("bool");
                if !is_enum && !boolean && !t.accepts_integer_literal() && !t.is("char") {
                    let extra = if matching { "Bool, " } else { "" };
                    return Err(left.span.err(format!(
                        "Expected an enum, a pointer to an enum, {extra}Uint, Int, Word, Byte or Char, got {subject}"
                    )));
                }
                let payload_offset = if t.niche.is_some() { 0 } else { 4 };
                let base = if t.base.is_empty() { &subject } else { &t.base };
                let mut remaining: Map<_, _> = t
                    .shapes
                    .into_iter()
                    .map(|s| (format!("{base}::{}", s.name), s))
                    .collect();
                // Only pointer matches retain the address. Switch keeps its
                // original snapshot behavior even for pointer subjects.
                if is_enum {
                    let off = self.reserve(id, if by_pointer { &input } else { &subject })?;
                    self.a.temps.insert(id, off);
                }
                let mut seen = Set::new();
                let mut fallback = false;
                result = "!".into();
                for &aid in &n.children[1..] {
                    let arm = self.b.nodes[aid].clone();
                    if !arm.owner.is_empty()
                        && !methods::overlaps(&self.b.types, &arm.owner, &subject)
                    {
                        return Err(arm
                            .span
                            .err(format!("{keyword} on {subject} cannot match {}", arm.owner)));
                    }
                    if fallback
                        || boolean && seen.len() == 2
                        || is_enum && remaining.is_empty() && !matches!(n.form, "letElse" | "ifLet")
                    {
                        return Err(arm
                            .span
                            .err(format!("Unreachable {keyword} arm {}", arm.text)));
                    }
                    fallback = arm.text == "_";
                    let mut selected = None;
                    let binding = if !is_enum {
                        if self.b.nodes[arm.x()].kind == "VariantPattern" {
                            return Err(arm
                                .span
                                .err(format!("Expected an enum for {}, got {subject}", arm.text)));
                        }
                        if !fallback {
                            let key = self.switch_key(&arm, scope, &subject, keyword)?;
                            if !seen.insert(key) {
                                return Err(self.b.nodes[arm.x()]
                                    .span
                                    .err(format!("Duplicate {keyword} case {}", arm.text)));
                            }
                            self.a.tags.insert(aid, key);
                        }
                        None
                    } else if fallback {
                        remaining.clear();
                        (!matching).then(|| (subject.clone(), self.a.temps[&id]))
                    } else {
                        if !matches!(self.b.nodes[arm.x()].kind, "Bind" | "VariantPattern") {
                            return Err(arm.span.err(format!(
                                "{keyword} on {subject} expects a variant or _, got {}",
                                arm.text
                            )));
                        }
                        let mut s = remaining.shift_remove(&arm.text).ok_or_else(|| {
                            arm.span.err(format!(
                                "Unknown or duplicate variant {} for {subject}",
                                arm.text
                            ))
                        })?;
                        self.a.tags.insert(aid, s.tag.take().unwrap());
                        if matching {
                            selected = Some(s);
                            None
                        } else {
                            let name = format!("{subject}::{}", s.name);
                            if !self.b.types.0.contains_key(&name) {
                                self.b.types.named(&name, "struct");
                                self.b.types.0[&name].shapes.push(s);
                                self.b.types.layout(&name, arm.span)?;
                            }
                            Some((name, self.a.temps[&id] + payload_offset))
                        }
                    };
                    self.env.push(Map::new());
                    if let Some(shape) = selected {
                        let offset = if by_pointer { 0 } else { self.a.temps[&id] };
                        self.bind_variant(
                            arm.x(),
                            &shape,
                            if let_else { scope } else { aid },
                            offset,
                            by_pointer,
                        )?;
                    }
                    if let Some((ty, offset)) = binding {
                        self.declare(arm.x(), &ty, aid, Some(offset))?;
                    }
                    let actual = self.expr(
                        arm.y(),
                        aid,
                        if hint.is_empty() && result != "!" {
                            &result
                        } else {
                            hint
                        },
                    )?;
                    self.a.types.insert(aid, actual.clone());
                    if let_else && fallback && actual != "!" {
                        return Err(self.err(arm.y(), "The else block of let else must diverge (return, break, continue or panic)",));
                    }
                    if result == "!" {
                        result = actual
                    } else {
                        self.expect(arm.y(), &actual, &result)?
                    }
                    let bindings = self.env.pop().unwrap();
                    if let_else && !fallback {
                        outer_bindings = Some(bindings)
                    }
                }
                if let Some(names) = outer_bindings {
                    for (name, var) in names {
                        let previous = self.env.last_mut().unwrap().insert(name, var);
                        self.a.variables[&var].previous = previous;
                    }
                }
                if !is_enum && !fallback && !(boolean && seen.len() == 2) {
                    return Err(n
                        .span
                        .err(format!("{keyword} on {subject} needs a final _ -> ... arm")));
                }
                if !remaining.is_empty() {
                    return Err(n.span.err(format!(
                        "Missing {keyword} arms: {}",
                        remaining.into_keys().collect::<Vec<_>>().join(", ")
                    )));
                }
            }
            "Field" => {
                if !n.type_args.is_empty() {
                    return Err(n
                        .field
                        .unwrap_or(n.span)
                        .err(format!("Expected a generic method call for {op}")));
                }
                self.member_base(id, scope, false)?;
                let name = self.a.types[&self.b.nodes[id].x()].clone();
                let t = &self.b.types[&name];
                let t = if t.is("pointer") && self.b.types[&t.element].record() {
                    &self.b.types[&t.element]
                } else {
                    t
                };
                if let Some(f) = t
                    .shapes
                    .first()
                    .filter(|_| !t.is("enum"))
                    .and_then(|s| s.fields.iter().find(|f| f.name == op))
                {
                    result = f.ty.clone();
                    self.a.fields.insert(id, f.clone());
                } else if matches!(t.kind, "slice" | "array") && matches!(op, "size" | "ptr") {
                    result = if op == "size" {
                        "Uint".into()
                    } else {
                        self.b.types.ptr(&t.element.clone())
                    }
                } else {
                    let subject = if left.kind == "Name" {
                        format!("Value `{}`", left.text)
                    } else {
                        "Value".into()
                    };
                    let advice = match t.kind {
                        "slice" | "array" => " Available fields: `size`, `ptr`.".into(),
                        "enum" => " Use switch to narrow the variant.".into(),
                        _ if t.shapes.first().is_some_and(|s| !s.fields.is_empty()) => format!(
                            " Available fields: {}.",
                            t.shapes[0]
                                .fields
                                .iter()
                                .map(|f| f.name.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        _ => String::new(),
                    };
                    return Err(n.field.unwrap().err(format!(
                        "{subject} of type `{name}` has no field named `{op}`.{advice}"
                    )));
                }
            }
            "Index" | "Range" => {
                let name = self.expr(x, scope, "")?;
                let t = self.b.types[&name].clone();
                if n.kind == "Range" && t.is("pointer") {
                    return Err(left.span.err("Cannot slice a raw pointer without a size"));
                }
                if !matches!(t.kind, "array" | "slice" | "pointer") {
                    return Err(left.span.err("Expected an array, slice or pointer"));
                }
                self.require(y, scope, "Uint")?;
                if z != 0 {
                    self.require(z, scope, "Uint")?
                }
                let num = |i: Id| (self.b.nodes[i].kind == "Number").then(|| self.b.nodes[i].num());
                if let Some(lo) = num(y)
                    && (t.is("array") && (lo > t.length || lo == t.length && n.kind == "Index")
                        || num(z).is_some_and(|hi| lo > hi))
                {
                    return Err(self.err(y, "Index or range out of bounds"));
                }
                if t.is("array") && num(z).is_some_and(|hi| hi > t.length) {
                    return Err(self.err(z, "Range out of bounds"));
                }
                result = if n.kind == "Index" {
                    t.element
                } else {
                    self.b.types.slice(&t.element)
                }
            }
            "Binary" => {
                let shift = matches!(op, "<<" | ">>");
                let add = matches!(op, "+" | "-");
                let right_first =
                    left.kind == "Number" && self.b.nodes[y].kind != "Number" && !shift;
                let h = if hint_ty.accepts_integer_literal() {
                    hint
                } else {
                    ""
                };
                let (a, b) = if right_first {
                    let b = self.expr(y, scope, h)?;
                    (self.expr(x, scope, &b)?, b)
                } else {
                    let a = self.expr(x, scope, h)?;
                    let b = self.expr(
                        y,
                        scope,
                        if shift || add && self.b.types[&a].is("pointer") {
                            "Uint"
                        } else {
                            &a
                        },
                    )?;
                    (a, b)
                };
                let t = &self.b.types[&a];
                if matches!(op, "&&" | "||") {
                    self.expect(x, &a, "Bool")?;
                    self.expect(y, &b, "Bool")?;
                    result = "Bool".into()
                } else if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
                    if t.is("word") && !matches!(op, "==" | "!=") {
                        return Err(left
                            .span
                            .err("Cast Word to Uint or Int before comparing order"));
                    }
                    let equality = matches!(op, "==" | "!=");
                    let comparable = match t.kind {
                        "enum" => equality && t.shapes.iter().all(|s| s.fields.is_empty()),
                        "function" | "bool" => equality,
                        _ => !t.agg(),
                    };
                    if t.size != 1 || !comparable {
                        return Err(left.span.err(format!("Cannot compare {a}")));
                    }
                    self.expect(y, &b, &a)?;
                    result = "Bool".into()
                } else if add && t.is("pointer") {
                    self.expect(y, &b, "Uint")?;
                    result = a
                } else {
                    if t.is("word") {
                        if !shift && !matches!(op, "&" | "|" | "^") {
                            return Err(n.span.err(format!(
                                "Cannot use {op} on Word. Cast to Uint or Int for arithmetic"
                            )));
                        }
                    } else if !t.numeric() {
                        return Err(left.span.err("Expected an integer"));
                    }
                    self.expect(y, &b, if shift { "Uint" } else { &a })?;
                    result = a
                }
            }
            "Unit" => {}
            _ => return Err(n.span.err(format!("Unexpected expression {}", n.kind))),
        }
        self.b.types.layout(&result, n.span)?;
        Ok(self.coerce(id, result, hint))
    }

    fn coerce(&mut self, id: Id, mut result: String, hint: &str) -> String {
        let t = &self.b.types[&result];
        if t.is("pointer")
            && let Some(hint_ty) = self.b.types.0.get(hint).filter(|ty| ty.is("slice"))
        {
            let inner = &self.b.types[&t.element];
            if inner.is("array") && hint_ty.element == inner.element {
                self.a.decay.insert(id, inner.length);
                result = hint.into()
            }
        }
        self.a.types.insert(id, result.clone());
        result
    }
}
