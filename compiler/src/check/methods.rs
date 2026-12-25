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

impl Checker<'_> {
    pub(super) fn register_method(&mut self, id: Id) -> Result<()> {
        let n = &self.b.nodes[id];
        let (_, method) = n.text.rsplit_once("::").unwrap();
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
    // A concrete target binds every implementation parameter. With omitted
    // arguments the ordinary call checker supplies the remaining evidence.
    fn select_method(
        &self,
        owner: &str,
        method: &str,
        at: Span,
    ) -> Result<Option<(Id, Vec<String>)>> {
        let Some(defs) = self.methods.get(method) else {
            return Ok(None);
        };
        let ty = &self.b.types[owner];
        let mut found = None;
        for &id in defs {
            let n = &self.b.nodes[id];
            let mut u = Unifier::default();
            if !ty.params.is_empty() {
                if self.b.types[&n.owner].base != owner {
                    continue;
                }
            } else if !u.unify(&self.b.types, (false, &n.owner), (true, owner)) {
                continue;
            }
            if found.is_some() {
                return Err(at.err(format!(
                    "Ambiguous {owner}::{method}. Specify the receiver type arguments"
                )));
            }
            let args = n
                .type_params
                .iter()
                .map(|p| u.resolve((false, p)).1.to_string())
                .collect::<Vec<_>>();
            let partial = args.iter().any(|arg| self.b.types[arg].symbolic);
            found = Some((id, if partial { vec![] } else { args }));
        }
        Ok(found)
    }

    pub(super) fn resolve_associated(&mut self, id: Id) -> Result<()> {
        let n = &self.b.nodes[id];
        if n.kind != "Name" || n.owner.is_empty() {
            return Ok(());
        }
        let method = n.text.rsplit_once("::").unwrap().1;
        let (decl, args) = self
            .select_method(&n.owner, method, n.span)?
            .ok_or_else(|| {
                n.span
                    .err(format!("Unknown associated function {}::{method}", n.owner))
            })?;
        self.b.nodes[id].text = self.b.nodes[decl].text.clone();
        self.b.nodes[id].type_args = args;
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

    pub(super) fn method(&mut self, field: Id, scope: Id) -> Result<Option<String>> {
        let n = self.b.nodes[field].clone();
        if n.kind != "Field" {
            return Ok(None);
        }
        let receiver = n.x();
        let name = self.check(receiver, scope, "", Address)?;
        let mut selected = self.select_method(&name, &n.text, n.span)?;
        let indirect = selected.is_none() && self.b.types[&name].is("pointer");
        if indirect {
            selected = self.select_method(&self.b.types[&name].element, &n.text, n.span)?;
        }
        let Some((decl, args)) = selected else {
            if n.form == "infix" {
                return Err(n
                    .field
                    .unwrap_or(n.span)
                    .err(format!("No infix method {} on {name}", n.text)));
            }
            return Ok(None);
        };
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
            self.specialize(field, decl, args)?
        };
        self.a.types.insert(field, ty.clone());
        if indirect {
            self.a.receivers.insert(field, receiver);
        } else {
            self.borrow_receiver(field, receiver, &name)?;
        }
        Ok(Some(ty))
    }
}
