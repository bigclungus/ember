use super::*;
#[derive(Clone, Serialize, Default, Debug)]
pub struct Member {
    pub name: String,
    pub ty: String,
    pub offset: u32,
}
#[derive(Clone, Serialize, Default, Debug)]
pub struct Shape {
    pub name: String,
    pub form: &'static str,
    pub fields: Vec<Member>,
    pub tag: Option<u32>,
}
#[derive(Clone, Serialize, Default, Debug)]
pub struct Ty {
    pub name: String,
    pub kind: &'static str,
    pub bytes: u32,
    pub size: u32,
    pub packed: bool,
    pub element: String,
    pub length: u32,
    pub args: Vec<String>,
    pub result: String,
    pub params: Vec<String>,
    pub base: String,
    pub shapes: Vec<Shape>,
    pub symbolic: bool,
    pub ready: bool,
}
const PRIMITIVES: &[(&str, &str)] = &[
    ("Uint", "uint"),
    ("Int", "int"),
    ("Word", "word"),
    ("Byte", "byte"),
    ("Char", "char"),
    ("Bool", "bool"),
];

pub(crate) fn primitive(name: &str) -> bool {
    PRIMITIVES.iter().any(|&(n, _)| name == n)
}

impl Ty {
    // Components of the written type, excluding fields of named records.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.args
            .iter()
            .chain([&self.element, &self.result])
            .filter(|x| !x.is_empty())
            .map(String::as_str)
    }
    pub fn is(&self, k: &str) -> bool {
        self.kind == k
    }
    pub(crate) fn require_pointee(&self, at: Span, operation: &str) -> Result<()> {
        if self.is("pointer") && self.element == "()" {
            return Err(at.err(format!(
                "Cannot {operation} an opaque pointer (*()). Cast it to a typed pointer first"
            )));
        }
        Ok(())
    }
    pub fn numeric(&self) -> bool {
        matches!(self.kind, "int" | "uint" | "byte")
    }
    pub fn accepts_integer_literal(&self) -> bool {
        self.numeric() || self.is("word")
    }
    pub fn narrow(&self) -> bool {
        matches!(self.kind, "byte" | "char" | "bool")
    }
    pub fn record(&self) -> bool {
        matches!(self.kind, "tuple" | "struct" | "enum")
    }
    pub fn agg(&self) -> bool {
        self.record() || self.is("array")
    }
    pub fn cast(&self, to: &Ty) -> bool {
        match self.kind {
            "word" => matches!(to.kind, "uint" | "int" | "byte" | "bool"),
            "uint" | "int" | "byte" | "bool" if to.is("word") => true,
            "pointer" => matches!(to.kind, "uint" | "pointer"),
            "slice" | "array" => to.is("pointer") && self.element == to.element,
            "bool" => matches!(to.kind, "uint" | "int" | "byte"),
            "char" => matches!(to.kind, "byte" | "uint" | "int"),
            "byte" | "int" | "uint" => {
                self.name != to.name
                    && (to.numeric() || to.narrow() || self.is("uint") && to.is("pointer"))
            }
            _ => false,
        }
    }
}
#[derive(Serialize)]
pub struct Types(pub Map<String, Ty>);
impl std::ops::Index<&str> for Types {
    type Output = Ty;
    fn index(&self, k: &str) -> &Ty {
        &self.0[k]
    }
}
pub fn value(s: &str) -> bool {
    // Unit has one value and zero bytes. Only ! and unresolved types lack values.
    !matches!(s, "!" | "")
}
impl Default for Types {
    fn default() -> Self {
        let mut ts = Self(Map::new());
        for (name, k) in PRIMITIVES.iter().copied().chain([("()", "()"), ("!", "!")]) {
            let mut t = Ty {
                name: name.into(),
                kind: k,
                ready: true,
                ..Default::default()
            };
            t.packed = t.narrow();
            t.size = u32::from(!matches!(name, "()" | "!"));
            t.bytes = if t.packed { 1 } else { t.size * 4 };
            ts.add(t);
        }
        ts
    }
}
impl Types {
    /// Switch auto-dereferences exactly one pointer to an enum. Keep the
    /// original binding's type intact outside the arm-local snapshot.
    pub(crate) fn switch_subject(&self, name: &str) -> &Ty {
        let ty = &self[name];
        if ty.is("pointer") && self[&ty.element].is("enum") {
            &self[&ty.element]
        } else {
            ty
        }
    }

    fn add(&mut self, t: Ty) -> String {
        let key = t.name.clone();
        self.0.entry(key.clone()).or_insert(t);
        key
    }
    pub fn named(&mut self, name: &str, kind: &'static str) {
        self.add(Ty {
            name: name.into(),
            kind,
            symbolic: kind == "parameter",
            ..Default::default()
        });
    }
    pub fn ptr(&mut self, element: &str) -> String {
        self.wrap("pointer", element, 0)
    }
    pub fn slice(&mut self, element: &str) -> String {
        self.wrap("slice", element, 0)
    }
    pub fn array(&mut self, element: &str, n: u32) -> String {
        self.wrap("array", element, n)
    }
    fn wrap(&mut self, kind: &'static str, element: &str, length: u32) -> String {
        let (name, size) = match kind {
            "slice" if element.starts_with('&') => (format!("& {element}"), 2),
            "slice" => (format!("&{element}"), 2),
            "array" => (format!("&{length} {element}"), 0),
            _ => (format!("*{element}"), 1),
        };
        self.add(Ty {
            name,
            kind,
            element: element.into(),
            length,
            bytes: size * 4,
            size,
            ready: size > 0,
            symbolic: self[element].symbolic,
            ..Default::default()
        })
    }
    pub fn signature(&mut self, args: Vec<String>, result: &str) -> String {
        self.add(Ty {
            name: format!("({}) -> {result}", args.join(", ")),
            kind: "function",
            size: 1,
            bytes: 4,
            ready: true,
            symbolic: args.iter().any(|a| self[a].symbolic) || self[result].symbolic,
            args,
            result: result.into(),
            ..Default::default()
        })
    }
    pub fn apply(&mut self, base: &str, args: Vec<String>) -> String {
        if args.is_empty() {
            return base.to_string();
        }
        self.add(Ty {
            name: format!("{base}<{}>", args.join(", ")),
            base: base.into(),
            kind: self[base].kind,
            symbolic: args.iter().any(|a| self[a].symbolic),
            args,
            ..Default::default()
        })
    }
    pub fn tuple(&mut self, args: Vec<String>) -> String {
        let fields = args
            .iter()
            .enumerate()
            .map(|(i, t)| Member {
                name: i.to_string(),
                ty: t.clone(),
                offset: 0,
            })
            .collect();
        self.add(Ty {
            name: format!(
                "({}{})",
                args.join(", "),
                if args.len() == 1 { "," } else { "" }
            ),
            kind: "tuple",
            symbolic: args.iter().any(|a| self[a].symbolic),
            args,
            shapes: vec![Shape {
                form: "tuple",
                fields,
                ..Default::default()
            }],
            ..Default::default()
        })
    }
    pub fn parameters_in(&self, name: &str, found: &mut Set<String>) {
        let t = &self[name];
        if t.is("parameter") {
            found.insert(name.into());
            return;
        }
        for sub in t.parts() {
            self.parameters_in(sub, found);
        }
    }

    pub fn substitute(
        &mut self,
        name: &str,
        map: &Map<String, String>,
        at: Span,
    ) -> Result<String> {
        if let Some(v) = map.get(name) {
            return Ok(v.clone());
        }
        // Partial substitutions keep unbound parameters and unapplied
        // constructor names intact until their use site supplies evidence.
        if name.is_empty()
            || !self[name].symbolic
            || self[name].is("parameter")
            || !self[name].params.is_empty()
        {
            return Ok(name.into());
        }
        let t = self[name].clone();
        let args = t
            .args
            .iter()
            .map(|a| self.substitute(a, map, at))
            .collect::<Result<Vec<_>>>()?;
        if args.iter().map(String::len).sum::<usize>() > 4096 {
            return Err(at.err("Generic function type grows too large"));
        }
        let result = match t.kind {
            "tuple" => self.tuple(args),
            "function" => {
                let r = self.substitute(&t.result, map, at)?;
                self.signature(args, &r)
            }
            "pointer" | "slice" | "array" => {
                let e = self.substitute(&t.element, map, at)?;
                self.wrap(t.kind, &e, t.length)
            }
            _ => self.apply(&t.base, args),
        };
        Ok(result)
    }
    pub fn layout(&mut self, name: &str, at: Span) -> Result<()> {
        self.size_of(name, at, &mut vec![])?;
        // Substitution can introduce a record inside a pointer, slice or
        // signature without visiting a corresponding named type in the source.
        // These wrappers already know their size, but field lookup still needs
        // the instantiated layout of each component.
        let mut pending: Vec<_> = self[name].parts().map(str::to_owned).collect();
        while let Some(part) = pending.pop() {
            self.size_of(&part, at, &mut vec![])?;
            pending.extend(self[&part].parts().map(str::to_owned));
        }
        Ok(())
    }
    fn size_of(&mut self, name: &str, at: Span, path: &mut Vec<String>) -> Result<u32> {
        if self[name].ready || self[name].symbolic {
            return Ok(self[name].bytes);
        }
        if path.iter().any(|s| s == name) || path.len() >= 64 {
            return Err(at.err(format!(
                "Recursive value type {name} needs a pointer or slice"
            )));
        }
        path.push(name.into());
        let mut t = self[name].clone();
        if t.is("array") {
            let b = self.size_of(&t.element, at, path)?;
            t.bytes = b.saturating_mul(t.length);
            t.packed = self[&t.element].packed;
        } else {
            if !t.base.is_empty() {
                let base = self[&t.base].clone();
                let map = base
                    .params
                    .into_iter()
                    .zip(t.args.iter().cloned())
                    .collect();
                t.shapes = base.shapes;
                for shape in &mut t.shapes {
                    for f in &mut shape.fields {
                        f.ty = self.substitute(&f.ty, &map, at)?;
                    }
                }
            }
            for shape in &mut t.shapes {
                let mut bytes = if shape.tag.is_some() { 4 } else { 0 };
                for f in &mut shape.fields {
                    f.offset = bytes;
                    self.size_of(&f.ty, at, path)?;
                    bytes += self[&f.ty].size * 4;
                }
                t.bytes = t.bytes.max(bytes);
            }
        }
        if t.bytes > STACK_TOP {
            return Err(at.err(if t.is("array") {
                "Array does not fit in memory".into()
            } else {
                format!("{name} does not fit in memory")
            }));
        }
        t.size = t.bytes.div_ceil(4);
        t.ready = true;
        let bytes = t.bytes;
        self.0.insert(name.into(), t);
        path.pop();
        Ok(bytes)
    }
}
