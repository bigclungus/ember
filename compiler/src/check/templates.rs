//! Check facts that hold for every substitution. Only intern signature types:
//! no inference, instances, stack slots, or changes to the source AST.
//! An empty type means the expression needs the ordinary checker.
use super::*;

pub(super) fn check(c: &mut Checker<'_>) {
    // The concrete checker already visited these bodies and gives more
    // precise errors, including the offending type arguments.
    let used: Set<_> = c.a.functions.values().filter_map(|f| f.template).collect();
    for id in c.a.templates.values().copied().collect::<Vec<_>>() {
        if used.contains(&id) || c.b.full() {
            continue;
        }
        let signatures = explicit_signatures(c, id);
        let def = &c.b.nodes[id];
        let mut pass = Template {
            b: c.b,
            a: &c.a,
            signatures: &signatures,
            def,
            locals: Vec::new(),
            errors: Vec::new(),
            lambda_depth: 0,
            depth: 0,
        };
        pass.function(def);
        for error in pass.errors {
            c.b.report(error);
        }
    }
}

// Substitute only types explicitly supplied by the caller. Do not expand
// the target's body (it may itself be recursive), infer, or request layout.
fn explicit_signatures(c: &mut Checker<'_>, id: Id) -> Map<Id, Vec<String>> {
    let mut found = Map::new();
    let mut pending = vec![c.b.nodes[id].last()];
    while let Some(site) = pending.pop() {
        let n = &c.b.nodes[site];
        pending.extend(&n.children);
        if n.kind != "Name" || n.type_args.is_empty() || !n.owner.is_empty() {
            continue;
        }
        let Some(&target) = c.a.templates.get(n.global.as_ref().unwrap_or(&n.text)) else {
            continue;
        };
        let f = &c.b.nodes[target];
        if f.type_params.len() != n.type_args.len() {
            continue;
        }
        let args = f
            .type_params
            .iter()
            .cloned()
            .zip(n.type_args.iter().cloned())
            .collect();
        let params = &f.children[..f.children.len() - 1];
        let signature = params
            .iter()
            .map(|&p| &c.b.nodes[p].declared)
            .chain([&f.declared])
            .map(|ty| c.b.types.substitute(ty, &args, n.span))
            .collect::<Result<Vec<_>>>();
        if let Ok(types) = signature {
            found.insert(site, types);
        }
    }
    found
}

struct Template<'a> {
    signatures: &'a Map<Id, Vec<String>>,
    b: &'a Build,
    a: &'a Analysis,
    def: &'a Node,
    locals: Vec<(&'a str, &'a str, bool)>,
    errors: Vec<Diagnostic>,
    lambda_depth: usize,
    depth: usize,
}

impl<'a> Template<'a> {
    fn error(&mut self, n: &Node, reason: impl std::fmt::Display) {
        if self.errors.len() < MAX_ERRORS {
            self.errors
                .push(n.span.err(format!("In {} · {reason}", self.def.text)));
        }
    }

    fn function(&mut self, f: &'a Node) {
        let base = self.locals.len();
        let (&body, params) = f.children.split_last().unwrap();
        if f.form == "implicit" {
            self.locals.push(("it", "", false));
        }
        for &id in params {
            let p = &self.b.nodes[id];
            if self.locals[base..].iter().any(|l| l.0 == p.text) {
                self.error(p, format!("Duplicate parameter {}", p.text));
            }
            let inline = f.inline && !p.noinline && self.b.types[&p.declared].is("function");
            self.locals.push((&p.text, &p.declared, inline));
        }
        self.expr(body, &f.declared);
        self.locals.truncate(base);
    }

    fn local(&self, n: &Node) -> Option<(&'a str, bool)> {
        if n.absolute || !n.owner.is_empty() {
            return None;
        }
        self.locals
            .iter()
            .rev()
            .find(|l| l.0 == n.text)
            .map(|l| (l.1, l.2))
    }

    fn name(&mut self, id: Id, args: Option<&[Id]>) -> &'a str {
        let n = &self.b.nodes[id];
        let signature = self.signatures.get(&id);
        let name = n.global.as_deref().unwrap_or(&n.text);
        let local = self.local(n);
        if local.is_none()
            && let Some(reason) = self.b.ambiguous_globs.get(name)
        {
            self.error(n, reason);
            return "";
        }
        let target = self.a.templates.get(name).copied().or_else(|| {
            self.a
                .functions
                .get(name)
                .map(|f| f.template.unwrap_or(f.node))
        });
        if local.is_none()
            && let Some(id) = target
        {
            let def = &self.b.nodes[id];
            let count = def.type_params.len() - def.impl_params;
            if !n.type_args.is_empty() && count != n.type_args.len() {
                self.error(
                    n,
                    format!(
                        "{name} expects {count} type arguments, got {}",
                        n.type_args.len()
                    ),
                );
            }
            if let Some(args) = args {
                let params = &def.children[..def.children.len() - 1];
                if params.len() != args.len() {
                    self.error(
                        n,
                        format!(
                            "{name} expects {} arguments, got {}",
                            params.len(),
                            args.len()
                        ),
                    );
                }
                for (i, &arg) in args.iter().enumerate() {
                    let p = params.get(i).map(|&v| &self.b.nodes[v]);
                    let input = &self.b.nodes[arg];
                    if input.kind == "Name"
                        && self.local(input).is_some_and(|l| l.1)
                        && (!def.inline || p.is_some_and(|p| p.noinline))
                    {
                        self.error(
                            input,
                            format!(
                                "Inline function parameter {} cannot be forwarded to {name}",
                                input.text
                            ),
                        );
                    }
                    // An associated function called by type can borrow self.
                    let hint = p
                        .filter(|p| n.owner.is_empty() || p.text != "self")
                        .map_or("", |p| signature.map_or(&p.declared, |s| &s[i]));
                    self.expr(arg, hint);
                }
                return signature.map_or(&def.declared, |s| s.last().unwrap());
            }
            return "";
        }
        let ty = if let Some((ty, _)) = local {
            ty
        } else if let Some(&g) = self.a.globals.get(name) {
            &self.b.nodes[g].declared
        } else {
            if n.owner.is_empty()
                && name != "heap"
                && !(args.is_some() && matches!(name, "panic" | "assert"))
            {
                let kind = if args.is_some() {
                    "function"
                } else {
                    "variable"
                };
                self.error(n, format!("Unknown {kind} {name}"));
            }
            ""
        };
        let Some(args) = args else { return ty };
        let sig = self.b.types.0.get(ty);
        if let Some(t) = sig {
            if t.is("function") && t.args.len() != args.len() {
                self.error(
                    n,
                    format!(
                        "{name} expects {} arguments, got {}",
                        t.args.len(),
                        args.len()
                    ),
                );
            } else if !t.is("function") && !t.is("parameter") {
                self.error(n, "Expected a function");
            }
        }
        for (i, &arg) in args.iter().enumerate() {
            let hint = sig
                .filter(|t| t.is("function"))
                .and_then(|t| t.args.get(i))
                .map_or("", String::as_str);
            self.expr(arg, hint);
        }
        sig.map_or("", |t| &t.result)
    }

    fn expr(&mut self, id: Id, hint: &str) -> &'a str {
        if self.errors.len() >= MAX_ERRORS {
            return "";
        }
        if self.depth >= 200 {
            self.error(&self.b.nodes[id], "Expression too deep");
            return "";
        }
        self.depth += 1;
        let ty = self.inner(id, hint);
        self.depth -= 1;
        ty
    }

    fn inner(&mut self, id: Id, hint: &str) -> &'a str {
        let n = &self.b.nodes[id];
        let (x, y) = (n.x(), n.y());
        let types = &self.b.types;
        let actual: &str = match n.kind {
            "Name" => self.name(id, None),
            "Call" if self.b.nodes[x].kind == "Name" => self.name(x, Some(&n.children[1..])),
            "Block" => {
                let base = self.locals.len();
                // A braced expression can become a one-parameter lambda.
                let implicit = n.form == "expression"
                    && types
                        .0
                        .get(hint)
                        .is_none_or(|t| t.is("function") || t.is("parameter"));
                if implicit {
                    self.locals.push(("it", "", false));
                    self.lambda_depth += 1;
                }
                let mut result = "";
                for &child in &n.children {
                    result = self.expr(
                        child,
                        if child == n.last() && !implicit {
                            hint
                        } else {
                            ""
                        },
                    );
                }
                self.locals.truncate(base);
                if implicit {
                    self.lambda_depth -= 1;
                    return "";
                }
                return result;
            }
            "Lambda" => {
                self.lambda_depth += 1;
                self.function(n);
                self.lambda_depth -= 1;
                return "";
            }
            "Let" => {
                let init = self.expr(x, &n.declared);
                let ty = if !n.declared.is_empty() {
                    &n.declared
                } else {
                    init
                };
                for var in self.b.let_bindings(id) {
                    self.locals.push((
                        &self.b.nodes[var].text,
                        if var == id { ty } else { "" },
                        false,
                    ));
                }
                return "";
            }
            "Assign" => {
                let target = self.expr(x, "");
                self.expr(y, target);
                return "";
            }
            "Return" => {
                // A labelled return or a return in a lambda can have a different target.
                if x != 0 {
                    let expected = if n.text.is_empty() && self.lambda_depth == 0 {
                        &self.def.declared
                    } else {
                        ""
                    };
                    self.expr(x, expected);
                }
                return "";
            }
            "If" | "While" => {
                self.expr(x, "Bool");
                for &child in &n.children[1..] {
                    self.expr(child, "");
                }
                return "";
            }
            "Binary" if matches!(n.text.as_str(), "&&" | "||") => {
                self.expr(x, "Bool");
                self.expr(y, "Bool");
                "Bool"
            }
            "Sizeof" => "Uint",
            "Bool" => "Bool",
            "Char" => "Char",
            "Unit" => "()",
            "Number" => {
                if let Some(t) = types.0.get(hint)
                    && (t.accepts_integer_literal() || t.is("parameter"))
                {
                    return &t.name;
                }
                "Uint"
            }
            "Cast" => {
                self.expr(x, "");
                &n.declared
            }
            "Field" => {
                let base = self.expr(x, "");
                let Some(t) = types.0.get(base) else {
                    return "";
                };
                let rec = if t.is("pointer")
                    && (types[&t.element].record() || types[&t.element].is("parameter"))
                {
                    &types[&t.element]
                } else {
                    t
                };
                if rec.is("parameter") || rec.is("enum") {
                    return "";
                }
                if rec.is("array") || rec.is("slice") {
                    match n.text.as_str() {
                        "size" => return "Uint",
                        "ptr" => return "",
                        _ => {}
                    }
                }
                let shape = if rec.shapes.is_empty() && !rec.base.is_empty() {
                    &types[&rec.base]
                } else {
                    rec
                };
                if let Some(field) = shape
                    .shapes
                    .first()
                    .and_then(|s| s.fields.iter().find(|v| v.name == n.text))
                {
                    &field.ty
                } else {
                    self.error(
                        n,
                        format!("Value of type {base} has no field named {}", n.text),
                    );
                    return "";
                }
            }
            // Methods depend on the concrete receiver. Still check every input.
            "Call" if self.b.nodes[x].kind == "Field" => {
                self.expr(self.b.nodes[x].x(), "");
                for &arg in &n.children[1..] {
                    self.expr(arg, "");
                }
                return "";
            }
            "Index" | "Range" => {
                let base = self.expr(x, "");
                for &arg in &n.children[1..] {
                    self.expr(arg, "Uint");
                }
                if n.kind == "Range" && types.0.get(base).is_some_and(|t| t.is("pointer")) {
                    self.error(n, "Cannot slice a raw pointer without a size");
                }
                return "";
            }
            "AsmBody" => return "",
            _ => {
                for &child in &n.children {
                    self.expr(child, "");
                }
                return "";
            }
        };
        if !hint.is_empty() && !actual.is_empty() && actual != "!" && actual != hint {
            let from = &types[actual];
            let to = &types[hint];
            // A pointer to a fixed array can coerce to a slice.
            let decay = from.is("pointer")
                && to.is("slice")
                && (types[&from.element].is("array")
                    || (types[&from.element].is("parameter")
                        && (from.element != to.element || !self.signatures.contains_key(&x))));
            if !decay && !methods::overlaps(types, actual, hint) {
                self.error(n, format!("Expected {hint}, got {actual}"));
            }
        }
        actual
    }
}
