//! Inherent implementations are indexed by member name. The receiver
//! patterns must be disjoint for every pair sharing that name.
use super::*;

// Each declaration introduces its own variables, even when both spell them T.
type Term<'a> = (bool, &'a str);
#[derive(Default)]
struct Unifier<'a> {
    bindings: Map<Term<'a>, Term<'a>>,
}
impl<'a> Unifier<'a> {
    fn resolve(&self, mut t: Term<'a>) -> Term<'a> {
        while let Some(&next) = self.bindings.get(&t) {
            t = next;
        }
        t
    }
    fn occurs(
        &self,
        types: &'a Types,
        var: Term<'a>,
        other: Term<'a>,
        seen: &mut Set<Term<'a>>,
    ) -> bool {
        let t = self.resolve(other);
        if t == var {
            return true;
        }
        if !seen.insert(t) {
            return false;
        }
        let ty = &types[t.1];
        ty.parts()
            .any(|child| self.occurs(types, var, (t.0, child), seen))
    }
    fn unify(&mut self, types: &'a Types, a: Term<'a>, b: Term<'a>) -> bool {
        let (a, b) = (self.resolve(a), self.resolve(b));
        if a == b {
            return true;
        }
        let (x, y) = (&types[a.1], &types[b.1]);
        if x.is("parameter") || y.is("parameter") {
            let (var, target) = if x.is("parameter") { (a, b) } else { (b, a) };
            if !value(target.1) || self.occurs(types, var, target, &mut Set::new()) {
                return false;
            }
            self.bindings.insert(var, target);
            return true;
        }
        if !x.symbolic && !y.symbolic {
            return x.name == y.name;
        }
        x.kind == y.kind
            && x.base == y.base
            && x.args.len() == y.args.len()
            && x.length == y.length
            && x.parts()
                .zip(y.parts())
                .all(|(l, r)| self.unify(types, (a.0, l), (b.0, r)))
    }
}

pub(super) fn overlaps(types: &Types, a: &str, b: &str) -> bool {
    Unifier::default().unify(types, (false, a), (true, b))
}

pub(super) fn matches_owner(types: &Types, pattern: &str, owner: &str) -> bool {
    if types[owner].params.is_empty() {
        overlaps(types, pattern, owner)
    } else {
        types[pattern].base == owner
    }
}

// For uninstantiated functions only apply a hook if the receiver already
// determines its type arguments. Never constrain the caller's parameters.
pub(super) fn symbolic_target(types: &mut Types, def: &Node, owner: &str) -> Option<String> {
    let pointer = types.0.get(&def.declared)?;
    if !pointer.is("pointer") {
        return None;
    }
    let target = pointer.element.clone();
    let mut u = Unifier::default();
    if !u.unify(types, (false, &def.owner), (true, owner))
        || u.bindings.keys().any(|(caller, _)| *caller)
    {
        return None;
    }
    let args = u
        .bindings
        .into_iter()
        .map(|((_, param), (_, ty))| (param.to_owned(), ty.to_owned()))
        .collect();
    types.substitute(&target, &args, def.span).ok()
}

impl Checker<'_> {
    pub(super) fn register_method(&mut self, id: Id) -> Result<()> {
        let n = &self.b.nodes[id];
        let method = n.text.rsplit_once("::").unwrap().1.to_owned();
        let deref = n.form == "deref";
        self.index_method(id, &method)?;
        if deref {
            self.index_method(id, "@deref")?;
        }
        Ok(())
    }
    fn index_method(&mut self, id: Id, method: &str) -> Result<()> {
        let n = &self.b.nodes[id];
        let defs = self.methods.entry(method.into()).or_default();
        for &other in defs.iter() {
            let prev = &self.b.nodes[other];
            if overlaps(&self.b.types, &n.owner, &prev.owner) {
                return Err(n.span.err(format!(
                    "Overlapping definitions of {method} for {} and {}",
                    prev.owner, n.owner
                )));
            }
        }
        defs.push(id);
        Ok(())
    }
    // Receiver type alone selects an impl. Its parameters and the method's
    // parameters are solved together by inference after selection.
    fn select_method(&self, owner: &str, method: &str, at: Span) -> Result<Option<Id>> {
        let Some(defs) = self.methods.get(method) else {
            return Ok(None);
        };
        let mut found = None;
        for &id in defs {
            let n = &self.b.nodes[id];
            if !matches_owner(&self.b.types, &n.owner, owner) {
                continue;
            }
            if found.is_some() {
                return Err(at.err(format!(
                    "Ambiguous {owner}::{method}. Specify the receiver type arguments"
                )));
            }
            found = Some(id);
        }
        Ok(found)
    }

    pub(super) fn resolve_associated(&mut self, id: Id) -> Result<()> {
        let n = &self.b.nodes[id];
        if n.kind != "Name" || n.owner.is_empty() {
            return Ok(());
        }
        let method = n.text.rsplit_once("::").unwrap().1;
        let decl = self
            .select_method(&n.owner, method, n.span)?
            .ok_or_else(|| {
                n.span
                    .err(format!("Unknown associated function {}::{method}", n.owner))
            })?;
        self.b.nodes[id].text = self.b.nodes[decl].text.clone();
        self.check_method_args(id, decl)?;
        Ok(())
    }

    fn check_method_args(&self, site: Id, decl: Id) -> Result<()> {
        let f = &self.b.nodes[decl];
        let n = &self.b.nodes[site];
        let count = f.type_params.len() - f.impl_params;
        if !n.type_args.is_empty() && n.type_args.len() != count {
            let at = n.field.unwrap_or(n.span);
            if count == 0 {
                return Err(at.err(format!("{} is not a generic method", f.text)));
            }
            return Err(at.err(format!(
                "{} expects {count} method type argument{}, got {}",
                f.text,
                if count == 1 { "" } else { "s" },
                n.type_args.len()
            )));
        }
        Ok(())
    }

    pub(super) fn borrow_receiver(&mut self, field: Id, receiver: Id, ty: &str) -> Result<()> {
        self.a.receivers.insert(field, receiver);
        if !self.b.types[ty].agg() {
            if self.lvalue(receiver) {
                self.a.borrowed.insert(field, None);
            } else {
                let slot = self.reserve(receiver, ty)?;
                self.a.borrowed.insert(field, Some(slot));
            }
        }
        Ok(())
    }

    pub(super) fn method(
        &mut self,
        field: Id,
        scope: Id,
        hint: &str,
        inputs: &[Id],
    ) -> Result<Option<String>> {
        let n = self.b.nodes[field].clone();
        if n.kind != "Field" {
            return Ok(None);
        }
        let selected = self.member_base(field, scope, true)?;
        let Some((decl, indirect)) = selected else {
            let name = &self.a.types[&self.b.nodes[field].x()];
            if n.form == "infix" {
                return Err(n
                    .field
                    .unwrap_or(n.span)
                    .err(format!("No infix method {} on {name}", n.text)));
            }
            return Ok(None);
        };
        self.bind_method(field, scope, hint, inputs, decl, indirect)
            .map(Some)
    }

    fn bind_method(
        &mut self,
        field: Id,
        scope: Id,
        hint: &str,
        inputs: &[Id],
        decl: Id,
        indirect: bool,
    ) -> Result<String> {
        let n = self.b.nodes[field].clone();
        let receiver = n.x();
        let name = self.a.types[&receiver].clone();
        self.check_method_args(field, decl)?;
        let def = &self.b.nodes[decl];
        if n.form == "infix" && def.form != "infix" {
            return Err(n.field.unwrap_or(n.span).err(format!(
                "{} is not declared infix. Use .{}(...) instead",
                def.text, n.text
            )));
        }
        let first = &self.b.nodes[def.x()];
        if first.kind != "Parameter" || first.text != "self" {
            return Err(n.span.err(format!(
                "{} has no self parameter. Call it through the type",
                def.text
            )));
        }
        let ty = if def.type_params.is_empty() {
            let key = def.text.clone();
            self.a.targets.insert(field, key.clone());
            self.function_type(&key, field)?
        } else {
            self.b.nodes[field].owner = if indirect {
                self.b.types[&name].element.clone()
            } else {
                name.clone()
            };
            let args = self.infer_function(field, decl, scope, hint, Some(inputs))?;
            self.specialize(field, decl, args)?
        };
        self.a.types.insert(field, ty.clone());
        if indirect {
            self.a.receivers.insert(field, receiver);
        } else {
            self.borrow_receiver(field, receiver, &name)?;
        }
        Ok(ty)
    }

    // Lower the hook to an ordinary typed method call. Its receiver is
    // already checked, so neither inference nor execution evaluates it twice.
    pub(super) fn deref_call(&mut self, base: Id, scope: Id, at: Span) -> Result<Option<Id>> {
        let ty = &self.b.types[&self.a.types[&base]];
        let indirect = ty.is("pointer");
        let owner = if indirect { &ty.element } else { &ty.name };
        let Some(decl) = self.select_method(owner, "@deref", at)? else {
            return Ok(None);
        };
        let text = self.b.nodes[decl]
            .text
            .rsplit_once("::")
            .unwrap()
            .1
            .to_owned();
        let field = self.b.nodes.len();
        self.b.nodes.push(Node {
            kind: "Field",
            text,
            span: at,
            field: Some(at),
            children: vec![base],
            ..Node::default()
        });
        let signature = self.bind_method(field, scope, "", &[], decl, indirect)?;
        let pointer = self.b.types[&signature].result.clone();
        if !self.b.types[&pointer].is("pointer") {
            return Err(at.err("@deref must return a pointer"));
        }
        let call = self.b.nodes.len();
        self.b.nodes.push(Node {
            kind: "Call",
            span: at,
            children: vec![field],
            ..Node::default()
        });
        self.a.types.insert(call, pointer);
        Ok(Some(call))
    }

    // Try each wrapper before looking through it. A callable field also
    // wins over a method deeper in the chain.
    pub(super) fn member_base(
        &mut self,
        field: Id,
        scope: Id,
        call: bool,
    ) -> Result<Option<(Id, bool)>> {
        let n = self.b.nodes[field].clone();
        let mut base = n.x();
        if !self.a.types.contains_key(&base) {
            self.expr(base, scope, "")?;
        }
        let mut seen = Set::new();
        loop {
            let name = &self.a.types[&base];
            let ty = &self.b.types[name];
            let target = if ty.is("pointer") {
                &self.b.types[&ty.element]
            } else {
                ty
            };
            if call {
                if let Some(decl) = self.select_method(name, &n.text, n.span)? {
                    return Ok(Some((decl, false)));
                }
                if ty.is("pointer")
                    && let Some(decl) = self.select_method(&ty.element, &n.text, n.span)?
                {
                    return Ok(Some((decl, true)));
                }
            }
            if !self.methods.contains_key("@deref")
                || (!target.is("enum")
                    && target
                        .shapes
                        .first()
                        .is_some_and(|s| s.fields.iter().any(|f| f.name == n.text)))
                || (matches!(target.kind, "array" | "slice")
                    && matches!(n.text.as_str(), "ptr" | "size"))
            {
                return Ok(None);
            }
            let at = n.field.unwrap_or(n.span);
            if !seen.insert(target.name.clone()) {
                return Err(at.err(format!(
                    "@deref cycle while looking up {} on {}",
                    n.text, target.name
                )));
            }
            if seen.len() > 32 {
                return Err(at.err("@deref lookup exceeded 32 steps"));
            }
            let Some(ptr) = self.deref_call(base, scope, at)? else {
                return Ok(None);
            };
            let target = self.b.types[&self.a.types[&ptr]].element.clone();
            base = self.b.nodes.len();
            self.b.nodes.push(Node {
                kind: "Unary",
                text: "*".into(),
                span: at,
                children: vec![ptr],
                ..Node::default()
            });
            self.a.types.insert(base, target);
            self.b.nodes[field].children[0] = base;
        }
    }
}
