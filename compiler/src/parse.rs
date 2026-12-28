use super::*;
use ember_asm::number;
mod invalid;
struct Parser<'a> {
    b: &'a mut Build,
    tokens: Vec<Token>,
    i: usize,
    records: Set<String>,
    aliases: Map<String, Vec<Token>>,
    resolved: Map<String, Id>,
    resolving: Set<String>,
    variants: Map<String, &'static str>,
    params: Vec<String>,
    owner: Option<String>,
    edits: Option<&'a mut Vec<(Span, String)>>,
    layouts: Vec<(String, Span)>,
    depth: usize,
    condition: bool,
    modules: Option<&'a modules::Modules>,
}
pub fn parse(
    b: &mut Build,
    edits: Option<&mut Vec<(Span, String)>>,
    expression: Option<&str>,
    mut modules: Option<&mut modules::Modules>,
) -> Result<Id> {
    let tokens = if let Some(m) = &mut modules {
        m.tokens(b)?
    } else {
        b.tokens.clone()
    };
    let mut records = Set::new();
    let mut aliases = Map::new();
    let mut variants = Map::new();
    for (index, pair) in tokens.windows(2).enumerate() {
        if matches!(pair[0].text.as_str(), "struct" | "enum" | "typealias")
            && pair[1].kind == "identifier"
        {
            let id = &pair[1];
            if !records.insert(id.path().to_owned()) {
                return Err(id.span.err(format!("Duplicate type {}", id.text)));
            }
            if pair[0].text == "typealias" {
                let end = tokens[index..]
                    .iter()
                    .position(|t| t.text == ";")
                    .ok_or_else(|| id.span.err("Expected ; after type alias"))?;
                let mut body = tokens[index..=index + end].to_vec();
                body.push(tokens.last().unwrap().clone());
                aliases.insert(id.path().to_owned(), body);
                continue;
            }
            // Distinguish enum constructors from associated functions even
            // when the enum appears after the first call.
            if pair[0].text == "enum" {
                let mut depth = 0usize;
                let mut next = false;
                for pair in tokens[index + 2..].windows(2) {
                    let t = &pair[0];
                    if next && t.kind == "identifier" {
                        let form = match pair[1].text.as_str() {
                            "{" => "fields",
                            "(" => "tuple",
                            _ => "unit",
                        };
                        variants.insert(format!("{}::{}", id.path(), t.text), form);
                    }
                    next = false;
                    match t.text.as_str() {
                        "{" | "(" | "[" | "<" => {
                            depth += 1;
                            next = depth == 1 && t.text == "{";
                        }
                        "}" | ")" | "]" | ">" | ">>" => {
                            depth = depth.saturating_sub(if t.text == ">>" { 2 } else { 1 });
                            if depth == 0 && t.text == "}" {
                                break;
                            }
                        }
                        "," if depth == 1 => next = true,
                        _ => {}
                    }
                }
            }
            b.types.named(
                id.path(),
                if pair[0].text == "enum" {
                    "enum"
                } else {
                    "struct"
                },
            );
        }
    }
    let mut p = Parser {
        b,
        tokens,
        i: 0,
        records,
        aliases,
        resolved: Map::new(),
        resolving: Set::new(),
        variants,
        params: vec![],
        owner: None,
        edits,
        layouts: vec![],
        depth: 0,
        condition: false,
        modules: modules.as_deref(),
    };
    for name in p.aliases.keys().cloned().collect::<Vec<_>>() {
        p.resolve_alias(&name)?;
    }
    p.program(expression)
}
impl Parser<'_> {
    fn peek(&self) -> &Token {
        &self.tokens[self.i]
    }
    fn at(&self) -> Span {
        self.peek().span
    }
    fn text(&self) -> &str {
        &self.peek().text
    }
    fn next(&mut self) -> Token {
        let t = self.peek().clone();
        self.i += 1;
        t
    }
    fn eat(&mut self, s: &str) -> bool {
        if self.text() == s {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn expected(&self, s: &str) -> Diagnostic {
        self.at().err(format!(
            "Expected {s}, found {}",
            if self.text().is_empty() {
                "end of file"
            } else {
                self.text()
            }
        ))
    }
    fn need(&mut self, s: &str) -> Result<()> {
        if self.eat(s) {
            Ok(())
        } else {
            Err(self.expected(s))
        }
    }
    fn name(&mut self) -> Result<String> {
        if self.peek().kind == "identifier" {
            Ok(self.next().text)
        } else {
            Err(self.expected("an identifier"))
        }
    }
    fn global_name(&mut self) -> Result<String> {
        let name = self.name()?;
        Ok(self.tokens[self.i - 1].global.clone().unwrap_or(name))
    }
    fn count(&mut self) -> Result<u32> {
        let t = self.peek();
        let n = number(&t.text).unwrap_or(0);
        if t.kind != "number" || n == 0 || n > STACK_TOP {
            return Err(t
                .span
                .err(format!("Array length must be 1 through {STACK_TOP}")));
        }
        self.i += 1;
        Ok(n)
    }
    fn angle(&mut self) -> Result<()> {
        if matches!(self.text(), ">>" | ">=") {
            let mut t = self.peek().clone();
            t.text.remove(0);
            t.span.start += 1;
            t.span.col += 1;
            self.tokens[self.i].text = ">".into();
            self.tokens[self.i].span.end -= 1;
            self.tokens.insert(self.i + 1, t);
        }
        self.need(">")
    }
    fn parameters(&mut self) -> Result<Vec<String>> {
        if self.eat("<") {
            loop {
                let at = self.at();
                let k = self.name()?;
                if self.params.contains(&k) {
                    return Err(at.err(format!("Duplicate type parameter {k}")));
                }
                if self.records.contains(&k) {
                    return Err(at.err(format!("Type parameter conflicts with {k}")));
                }
                self.b.types.named(&k, "parameter");
                self.params.push(k);
                if !self.eat(",") {
                    break;
                }
            }
            self.angle()?;
        }
        Ok(self.params.clone())
    }
    fn type_args(&mut self) -> Result<Vec<String>> {
        let mut args = vec![];
        if self.eat("<") {
            if self.text() == ">" {
                return Err(self.expected("a type argument"));
            }
            loop {
                if self.peek().kind == "identifier"
                    && !self.params.iter().any(|p| p == self.text())
                    && !self.records.contains(self.peek().path())
                    && !(self.text() == "Self" && self.owner.is_some())
                {
                    return Err(self
                        .at()
                        .err(format!("Unknown type argument {}", self.text())));
                }
                args.push(self.ty()?);
                if !self.eat(",") {
                    break;
                }
            }
            self.angle()?;
        }
        Ok(args)
    }
    // Parse each RHS in its defining module and parameter scope. Dependencies
    // may be declared later, but no alias may depend on itself.
    fn resolve_alias(&mut self, name: &str) -> Result<Id> {
        if let Some(&id) = self.resolved.get(name) {
            return Ok(id);
        }
        if !self.resolving.insert(name.into()) {
            return Err(self.at().err(format!("Cyclic type alias {name}")));
        }
        let tokens = std::mem::replace(&mut self.tokens, self.aliases[name].clone());
        let pos = std::mem::replace(&mut self.i, 2);
        let outer = std::mem::take(&mut self.params);
        let at = self.tokens[0].span;
        let params = self.parameters()?;
        self.need("=")?;
        let target = self.ty()?;
        self.terminator()?;
        if target.len() > 4096 {
            return Err(at.err("Expanded type alias is too large"));
        }
        self.check_parameters(&params, &target, at)?;
        let id = self.node(at, "TypeAlias", name, vec![]);
        self.b.nodes[id].type_params = params;
        self.declare(id, target);
        self.params = outer;
        self.tokens = tokens;
        self.i = pos;
        self.resolving.shift_remove(name);
        self.resolved.insert(name.into(), id);
        Ok(id)
    }

    fn check_parameters(&self, params: &[String], ty: &str, at: Span) -> Result<()> {
        let mut found = Set::new();
        self.b.types.parameters_in(ty, &mut found);
        for p in params {
            if !found.contains(p) {
                return Err(at.err(format!("Unused type parameter {p} in {ty}")));
            }
        }
        Ok(())
    }

    fn named(&mut self, name: &str, at: Span) -> Result<String> {
        let args = self.type_args()?;
        if args.iter().any(|a| !value(a)) {
            return Err(at.err("Expected a value type argument"));
        }
        let t = if self.aliases.contains_key(name) {
            let id = self.resolve_alias(name)?;
            let alias = &self.b.nodes[id];
            if args.len() != alias.type_params.len() {
                return Err(at.err(format!(
                    "{name} expects {} type arguments, got {}",
                    alias.type_params.len(),
                    args.len()
                )));
            }
            let bindings = alias.type_params.iter().cloned().zip(args).collect();
            self.b.types.substitute(&alias.declared, &bindings, at)?
        } else {
            self.b.types.apply(name, args)
        };
        if t.len() > 4096 {
            return Err(at.err("Expanded type is too large"));
        }
        self.layouts.push((t.clone(), at));
        Ok(t)
    }
    fn ty(&mut self) -> Result<String> {
        self.enter()?;
        let r = self.type_inner();
        self.depth -= 1;
        r
    }
    fn enter(&mut self) -> Result<()> {
        if self.depth >= 128 {
            return Err(self.at().err("Nesting too deep"));
        }
        self.depth += 1;
        Ok(())
    }
    fn type_inner(&mut self) -> Result<String> {
        let at = self.at();
        if self.eat("!") {
            return Ok("!".into());
        }
        if self.eat("(") {
            let mut args = vec![];
            while self.text() != ")" {
                args.push(self.ty()?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(")")?;
            if args.iter().any(|a| !value(a)) {
                return Err(at.err("Expected value types"));
            }
            if self.eat("->") {
                let ret = self.ty()?;
                return Ok(self.b.types.signature(args, &ret));
            }
            if args.is_empty() {
                return Ok("()".into());
            }
            if args.len() == 1 && self.tokens[self.i - 2].text != "," {
                return Ok(args.remove(0));
            }
            if args.len() > 8 {
                return Err(at.err("Tuples support at most 8 elements"));
            }
            let ty = self.b.types.tuple(args);
            self.layouts.push((ty.clone(), at));
            return Ok(ty);
        }
        // In expression context && remains logical AND. In type context
        // it starts a slice whose element is itself a slice or an array.
        if self.eat("&&") {
            let elem = self.sequence_type(at)?;
            return Ok(self.b.types.slice(&elem));
        }
        if self.text() == "[" {
            return Err(
                at.err("Slice types use &T. Fixed arrays use &5 T and pointers to them use *&5 T")
            );
        }
        if self.eat("&") {
            return self.sequence_type(at);
        }
        if self.eat("*") {
            let e = self.ty()?;
            if !value(&e) {
                return Err(at.err("Expected a value type as the pointer target"));
            }
            return Ok(self.b.types.ptr(&e));
        }
        if self.owner.is_some() && self.eat("Self") {
            return Ok(self.owner.clone().unwrap());
        }
        if self.records.contains(self.peek().path()) {
            let k = self.next().path().to_owned();
            return self.named(&k, at);
        }
        if primitive(self.text()) || self.params.iter().any(|p| p == self.text()) {
            return Ok(self.next().text);
        }
        if let Some(reason) = self.b.ambiguous_globs.get(self.peek().path()) {
            return Err(at.err(reason.clone()));
        }
        Err(self.expected("a type"))
    }
    fn sequence_type(&mut self, at: Span) -> Result<String> {
        let length = if self.peek().kind == "number" {
            Some(self.count()?)
        } else {
            None
        };
        let elem = self.ty()?;
        if !value(&elem) {
            return Err(at.err("Expected a value type for the element"));
        }
        if let Some(n) = length {
            let ty = self.b.types.array(&elem, n);
            self.layouts.push((ty.clone(), at));
            Ok(ty)
        } else {
            Ok(self.b.types.slice(&elem))
        }
    }

    fn node(
        &mut self,
        mut span: Span,
        kind: &'static str,
        text: impl Into<String>,
        children: Vec<Id>,
    ) -> Id {
        if self.i > 0 {
            span.end = span.end.max(self.tokens[self.i - 1].span.end)
        }
        let id = self.b.nodes.len();
        self.b.nodes.push(Node {
            span,
            kind,
            text: text.into(),
            children,
            ..Default::default()
        });
        id
    }
    fn declare(&mut self, id: Id, ty: String) -> Id {
        let n = &mut self.b.nodes[id];
        n.annotation = ty.clone();
        n.declared = ty;
        id
    }
    fn form(&mut self) -> (&'static str, &'static str) {
        if self.eat("(") {
            ("tuple", ")")
        } else if self.eat("{") {
            ("fields", "}")
        } else {
            ("unit", "")
        }
    }
    fn shape(&mut self, base: &str, id: &str) -> Result<Vec<Id>> {
        let (form, end) = self.form();
        let mut fields = vec![];
        let mut members = vec![];
        if !end.is_empty() {
            while self.text() != end {
                let at = self.at();
                let key = if form == "fields" {
                    let name = self.name()?;
                    self.need(":")?;
                    name
                } else {
                    members.len().to_string()
                };
                if fields.iter().any(|f: &Member| f.name == key) {
                    return Err(at.err(format!("Duplicate field {key}")));
                }
                let ty = self.ty()?;
                if !value(&ty) {
                    return Err(at.err("A field needs a value type"));
                }
                fields.push(Member {
                    name: key.clone(),
                    ty: ty.clone(),
                    offset: 0,
                });
                let m = self.node(at, "Member", key, vec![]);
                members.push(self.declare(m, ty));
                if !self.eat(",") {
                    break;
                }
            }
            self.need(end)?;
        }
        let t = self.b.types.0.get_mut(base).unwrap();
        let tag = t.is("enum").then_some(t.shapes.len() as u32);
        t.shapes.push(Shape {
            name: id.into(),
            tag,
            fields,
            form,
        });
        Ok(members)
    }
    fn type_separator(&self) -> Result<()> {
        if self.text() == "." {
            return Err(self
                .at()
                .err("Use :: after a type. A dot requires a value receiver"));
        }
        Ok(())
    }

    fn implementation(&mut self, at: Span) -> Result<String> {
        let params = if self.params.is_empty() {
            self.parameters()?
        } else {
            self.params.clone()
        };
        let owner = self.ty()?;
        if !value(&owner) || self.b.types[&owner].is("parameter") {
            return Err(at.err("Expected a concrete or partially applied receiver type"));
        }
        self.check_parameters(&params, &owner, at)?;
        self.owner = Some(owner.clone());
        Ok(owner)
    }

    fn modifiers(&mut self) -> Result<(bool, bool, bool)> {
        let (mut inline, mut infix) = (false, false);
        while matches!(self.text(), "inline" | "infix") {
            let t = self.next();
            let flag = if t.text == "inline" {
                &mut inline
            } else {
                &mut infix
            };
            if *flag {
                return Err(t.span.err(format!("Duplicate {}", t.text)));
            }
            *flag = true;
        }
        Ok((inline, infix, self.eat("asm")))
    }
    fn function(
        &mut self,
        at: Span,
        inline: bool,
        infix: bool,
        raw: bool,
        name: String,
        annotations: &[annotations::Annotation],
    ) -> Result<Id> {
        let impl_params = self.params.len();
        self.parameters()?;
        let mut args = vec![];
        self.need("(")?;
        while self.text() != ")" {
            let at = self.at();
            let noinline = self.eat("noinline");
            let param = self.name()?;
            let ty = if param == "self" && self.owner.is_some() {
                if !args.is_empty() || self.text() == ":" {
                    return Err(at.err("Use self as the first parameter without a type"));
                }
                self.b.types.ptr(self.owner.as_deref().unwrap())
            } else {
                self.need(":")?;
                self.ty()?
            };
            if noinline && (!inline || !self.b.types[&ty].is("function")) {
                return Err(
                    at.err("noinline requires a function pointer parameter of an inline function")
                );
            }
            let arg = self.node(at, "Parameter", param, vec![]);
            self.b.nodes[arg].noinline = noinline;
            args.push(self.declare(arg, ty));
            if !self.eat(",") {
                break;
            }
        }
        self.need(")")?;
        if infix
            && (self.owner.is_none() || args.len() != 2 || self.b.nodes[args[0]].text != "self")
        {
            return Err(at.err("An infix function needs self and exactly one other parameter"));
        }
        if self.text() == "->" {
            return Err(self.expected(": before a function return type"));
        }
        let mut ret = if self.eat(":") {
            self.ty()?
        } else if raw {
            "()".into()
        } else {
            String::new()
        };
        let first = self.b.nodes.len();
        let body = if raw {
            self.asm_body()?
        } else if self.eat("=") {
            let start = self.tokens[self.i - 1].span;
            if matches!(self.text(), ";" | "}" | "") {
                return Err(self.expected("an expression after ="));
            }
            let result = self.expr(1)?;
            self.terminator()?;
            self.node(start, "Block", "", vec![result])
        } else {
            self.block()?
        };
        // A statement-only function already has a known signature, even
        // when a discarded call in the body is recursive.
        if ret.is_empty()
            && self.b.nodes[body]
                .children
                .last()
                .is_none_or(|&id| matches!(self.b.nodes[id].kind, "Discard" | "Let" | "Unit"))
            && !self.b.nodes[first..]
                .iter()
                .any(|n| n.kind == "Return" && !n.children.is_empty())
        {
            ret = "()".into();
        }
        args.push(body);
        let n = self.node(at, "Function", name, args);
        self.b.nodes[n].inline = inline;
        self.b.nodes[n].owner = self.owner.clone().unwrap_or_default();
        if infix {
            self.b.nodes[n].form = "infix";
        }
        if annotations
            .iter()
            .any(|a| a.kind == annotations::Kind::Deref)
        {
            if self.owner.is_none()
                || self.b.nodes[n].children.len() != 2
                || self.b.nodes[self.b.nodes[n].x()].text != "self"
            {
                return Err(at.err("@deref requires a method with only self"));
            }
            if self.params.len() != impl_params {
                return Err(at.err("@deref cannot introduce method type parameters"));
            }
            if self.b.types[&self.b.nodes[n].owner].is("pointer") {
                return Err(at.err("@deref cannot override raw pointer dereferencing"));
            }
            if !ret.is_empty() && !self.b.types[&ret].is("pointer") {
                return Err(at.err("@deref must return a pointer"));
            }
            self.b.nodes[n].form = "deref";
        }
        self.b.nodes[n].impl_params = impl_params;
        self.b.nodes[n].type_params = self.params.clone();
        self.params.truncate(impl_params);
        Ok(self.declare(n, ret))
    }
    // Parse against the same record and type tables, but in a separate
    // token stream so input cannot close a wrapper or add declarations.
    fn probe(&mut self, expression: &str) -> Result<Id> {
        let lines = self.b.source.split('\n').count();
        self.tokens.clear();
        self.i = 0;
        lex(expression, &mut self.tokens, false).map_err(|mut e| {
            e.file = Some(PROBE.into());
            e
        })?;
        for tok in &mut self.tokens {
            tok.span.line += lines;
        }
        if let Some(m) = &self.modules {
            self.tokens = m.qualify("", &self.tokens, self.b);
            self.b.checkpoint()?;
        }
        let at = self.at();
        let expr = self.expr(1)?;
        self.eat(";");
        if self.peek().kind != "end" {
            return Err(self.expected("a single expression"));
        }
        let result = self.node(at, "Let", PROBE, vec![expr]);
        let body = self.node(at, "Block", "", vec![result]);
        let entry = self.node(at, "Function", PROBE, vec![body]);
        Ok(self.declare(entry, "()".into()))
    }

    fn program(&mut self, expression: Option<&str>) -> Result<Id> {
        let start = self.b.tokens[0].span;
        let mut decls = vec![];
        while self.peek().kind != "end" && !self.b.full() {
            let start = self.i;
            if let Err(e) = self.item(&mut decls) {
                self.b.report(e);
                self.recover(start, true);
                self.depth = 0;
                self.condition = false;
            }
            self.owner = None;
            self.params.clear();
        }
        self.b.checkpoint()?;
        if let Some(expression) = expression {
            decls.push(self.probe(expression)?);
            self.b.checkpoint()?;
        }
        for (name, at) in &self.layouts {
            let ty = &self.b.types[name];
            if matches!(ty.kind, "struct" | "enum") {
                let base = if ty.base.is_empty() {
                    ty
                } else {
                    &self.b.types[&ty.base]
                };
                if ty.args.len() != base.params.len() {
                    return Err(at.err(format!(
                        "{} expects {} type arguments, got {}",
                        base.name,
                        base.params.len(),
                        ty.args.len()
                    )));
                }
            }
            self.b.types.layout(name, *at)?;
        }
        Ok(self.node(start, "Program", "", decls))
    }

    fn item(&mut self, decls: &mut Vec<Id>) -> Result<()> {
        let at = self.at();
        if self.eat("typealias") {
            let name = self.global_name()?;
            decls.push(self.resolved[&name]);
            while !self.eat(";") {
                self.i += 1;
            }
            return Ok(());
        }
        let annotations = annotations::prefix(&self.tokens, &mut self.i)?;
        if self.eat("struct") || self.eat("enum") {
            let name = self.global_name()?;
            let params = self.parameters()?;
            let t = self.b.types.0.get_mut(&name).unwrap();
            t.params = params.clone();
            t.symbolic = !params.is_empty();
            let n = if t.is("struct") {
                if self.text() == "(" {
                    return Err(self.expected("named fields in braces or a unit struct"));
                }
                let fields = self.shape(&name, &name)?;
                if !annotations.is_empty() {
                    self.invalid_patterns(&annotations, &name)?;
                }
                self.node(at, "Struct", &name, fields)
            } else {
                self.need("{")?;
                let mut variants = vec![];
                while self.text() != "}" {
                    let at = self.at();
                    let key = self.name()?;
                    if self.b.types[&name].shapes.iter().any(|s| s.name == key) {
                        return Err(at.err(format!("Duplicate variant {key}")));
                    }
                    let fields = self.shape(&name, &key)?;
                    variants.push(self.node(at, "Variant", key, fields));
                    if !self.eat(",") {
                        break;
                    }
                }
                if variants.is_empty() {
                    return Err(self.expected("at least one enum variant"));
                }
                self.need("}")?;
                self.node(at, "Enum", &name, variants)
            };
            self.b.nodes[n].type_params = params;
            self.params.clear();
            self.eat(";");
            if !self.b.types[&name].symbolic {
                self.layouts.push((name.clone(), at))
            }
            decls.push(self.declare(n, name));
            return Ok(());
        }
        if self.eat("static") {
            let name = self.global_name()?;
            self.need(":")?;
            let ty = self.ty()?;
            self.need("=")?;
            let x = self.expr(1)?;
            self.terminator()?;
            let n = self.node(at, "Static", name, vec![x]);
            decls.push(self.declare(n, ty));
            return Ok(());
        }
        if self.eat("impl") {
            let base = self.implementation(at)?;
            self.need("{")?;
            while !self.eat("}") {
                let loc = self.at();
                let annotations = annotations::prefix(&self.tokens, &mut self.i)?;
                let (inline, infix, raw) = self.modifiers()?;
                self.need("fn")?;
                let name = format!("{base}::{}", self.name()?);
                decls.push(self.function(loc, inline, infix, raw, name, &annotations)?);
            }
        } else {
            let (inline, infix, raw) = self.modifiers()?;
            self.need("fn")?;
            let name = if self.text() == "<"
                || self.records.contains(self.peek().path())
                || primitive(self.text())
            {
                // The single-method spelling fn Vec<T>::get declares T
                // when it names a fresh parameter.
                let mut j = self.i + 1;
                if self.tokens.get(j).is_some_and(|t| t.text == "<") {
                    j += 1;
                    while let Some(t) = self.tokens.get(j) {
                        if t.text == ">" {
                            break;
                        }
                        if t.kind == "identifier"
                            && !self.records.contains(t.path())
                            && !self.params.contains(&t.text)
                        {
                            self.b.types.named(&t.text, "parameter");
                            self.params.push(t.text.clone());
                        }
                        if !matches!(t.kind, "identifier" | "keyword") && t.text != "," {
                            break;
                        }
                        j += 1;
                    }
                }
                let owner = self.implementation(at)?;
                self.type_separator()?;
                self.need("::")?;
                format!("{owner}::{}", self.name()?)
            } else {
                self.global_name()?
            };
            decls.push(self.function(at, inline, infix, raw, name, &annotations)?);
        }

        Ok(())
    }

    // Rescan from the start of the failed construct. Even with a missing
    // parenthesis, a new line or semicolon can start the next statement.
    fn recover(&mut self, start: usize, item: bool) {
        self.i = start;
        let mut braces = 0usize;
        while self.peek().kind != "end" {
            if !item && braces == 0 && self.i > start && self.newline() && self.text() != ";" {
                break;
            }
            match self.text() {
                "{" => braces += 1,
                "}" if !item && braces == 0 => break,
                "}" => braces = braces.saturating_sub(1),
                ";" if !item && braces == 0 => {
                    self.i += 1;
                    break;
                }
                "let" | "return" | "break" | "continue"
                    if !item && braces == 0 && self.i > start =>
                {
                    break;
                }
                "fn" | "struct" | "enum" | "static" | "typealias" | "impl" | "inline" | "infix"
                    if item && braces == 0 && self.i > start =>
                {
                    break;
                }
                _ => {}
            }
            self.i += 1;
        }
    }

    fn block(&mut self) -> Result<Id> {
        let at = self.at();
        self.need("{")?;
        self.contents(at)
    }
    fn contents(&mut self, at: Span) -> Result<Id> {
        let old = std::mem::take(&mut self.condition);
        let mut items = vec![];
        while self.text() != "}" && self.peek().kind != "end" {
            let (start, depth) = (self.i, self.depth);
            match self.statement() {
                Ok(n) => items.push(n),
                Err(e) => {
                    self.b.report(e);
                    if self.b.full() {
                        return Err(self.b.diagnostics[0].clone());
                    }
                    self.depth = depth;
                    self.condition = false;
                    self.recover(start, false);
                }
            }
        }
        self.need("}")?;
        self.condition = old;
        Ok(self.node(at, "Block", "", items))
    }
    fn newline(&self) -> bool {
        self.i > 0 && self.peek().starts_line_after(&self.tokens[self.i - 1])
    }
    fn at_end(&self) -> bool {
        self.newline() || matches!(self.text(), "}" | "" | ";")
    }
    fn terminator(&mut self) -> Result<()> {
        if self.eat(";") || self.at_end() {
            Ok(())
        } else {
            Err(self.expected("a newline or ;"))
        }
    }
    fn let_pattern(&mut self, names: &mut Set<String>) -> Result<Id> {
        let at = self.at();
        let (kind, end) = if self.eat("(") {
            ("TuplePattern", ")")
        } else if self.eat("[") {
            ("ArrayPattern", "]")
        } else if self.eat("_") {
            return Ok(self.node(at, "Ignore", "_", vec![]));
        } else {
            let name = self.name()?;
            if !names.insert(name.clone()) {
                return Err(at.err(format!("Duplicate binding {name} in the same let")));
            }
            return Ok(self.node(at, "LetName", name, vec![]));
        };
        self.enter()?;
        let mut items = vec![];
        while self.text() != end {
            items.push(self.let_pattern(names)?);
            if !self.eat(",") {
                if end == ")" && items.len() == 1 && self.text() == end {
                    return Err(at.err("Use (name,) for a one-element tuple"));
                }
                break;
            }
        }
        self.need(end)?;
        self.depth -= 1;
        Ok(self.node(at, kind, "", items))
    }

    fn cases(&mut self, at: Span, subject: Id, switch: Option<&str>) -> Result<Id> {
        self.need("{")?;
        let mut arms = vec![subject];
        while self.text() != "}" {
            let arm = self.case_pattern(switch)?;
            self.need("->")?;
            let body = self.expr(1)?;
            self.b.nodes[arm].children.push(body);
            arms.push(arm);
            if !self.eat(",") && self.b.nodes[body].kind != "Block" {
                break;
            }
        }
        self.need("}")?;
        Ok(self.node(
            at,
            if switch.is_some() { "Switch" } else { "Match" },
            "",
            arms,
        ))
    }

    fn case_pattern(&mut self, switch: Option<&str>) -> Result<Id> {
        let loc = self.at();
        let mut owner = String::new();
        let mut open = false;
        let mut literal = None;
        let (id, key) = if self.eat("_") {
            ("_".into(), "_".into())
        } else if matches!(self.peek().kind, "number" | "character")
            || self.text() == "-"
            || switch.is_none() && matches!(self.text(), "true" | "false")
        {
            // Parse only a literal, never an arbitrary expression or a range.
            let negative = self.eat("-");
            if negative && self.peek().kind != "number" {
                return Err(self.expected("an integer after -"));
            }
            let value = self.atom()?;
            let mut text = self.b.nodes[value].text.clone();
            literal = Some(if negative {
                text.insert(0, '-');
                self.node(loc, "Unary", "-", vec![value])
            } else {
                value
            });
            (text.clone(), text)
        } else {
            let mut id = self.global_name()?;
            if switch.is_none() && id == "Self" && self.owner.is_some() {
                owner = self.owner.clone().unwrap();
            } else if self.text() == "<" && self.records.contains(&id) {
                owner = self.named(&id, loc)?;
            } else if let Some(&alias) = self.resolved.get(&id) {
                owner = self.b.nodes[alias].declared.clone();
                open = !self.b.nodes[alias].type_params.is_empty();
            }
            if !owner.is_empty() {
                let base = &self.b.types[&owner].base;
                id = if base.is_empty() {
                    owner.clone()
                } else {
                    base.clone()
                };
            }
            self.need("::")?;
            let key = self.name()?;
            (format!("{id}::{key}"), key)
        };
        if self.text() == ".." {
            return Err(self
                .at()
                .err("Ranges are not supported in patterns. Match a single value or use if"));
        }

        let pattern = if let Some(lit) = literal {
            lit
        } else if let Some(name) = switch {
            self.node(loc, "Bind", name, vec![])
        } else if id == "_" {
            self.node(loc, "Ignore", "_", vec![])
        } else {
            let (form, end) = self.form();
            let mut fields = vec![];
            let mut names = Set::new();
            while !end.is_empty() && self.text() != end {
                let at = self.at();
                let (key, child) = if form == "fields" {
                    let field = self.name()?;
                    let child = if self.eat(":") {
                        self.let_pattern(&mut names)?
                    } else {
                        if !names.insert(field.clone()) {
                            return Err(
                                at.err(format!("Duplicate binding {field} in the same pattern"))
                            );
                        }
                        self.node(at, "LetName", &field, vec![])
                    };
                    (field, child)
                } else {
                    (fields.len().to_string(), self.let_pattern(&mut names)?)
                };
                fields.push(self.node(at, "PatternField", key, vec![child]));
                if !self.eat(",") {
                    break;
                }
            }
            if !end.is_empty() {
                self.need(end)?;
            }
            let pattern = self.node(loc, "VariantPattern", &id, fields);
            self.b.nodes[pattern].form = form;
            pattern
        };
        let arm = self.node(loc, "Arm", id, vec![pattern]);
        self.b.nodes[arm].value = key;
        self.b.nodes[arm].owner = owner;
        self.b.nodes[arm].open_owner = open;
        Ok(arm)
    }

    // Both conditional forms share the match checker and dispatch. The
    // successful bindings of a let-else live in the enclosing block.
    fn conditional_pattern(&mut self, at: Span, statement: bool) -> Result<Id> {
        let arm = self.case_pattern(None)?;
        self.need("=")?;
        let subject = if statement {
            self.expr(1)?
        } else {
            self.condition_expr()?
        };
        let body = if statement {
            self.node(at, "Unit", "", vec![])
        } else {
            self.block()?
        };
        self.b.nodes[arm].children.push(body);
        let loc = self.at();
        let other = if statement {
            self.need("else")?;
            let block = self.block()?;
            self.eat(";");
            block
        } else if self.eat("else") {
            if self.text() == "if" {
                self.expr(255)?
            } else {
                self.block()?
            }
        } else {
            self.node(loc, "Unit", "", vec![])
        };
        let any = self.node(loc, "Ignore", "_", vec![]);
        let fallback = self.node(loc, "Arm", "_", vec![any, other]);
        let id = self.node(at, "Match", "", vec![subject, arm, fallback]);
        self.b.nodes[id].form = if statement { "letElse" } else { "ifLet" };
        Ok(id)
    }

    fn statement(&mut self) -> Result<Id> {
        let start = self.at();
        let n = if self.eat("let") {
            self.eat("mut");
            if self.peek().kind == "identifier"
                && self
                    .tokens
                    .get(self.i + 1)
                    .is_some_and(|t| matches!(t.text.as_str(), "::" | "<"))
            {
                return self.conditional_pattern(start, true);
            }
            let (id, pattern) = if matches!(self.text(), "(" | "[" | "_") {
                (String::new(), Some(self.let_pattern(&mut Set::new())?))
            } else {
                (self.name()?, None)
            };
            let ty = if self.eat(":") {
                self.ty()?
            } else {
                String::new()
            };
            self.need("=")?;
            let x = self.expr(1)?;
            self.terminator()?;
            let mut children = vec![x];
            children.extend(pattern);
            let n = self.node(start, "Let", id, children);
            self.declare(n, ty)
        } else if self.eat("return") {
            let label = if !self.newline() && self.eat("@") {
                self.name()?
            } else {
                String::new()
            };
            let args = if self.at_end() {
                vec![]
            } else {
                vec![self.expr(1)?]
            };
            self.terminator()?;
            self.node(start, "Return", label, args)
        } else if matches!(self.text(), "break" | "continue") {
            let kind = if self.next().text == "break" {
                "Break"
            } else {
                "Continue"
            };
            self.terminator()?;
            self.node(start, kind, "", vec![])
        } else {
            let v = self.expr(if matches!(self.text(), "if" | "while" | "loop" | "{") {
                255
            } else {
                1
            })?;
            if self.eat(";") {
                self.node(start, "Discard", "", vec![v])
            } else if self.text() == "}" {
                v
            } else if self.newline()
                || self.b.nodes[v].form == "trailing"
                || matches!(
                    self.b.nodes[v].kind,
                    "Block" | "If" | "Loop" | "While" | "Switch" | "Match" | "Asm"
                )
            {
                self.node(start, "Discard", "", vec![v])
            } else {
                return Err(self.expected(";, a newline or }"));
            }
        };

        Ok(n)
    }
    fn infix_name(&self, lhs: &Node) -> bool {
        let name = self.peek();
        let prev = &self.tokens[self.i - 1];
        if name.kind != "identifier" {
            return false;
        }
        // A braced statement or switch arm can omit its separator. Keep
        // the following E::variant, E<T>::variant or f(x) as a new item.
        if (lhs.form == "trailing" || matches!(lhs.kind, "Block" | "Switch" | "Match" | "Asm"))
            && prev.text == "}"
            && let Some(next) = self.tokens.get(self.i + 1)
        {
            if matches!(
                next.text.as_str(),
                "::" | "<" | "." | "=" | ";" | "}" | "->"
            ) || next.text == "(" && name.span.end == next.span.start
            {
                return false;
            }
        }
        true
    }
    fn expr(&mut self, min: u8) -> Result<Id> {
        self.enter()?;
        let at = self.at();
        let mut lhs = self.prefix()?;
        let mut chain = 0;
        loop {
            let l = &self.b.nodes[lhs];
            if l.kind == "Asm" && l.text.is_empty() {
                break;
            }
            if self.newline() {
                break;
            }
            // A block arm may omit its comma. In "{} -1 ->" the minus
            // starts the next pattern rather than subtracting from the block.
            if l.kind == "Block"
                && self.text() == "-"
                && self.tokens[self.i + 1].kind == "number"
                && self.tokens.get(self.i + 2).is_some_and(|t| t.text == "->")
            {
                break;
            }
            let level = match self.text() {
                "=" => 1,
                "||" => 2,
                "&&" => 3,
                "|" => 4,
                "^" => 5,
                "&" => 6,
                "==" | "!=" => 7,
                "<" | "<=" | ">" | ">=" => 8,
                _ if self.infix_name(l) => 9,
                "<<" | ">>" => 10,
                "+" | "-" => 11,
                "*" | "/" | "%" => 12,
                "as" => 13,
                _ => break,
            };
            if level < min {
                break;
            }
            chain += 1;
            if chain > 192 {
                return Err(at.err("Expression too deep"));
            }
            let token = self.next();
            let op = token.text;
            lhs = if token.kind == "identifier" {
                let field = self.node(at, "Field", op, vec![lhs]);
                self.b.nodes[field].field = Some(token.span);
                self.b.nodes[field].form = "infix";
                let rhs = self.expr(level + 1)?;
                self.node(at, "Call", "", vec![field, rhs])
            } else if op == "as" {
                let t = self.ty()?;
                let n = self.node(at, "Cast", &t, vec![lhs]);
                self.declare(n, t)
            } else {
                let rhs = self.expr(level + 1)?;
                self.node(
                    at,
                    if op == "=" { "Assign" } else { "Binary" },
                    op,
                    vec![lhs, rhs],
                )
            };
        }
        self.depth -= 1;
        Ok(lhs)
    }
    // In a condition the opening brace belongs to if/while. Nested
    // argument lists and parenthesized expressions still allow lambdas.
    fn condition_expr(&mut self) -> Result<Id> {
        let old = std::mem::replace(&mut self.condition, true);
        let id = self.expr(1)?;
        self.condition = old;
        Ok(id)
    }
    fn braced(&mut self, trailing: bool) -> Result<Id> {
        self.enter()?;
        let at = self.next().span;
        let explicit = self.text() == "->"
            || self.peek().kind == "identifier"
                && self
                    .tokens
                    .get(self.i + 1)
                    .is_some_and(|t| matches!(t.text.as_str(), ":" | "," | "->"));
        let mut args = vec![];
        if explicit {
            while self.text() != "->" {
                let pos = self.at();
                let name = self.name()?;
                let ty = if self.eat(":") {
                    self.ty()?
                } else {
                    String::new()
                };
                let arg = self.node(pos, "Parameter", name, vec![]);
                args.push(self.declare(arg, ty));
                if !self.eat(",") {
                    break;
                }
            }
            self.need("->")?;
        }
        let body = self.contents(at)?;
        self.depth -= 1;
        if !explicit && !trailing {
            // Resolve { it + 1 } versus an ordinary block using the expected type.
            self.b.nodes[body].form = "expression";
            return Ok(body);
        }
        args.push(body);
        let id = self.node(at, "Lambda", "", args);
        if !explicit {
            self.b.nodes[id].form = "implicit";
        }
        Ok(id)
    }
    fn prefix(&mut self) -> Result<Id> {
        let at = self.at();
        if matches!(self.text(), "*" | "&" | "!" | "-") {
            let op = self.next().text;
            let x = self.expr(255)?;
            if op == "&"
                && self.b.nodes[x].kind == "Range"
                && let Some(e) = &mut self.edits
            {
                e.push((at, String::new()))
            }
            return Ok(self.node(at, "Unary", op, vec![x]));
        }
        let mut v = self.atom()?;
        for _ in 0..192 {
            if self.newline() && matches!(self.text(), "(" | "[" | "{") {
                return Ok(v);
            }
            if self.eat("(") {
                let old = std::mem::take(&mut self.condition);
                let mut args = vec![v];
                while self.text() != ")" {
                    args.push(self.expr(1)?);
                    if !self.eat(",") {
                        break;
                    }
                }
                self.need(")")?;
                self.condition = old;
                v = self.node(at, "Call", "", args);
            } else if self.text() == "{"
                && !self.condition
                && matches!(self.b.nodes[v].kind, "Call" | "Name" | "Field" | "Index")
                && self.b.nodes[v].form != "trailing"
            {
                let lambda = self.braced(true)?;
                let mut args = if self.b.nodes[v].kind == "Call" {
                    self.b.nodes[v].children.clone()
                } else {
                    vec![v]
                };
                args.push(lambda);
                v = self.node(at, "Call", "", args);
                self.b.nodes[v].form = "trailing";
            } else if self.eat(".") {
                let f = self.at();
                let id = if self.peek().kind == "number" {
                    self.next().text
                } else {
                    self.name()?
                };
                if id == "len"
                    && self.records.is_empty()
                    && let Some(e) = &mut self.edits
                {
                    e.push((f, "size".into()))
                }
                let args = self.call_type_args()?;
                v = self.node(at, "Field", id, vec![v]);
                self.b.nodes[v].type_args = args;
                self.b.nodes[v].field = Some(f);
            } else if self.eat("[") {
                let lo = if self.text() == ".." {
                    self.node(self.at(), "Number", "0", vec![])
                } else {
                    self.expr(1)?
                };
                let mut args = vec![v, lo];
                let range = self.eat("..");
                if range && self.text() != "]" {
                    args.push(self.expr(1)?)
                }
                self.need("]")?;
                v = self.node(at, if range { "Range" } else { "Index" }, "", args);
            } else {
                return Ok(v);
            }
        }
        Err(at.err("Expression too deep"))
    }
    fn asm_body(&mut self) -> Result<Id> {
        let at = self.at();
        self.need("{")?;
        let mut rows = vec![];
        while self.peek().kind == "assembly" {
            let t = self.next();
            let indent = t.text.len() - t.text.trim_start().len();
            let mut span = t.span;
            span.start += indent;
            span.col += indent;
            let id = self.node(span, "AsmLine", t.text.trim(), vec![]);
            self.b.nodes[id].global = t.global;
            rows.push(id);
        }
        self.need("}")?;
        Ok(self.node(at, "AsmBody", "", rows))
    }
    fn register(&mut self) -> Result<String> {
        let s = self.text().to_ascii_lowercase();
        if !matches!(s.as_str(), "a" | "b" | "c" | "d" | "e") {
            return Err(self.expected("a register A through E"));
        }
        self.i += 1;
        Ok(s)
    }
    fn atom(&mut self) -> Result<Id> {
        let at = self.at();
        if self.eat("asm") {
            let mut args = vec![];
            if self.eat("(") {
                while self.text() != ")" {
                    let loc = self.at();
                    let reg = self.register()?;
                    self.need("=")?;
                    let x = self.expr(1)?;
                    args.push(self.node(loc, "AsmInput", reg, vec![x]));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.need(")")?;
            }
            let out = if self.eat("->") {
                self.register()?
            } else {
                String::new()
            };
            args.push(self.asm_body()?);
            return Ok(self.node(at, "Asm", out, args));
        }
        if self.text() == "{" {
            return self.braced(false);
        }
        if self.eat("match") {
            let subject = self.condition_expr()?;
            return self.cases(at, subject, None);
        }
        if self.text() == "switch" && self.tokens[self.i + 1].kind == "identifier" {
            self.i += 1;
            let x = self.next();
            let subject = self.node(x.span, "Name", &x.text, vec![]);
            self.b.nodes[subject].global = x.global;
            return self.cases(at, subject, Some(&x.text));
        }
        if self.eat("if") {
            if self.eat("let") {
                return self.conditional_pattern(at, false);
            }
            let mut args = vec![self.condition_expr()?, self.block()?];
            if self.eat("else") {
                args.push(if self.text() == "if" {
                    self.expr(255)?
                } else {
                    self.block()?
                })
            }
            return Ok(self.node(at, "If", "", args));
        }
        if self.eat("loop") {
            let b = self.block()?;
            return Ok(self.node(at, "Loop", "", vec![b]));
        }
        if self.eat("while") {
            let cond = self.condition_expr()?;
            let b = self.block()?;
            return Ok(self.node(at, "While", "", vec![cond, b]));
        }
        if self.eat("(") {
            if self.eat(")") {
                return Ok(self.node(at, "Unit", "", vec![]));
            }
            let old = std::mem::take(&mut self.condition);
            let inner = self.expr(1)?;
            self.condition = old;
            if !self.eat(",") {
                self.need(")")?;
                return Ok(inner);
            }
            let mut items = vec![inner];
            while self.text() != ")" {
                items.push(self.expr(1)?);
                if !self.eat(",") {
                    break;
                }
            }
            self.need(")")?;
            if items.len() > 8 {
                return Err(at.err("Tuples support at most 8 elements"));
            }
            return Ok(self.node(at, "Tuple", "", items));
        }
        if self.eat("[") {
            let mut args = vec![self.expr(1)?];
            if self.eat(";") {
                let n = self.count()?;
                self.need("]")?;
                return Ok(self.node(at, "Repeat", n.to_string(), args));
            }
            while self.eat(",") && self.text() != "]" {
                args.push(self.expr(1)?)
            }
            self.need("]")?;
            return Ok(self.node(at, "Array", "", args));
        }
        if matches!(self.peek().kind, "character" | "string") {
            let text = self.next().text;
            let mut chars = text.chars();
            let q = chars.next().unwrap();
            let mut value = String::new();
            loop {
                let c = chars.next().ok_or_else(|| at.err("Unterminated literal"))?;
                if c == q {
                    break;
                }
                if !c.is_ascii() {
                    return Err(at.err("Expected ASCII"));
                }
                value.push(if c == '\\' {
                    match chars.next() {
                        Some('0') => '\0',
                        Some('n') => '\n',
                        Some('r') => '\r',
                        Some('t') => '\t',
                        Some(c @ ('\'' | '"' | '\\')) => c,
                        _ => return Err(at.err("Unknown escape sequence")),
                    }
                } else {
                    c
                });
            }
            if q == '\'' && value.len() != 1 {
                return Err(at.err("Expected one ASCII character"));
            }
            let id = self.node(at, if q == '\'' { "Char" } else { "String" }, text, vec![]);
            self.b.nodes[id].value = value;
            return Ok(id);
        }
        if self.eat("sizeOf") {
            let args = self.type_args()?;
            let [ty] = args.as_slice() else {
                return Err(at.err("sizeOf expects one type argument. Use sizeOf<T>()"));
            };
            self.need("(")?;
            if !self.eat(")") {
                return Err(self
                    .at()
                    .err("sizeOf takes no value arguments. Use sizeOf<T>()"));
            }
            let n = self.node(at, "Sizeof", ty, vec![]);
            return Ok(self.declare(n, ty.clone()));
        }
        if self.peek().kind == "number" || matches!(self.text(), "true" | "false") {
            let t = self.next();
            return Ok(self.node(
                at,
                if t.kind == "number" { "Number" } else { "Bool" },
                t.text,
                vec![],
            ));
        }
        let token = self.peek().clone();
        let builtin = primitive(self.text());
        let name = if builtin {
            self.next().text
        } else {
            self.global_name()?
        };
        if builtin || self.records.contains(&name) || name == "Self" && self.owner.is_some() {
            let mut open = false;
            let ty = if name == "Self" && self.owner.is_some() {
                self.owner.clone().unwrap()
            } else if self.text() == "<" {
                self.named(&name, at)?
            } else if let Some(&a) = self.resolved.get(&name) {
                open = !self.b.nodes[a].type_params.is_empty();
                self.b.nodes[a].declared.clone()
            } else {
                name.clone()
            };
            let owner = &self.b.types[&ty];
            let base = if owner.base.is_empty() {
                &ty
            } else {
                &owner.base
            };
            let variant_form = self
                .tokens
                .get(self.i + 1)
                .filter(|_| owner.is("enum") && self.text() == "::")
                .and_then(|t| self.variants.get(&format!("{base}::{}", t.text)))
                .copied();
            self.type_separator()?;
            if self.text() == "::" && variant_form.is_none() {
                self.next();
                let method = self.name()?;
                let args = self.call_type_args()?;
                let n = self.node(at, "Name", format!("{ty}::{method}"), vec![]);
                self.b.nodes[n].type_args = args;
                self.b.nodes[n].owner = ty;
                self.b.nodes[n].open_owner = open;
                return Ok(n);
            }
            if !matches!(owner.kind, "struct" | "enum") {
                return Err(at.err(format!("{name} is a type. Expected an associated function")));
            }
            let mut variant = String::new();
            let mut id = ty.clone();
            if self.b.types[&ty].is("enum") {
                self.need("::")?;
                variant = self.name()?;
                id = format!("{ty}::{variant}")
            }
            // A unit variant ends the expression before the if/while body.
            // A named payload still owns its braces, even in a condition.
            let (form, end) =
                if self.condition && variant_form == Some("unit") && self.text() == "{" {
                    ("unit", "")
                } else {
                    self.form()
                };
            let mut items = vec![];
            if !end.is_empty() {
                while self.text() != end {
                    let loc = self.at();
                    let key = if form == "tuple" {
                        items.len().to_string()
                    } else {
                        self.name()?
                    };
                    let x = if form == "tuple" || self.eat(":") {
                        self.expr(1)?
                    } else {
                        {
                            let global = self.tokens[self.i - 1].global.clone();
                            let expr = self.node(loc, "Name", &key, vec![]);
                            self.b.nodes[expr].global = global;
                            expr
                        }
                    };
                    items.push(self.node(loc, "Init", key, vec![x]));
                    if !self.eat(",") {
                        break;
                    }
                }
                self.need(end)?;
            }
            let n = self.node(at, "Construct", id, items);
            self.b.nodes[n].form = form;
            self.b.nodes[n].value = variant;
            if open && self.resolved.contains_key(&name) {
                self.b.nodes[n].owner = ty.clone();
                self.b.nodes[n].open_owner = true;
                let base = self.b.types[&ty].base.clone();
                return Ok(self.declare(n, base));
            }
            return Ok(self.declare(n, ty));
        }
        let args = self.call_type_args()?;
        if !args.is_empty() && self.text() == "::" && !self.newline() {
            return Err(at.err(format!("Unknown module or type {}", token.text)));
        }
        let id = self.node(at, "Name", token.text, vec![]);
        self.b.nodes[id].global = token.global;
        self.b.nodes[id].type_args = args;
        Ok(id)
    }
    // Share the comparison-vs-type-argument lookahead across f, T::f and x.f.
    fn call_type_args(&mut self) -> Result<Vec<String>> {
        let mut args = vec![];
        if self.text() == "<" {
            let first = &self.tokens[self.i + 1];
            let obvious = first.text == "Self" && self.owner.is_some()
                || primitive(&first.text)
                || first.text == ">"
                || self.records.contains(first.path())
                || first.kind == "identifier"
                    && self.tokens.get(self.i + 2).is_some_and(|t| t.text == ">");
            if obvious {
                args = self.type_args()?
            } else if self.params.contains(&first.text)
                || matches!(first.text.as_str(), "*" | "&" | "&&" | "(" | "!")
            {
                let saved = self.i;
                let count = self.layouts.len();
                if let Ok(list) = self.type_args() {
                    args = list
                } else {
                    self.i = saved;
                    self.layouts.truncate(count)
                }
            }
        }
        Ok(args)
    }
}

fn replace(source: &str, mut edits: Vec<(Span, String)>) -> String {
    let mut units: Vec<_> = source.encode_utf16().collect();
    edits.sort_by_key(|(span, _)| span.start);
    for (span, text) in edits.into_iter().rev() {
        let mut start = span.start;
        if text == ":" {
            while start > 0 && [32, 9, 10, 13].contains(&units[start - 1]) {
                start -= 1
            }
        }
        units.splice(start..span.end, text.encode_utf16());
    }
    String::from_utf16_lossy(&units)
}
pub fn upgrade(source: &str) -> String {
    let mut t = vec![];
    let _ = lex(source, &mut t, false);
    let mut edits = vec![];
    for i in 0..t.len() {
        if t[i].text != "fn" || t.get(i + 2).is_none_or(|t| t.text != "(") {
            continue;
        }
        let mut depth = 1;
        for j in i + 3..t.len() {
            match t[j].text.as_str() {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                if let Some(tok) = t.get(j + 1).filter(|t| t.text == "->") {
                    edits.push((tok.span, ":".into()))
                }
                break;
            }
        }
    }
    let s = replace(source, edits);
    let mut b = Build::default();
    let mut changes = vec![];
    if lex(&s, &mut b.tokens, false).is_ok()
        && parse(&mut b, Some(&mut changes), None, None).is_ok()
    {
        replace(&s, changes)
    } else {
        s
    }
}
