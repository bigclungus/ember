//! Check facts that hold for every substitution. Only intern symbolic types:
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
            nodes: &c.b.nodes,
            types: &mut c.b.types,
            ambiguous: &c.b.ambiguous_globs,
            methods: &c.methods,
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
    nodes: &'a [Node],
    types: &'a mut Types,
    ambiguous: &'a Map<String, String>,
    methods: &'a Map<String, Vec<Id>>,
    a: &'a Analysis,
    def: &'a Node,
    locals: Vec<(&'a str, String, bool)>,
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
            self.locals.push(("it", String::new(), false));
        }
        for &id in params {
            let p = &self.nodes[id];
            if self.locals[base..].iter().any(|l| l.0 == p.text) {
                self.error(p, format!("Duplicate parameter {}", p.text));
            }
            let inline = f.inline && !p.noinline && self.types[&p.declared].is("function");
            self.locals.push((&p.text, p.declared.clone(), inline));
        }
        self.expr(body, &f.declared);
        self.locals.truncate(base);
    }

    fn local(&self, n: &Node) -> Option<(String, bool)> {
        if n.absolute || !n.owner.is_empty() {
            return None;
        }
        self.locals
            .iter()
            .rev()
            .find(|l| l.0 == n.text)
            .map(|l| (l.1.clone(), l.2))
    }

    fn name(&mut self, id: Id, args: Option<&[Id]>) -> String {
        let n = &self.nodes[id];
        let signature = self.signatures.get(&id);
        let name = n.global.as_deref().unwrap_or(&n.text);
        let local = self.local(n);
        if local.is_none()
            && let Some(reason) = self.ambiguous.get(name)
        {
            self.error(n, reason);
            return String::new();
        }
        let target = if !n.owner.is_empty() {
            let method = n.text.rsplit_once("::").unwrap().1;
            let candidates = self.candidates(&n.owner, method);
            if candidates.is_empty() {
                self.error(n, format!("Unknown associated function {name}"));
            }
            // Specialization may select a different implementation.
            candidates
                .first()
                .copied()
                .filter(|_| candidates.len() == 1)
        } else {
            self.a.templates.get(name).copied().or_else(|| {
                self.a
                    .functions
                    .get(name)
                    .map(|f| f.template.unwrap_or(f.node))
            })
        };
        if local.is_none()
            && let Some(id) = target
        {
            let def = &self.nodes[id];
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
                    let p = params.get(i).map(|&v| &self.nodes[v]);
                    let input = &self.nodes[arg];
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
                return signature
                    .map_or(&def.declared, |s| s.last().unwrap())
                    .clone();
            }
            return String::new();
        }
        let ty = if let Some((ty, _)) = local {
            ty
        } else if let Some(&g) = self.a.globals.get(name) {
            self.nodes[g].declared.clone()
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
            String::new()
        };
        let Some(args) = args else { return ty };
        let sig = self.types.0.get(&ty).cloned();
        if let Some(t) = &sig {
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
                .as_ref()
                .filter(|t| t.is("function"))
                .and_then(|t| t.args.get(i))
                .map_or("", String::as_str);
            self.expr(arg, hint);
        }
        sig.map_or_else(String::new, |t| t.result)
    }

    fn candidates(&self, owner: &str, method: &str) -> Vec<Id> {
        self.methods
            .get(method)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&id| {
                let pattern = &self.nodes[id].owner;
                methods::matches_owner(self.types, pattern, owner)
            })
            .collect()
    }

    fn construct(&mut self, n: &Node, hint: &str) -> String {
        let mut ty = n.declared.as_str();
        let open = !self.types[ty].params.is_empty();
        if open && self.types.0.get(hint).is_some_and(|t| t.base == ty) {
            ty = hint;
        }
        let is_enum = self.types[ty].is("enum");
        let Ok(shapes) = self.types.record_shapes(ty, n.span) else {
            return String::new();
        };
        let Some(shape) = shapes.into_iter().find(|s| !is_enum || s.name == n.value) else {
            self.error(n, format!("Unknown variant {}", n.text));
            return String::new();
        };
        if shape.form != n.form {
            self.error(
                n,
                format!("{} requires {} construction", n.text, shape.form),
            );
        }
        let mut fields: Map<_, _> = shape.fields.into_iter().map(|f| (f.name, f.ty)).collect();
        for &init in &n.children {
            let arg = &self.nodes[init];
            if let Some(expected) = fields.shift_remove(&arg.text) {
                self.expr(arg.x(), &expected);
            } else {
                self.error(
                    arg,
                    format!("Unknown or duplicate field {} on {}", arg.text, n.text),
                );
                self.expr(arg.x(), "");
            }
        }
        if !fields.is_empty() {
            self.error(
                n,
                format!(
                    "Missing fields on {}: {}",
                    n.text,
                    fields.into_keys().collect::<Vec<_>>().join(", ")
                ),
            );
        }
        if open && ty == n.declared {
            String::new()
        } else {
            ty.to_owned()
        }
    }

    fn member(&mut self, n: &Node, args: Option<&[Id]>) -> String {
        let mut hints = Vec::new();
        let result = self.resolve_member(n, args.map(|a| a.len()), &mut hints);
        // Even when the receiver is unconstrained, errors inside arguments
        // (including lambdas) can be independent of the chosen method.
        for (i, &arg) in args.unwrap_or_default().iter().enumerate() {
            self.expr(arg, hints.get(i).map_or("", String::as_str));
        }
        result
    }

    fn resolve_member(
        &mut self,
        n: &Node,
        arity: Option<usize>,
        hints: &mut Vec<String>,
    ) -> String {
        let mut base = self.expr(n.x(), "");
        let mut seen = Set::new();
        loop {
            let Some(t) = self.types.0.get(&base) else {
                return String::new();
            };
            if t.is("parameter") {
                return String::new();
            }
            let indirect = t.is("pointer");
            let target = if indirect { &self.types[&t.element] } else { t };
            if target.is("parameter") {
                return String::new();
            }
            let rec = if target.record() { target } else { t };
            if let Some(count) = arity {
                let mut candidates = self.candidates(&base, &n.text);
                if indirect {
                    candidates.extend(self.candidates(&t.element, &n.text));
                }
                if let [id] = candidates.as_slice() {
                    let def = &self.nodes[*id];
                    let params = &def.children[..def.children.len() - 1];
                    if params.first().is_none_or(|&p| self.nodes[p].text != "self") {
                        self.error(
                            n,
                            format!(
                                "{} has no self parameter. Call it through the type",
                                def.text
                            ),
                        );
                        return String::new();
                    }
                    if params.len() != count + 1 {
                        self.error(
                            n,
                            format!(
                                "{} expects {} arguments, got {}",
                                def.text,
                                params.len() - 1,
                                count
                            ),
                        );
                    }
                    let expected = def.type_params.len() - def.impl_params;
                    if !n.type_args.is_empty() && n.type_args.len() != expected {
                        self.error(
                            n,
                            format!(
                                "{} expects {expected} method type arguments, got {}",
                                def.text,
                                n.type_args.len()
                            ),
                        );
                    }
                    hints.extend(params[1..].iter().map(|&p| self.nodes[p].declared.clone()));
                    return def.declared.clone();
                }
                if !candidates.is_empty() {
                    return String::new();
                }
            }
            if matches!(rec.kind, "array" | "slice") {
                match n.text.as_str() {
                    "size" => return "Uint".into(),
                    "ptr" => return self.types.ptr(&rec.element.clone()),
                    _ => {}
                }
            }
            let receiver = target.name.clone();
            let is_enum = rec.is("enum");
            let owner = rec.name.clone();
            if !is_enum
                && let Ok(shapes) = self.types.record_shapes(&owner, n.span)
                && let Some(field) = shapes
                    .first()
                    .and_then(|s| s.fields.iter().find(|v| v.name == n.text))
            {
                if let Some(count) = arity {
                    let ty = &self.types[&field.ty];
                    if ty.is("parameter") {
                        return String::new();
                    }
                    if !ty.is("function") {
                        self.error(n, "Expected a function");
                        return String::new();
                    }
                    *hints = ty.args.clone();
                    let result = ty.result.clone();
                    if count != hints.len() {
                        self.error(
                            n,
                            format!("{} expects {} arguments, got {count}", n.text, hints.len()),
                        );
                    }
                    return result;
                }
                return field.ty.clone();
            }
            let hooks = self.candidates(&receiver, "@deref");
            if let [id] = hooks.as_slice() {
                let Some(target) =
                    methods::symbolic_target(self.types, &self.nodes[*id], &receiver)
                else {
                    return String::new();
                };
                if !seen.insert(receiver) || seen.len() > 32 {
                    self.error(n, "@deref cycle or lookup limit reached");
                    return String::new();
                }
                base = target;
                continue;
            }
            if !hooks.is_empty() {
                return String::new();
            }
            let advice = if is_enum {
                " Use switch to narrow the variant."
            } else {
                ""
            };
            let kind = if arity.is_some() {
                "method or callable field"
            } else {
                "field"
            };
            self.errors.push(n.field.unwrap_or(n.span).err(format!(
                "In {} · Value of type `{base}` has no {kind} named `{}`.{advice}",
                self.def.text, n.text
            )));
            return String::new();
        }
    }

    fn expr(&mut self, id: Id, hint: &str) -> String {
        if self.errors.len() >= MAX_ERRORS {
            return String::new();
        }
        if self.depth >= 200 {
            self.error(&self.nodes[id], "Expression too deep");
            return String::new();
        }
        self.depth += 1;
        let ty = self.inner(id, hint);
        self.depth -= 1;
        ty
    }

    fn inner(&mut self, id: Id, hint: &str) -> String {
        let n = &self.nodes[id];
        let (x, y) = (n.x(), n.y());
        let actual: String = match n.kind {
            "Name" => self.name(id, None),
            "Call" if self.nodes[x].kind == "Name" => self.name(x, Some(&n.children[1..])),
            "Block" => {
                let base = self.locals.len();
                // A braced expression can become a one-parameter lambda.
                let implicit = n.form == "expression"
                    && self
                        .types
                        .0
                        .get(hint)
                        .is_none_or(|t| t.is("function") || t.is("parameter"));
                if implicit {
                    self.locals.push(("it", String::new(), false));
                    self.lambda_depth += 1;
                }
                let mut result = String::new();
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
                    return String::new();
                }
                return result;
            }
            "Lambda" => {
                self.lambda_depth += 1;
                self.function(n);
                self.lambda_depth -= 1;
                return String::new();
            }
            "Let" => {
                let init = self.expr(x, &n.declared);
                let ty = if !n.declared.is_empty() {
                    n.declared.clone()
                } else {
                    init
                };
                for var in Build::bindings_in(self.nodes, id) {
                    self.locals.push((
                        &self.nodes[var].text,
                        if var == id { ty.clone() } else { String::new() },
                        false,
                    ));
                }
                return String::new();
            }
            "Assign" => {
                let target = self.expr(x, "");
                self.expr(y, &target);
                return String::new();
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
                return String::new();
            }
            "If" | "While" => {
                self.expr(x, "Bool");
                let expected = if n.kind == "If" && n.children.len() == 3 {
                    hint
                } else {
                    ""
                };
                for &child in &n.children[1..] {
                    self.expr(child, expected);
                }
                return String::new();
            }
            "Match" => {
                let input = self.expr(x, "");
                let pointer = self.types.0.get(&input).is_some_and(|t| t.is("pointer"));
                let shapes = self
                    .types
                    .0
                    .get(&input)
                    .map(|_| self.types.switch_subject(&input))
                    .filter(|t| t.is("enum"))
                    .map(|t| t.name.clone())
                    .and_then(|ty| self.types.record_shapes(&ty, n.span).ok());
                let mut outer = Vec::new();
                for &aid in &n.children[1..] {
                    let arm = &self.nodes[aid];
                    let saved = self.locals.len();
                    let mut known = Map::new();
                    if arm.text != "_"
                        && let Some(shapes) = &shapes
                    {
                        if let Some(shape) = shapes.iter().find(|s| s.name == arm.value) {
                            match pattern_fields(self.nodes, arm.x(), shape) {
                                Ok(fields) => {
                                    for (var, field) in fields {
                                        let ty = if pointer {
                                            self.types.ptr(&field.ty)
                                        } else {
                                            field.ty.clone()
                                        };
                                        known.insert(var, ty);
                                    }
                                }
                                Err(d) => self.error(arm, d.reason),
                            }
                        } else {
                            self.error(arm, format!("Unknown variant {}", arm.text));
                        }
                    }
                    for var in Build::pattern_names(self.nodes, arm.x()) {
                        self.locals.push((
                            &self.nodes[var].text,
                            known.shift_remove(&var).unwrap_or_default(),
                            false,
                        ));
                    }
                    self.expr(arm.y(), if n.form == "letElse" { "" } else { hint });
                    if n.form == "letElse" && aid == y {
                        outer = self.locals.split_off(saved);
                    } else {
                        self.locals.truncate(saved);
                    }
                }
                self.locals.extend(outer);
                return String::new();
            }
            "Switch" => {
                let subject = self.expr(x, "");
                for &aid in &n.children[1..] {
                    let arm = &self.nodes[aid];
                    let bind = &self.nodes[arm.x()];
                    let saved = self.locals.len();
                    if bind.kind == "Bind" && arm.text != "_" {
                        // Inside the arm the subject denotes a variant payload.
                        // Never apply the enclosing enum's field rules to it.
                        self.locals.push((&bind.text, String::new(), false));
                    } else if bind.kind == "Bind" && !subject.is_empty() {
                        self.locals.push((&bind.text, subject.clone(), false));
                    }
                    self.expr(arm.y(), hint);
                    self.locals.truncate(saved);
                }
                return String::new();
            }
            "Construct" => self.construct(n, hint),
            "Binary" if matches!(n.text.as_str(), "&&" | "||") => {
                self.expr(x, "Bool");
                self.expr(y, "Bool");
                "Bool".into()
            }
            "Binary" if matches!(n.text.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") => {
                let left = self.expr(x, "");
                self.expr(y, &left);
                if let Some(t) = self.types.0.get(&left) {
                    let def = if t.base.is_empty() {
                        t
                    } else {
                        &self.types[&t.base]
                    };
                    if t.is("enum")
                        && (!matches!(n.text.as_str(), "==" | "!=")
                            || def.shapes.iter().any(|s| !s.fields.is_empty()))
                    {
                        self.error(n, format!("Cannot compare {left}"));
                    }
                }
                "Bool".into()
            }
            "Sizeof" => "Uint".into(),
            "Bool" => "Bool".into(),
            "Char" => "Char".into(),
            "Unit" => "()".into(),
            "Number" => {
                if let Some(t) = self.types.0.get(hint)
                    && (t.accepts_integer_literal() || t.is("parameter"))
                {
                    return t.name.clone();
                }
                "Uint".into()
            }
            "Cast" => {
                let input = self.expr(x, "");
                if let Some(t) = self.types.0.get(&input) {
                    let to = &self.types[&n.declared];
                    if !t.is("parameter")
                        && !to.is("parameter")
                        && !t.cast(to)
                        && !(matches!(t.kind, "slice" | "array")
                            && to.is("pointer")
                            && methods::overlaps(self.types, &t.element, &to.element))
                    {
                        self.error(n, format!("Cannot cast {input} to {}", n.declared));
                    }
                }
                n.declared.clone()
            }
            "Field" => self.member(n, None),
            "Call" if self.nodes[x].kind == "Field" => {
                self.member(&self.nodes[x], Some(&n.children[1..]))
            }
            "Unary" if matches!(n.text.as_str(), "&" | "*") => {
                let base = self.expr(x, "");
                let Some(t) = self.types.0.get(&base) else {
                    return String::new();
                };
                if n.text == "&" {
                    self.types.ptr(&base)
                } else if t.is("pointer") {
                    t.element.clone()
                } else if let [id] = self.candidates(&base, "@deref").as_slice() {
                    methods::symbolic_target(self.types, &self.nodes[*id], &base)
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            }
            "Index" | "Range" => {
                let base = self.expr(x, "");
                for &arg in &n.children[1..] {
                    if arg != 0 {
                        self.expr(arg, "Uint");
                    }
                }
                let Some(t) = self.types.0.get(&base) else {
                    return String::new();
                };
                if n.kind == "Range" && t.is("pointer") {
                    self.error(n, "Cannot slice a raw pointer without a size");
                    return String::new();
                }
                if n.kind == "Index" && matches!(t.kind, "pointer" | "slice" | "array") {
                    t.element.clone()
                } else {
                    String::new()
                }
            }

            "AsmBody" => return String::new(),
            _ => {
                for &child in &n.children {
                    self.expr(child, "");
                }
                return String::new();
            }
        };
        if !hint.is_empty() && !actual.is_empty() && actual != "!" && actual != hint {
            let types = &*self.types;
            let from = &types[&actual];
            let to = &types[hint];
            // A pointer to a fixed array can coerce to a slice.
            let decay = from.is("pointer")
                && to.is("slice")
                && (types[&from.element].is("array")
                    || (types[&from.element].is("parameter")
                        && (from.element != to.element || !self.signatures.contains_key(&x))));
            if !decay && !methods::overlaps(types, &actual, hint) {
                self.error(n, format!("Expected {hint}, got {actual}"));
            }
        }
        actual
    }
}
