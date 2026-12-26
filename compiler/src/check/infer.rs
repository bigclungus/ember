//! Local inference at a use site. A solution maps the parameters of one
//! declaration to concrete types. The usual checker still validates every
//! argument against the final specialization, including conversions.
use super::*;

#[derive(Default)]
struct Solution(Map<String, String>);

impl Solution {
    fn learn(&mut self, types: &Types, pattern: &str, actual: &str, at: Span) -> Result<()> {
        if pattern.is_empty() || actual.is_empty() || actual == "!" || !types[pattern].symbolic {
            return Ok(());
        }
        let p = &types[pattern];
        let a = &types[actual];
        if p.is("parameter") {
            // An outer call's signature may itself be only partially known.
            // Never export one of its unresolved parameters into an instance.
            if !a.symbolic && value(actual) {
                if let Some(prev) = self.0.get(pattern)
                    && prev != actual
                {
                    return Err(at.err(format!(
                        "Conflicting types for {pattern}: {prev} and {actual}"
                    )));
                }
                self.0.insert(pattern.into(), actual.into());
            }
        } else if p.is("slice") && a.is("pointer") && types[&a.element].is("array") {
            self.learn(types, &p.element, &types[&a.element].element, at)?;
        } else if p.kind == a.kind
            && p.base == a.base
            && p.length == a.length
            && p.args.len() == a.args.len()
        {
            if !p.element.is_empty() {
                self.learn(types, &p.element, &a.element, at)?;
            }
            for (formal, found) in p.args.iter().zip(&a.args) {
                self.learn(types, formal, found, at)?;
            }
            if p.is("function") {
                self.learn(types, &p.result, &a.result, at)?;
            }
        }
        Ok(())
    }

    fn finish(
        &self,
        params: &[String],
        name: &str,
        span: Span,
        impl_params: usize,
    ) -> Result<Vec<String>> {
        let mut args = Vec::with_capacity(params.len());
        for param in params {
            let Some(ty) = self.0.get(param) else {
                // A method name already includes the receiver's parameters.
                let example = if impl_params == params.len() {
                    name.to_owned()
                } else {
                    format!("{name}<{}>", params[impl_params..].join(", "))
                };
                return Err(span.err(format!("Cannot infer {param} for {name}. Specify type arguments for {example} or provide an expected type")));
            };
            args.push(ty.clone());
        }
        Ok(args)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Evidence {
    Fixed,
    Literal,
    Contextual,
    Callback,
}

struct Input {
    expr: Id,
    pattern: String,
    receiver: bool,
}

impl Checker<'_> {
    pub(super) fn implicit_template(&self, node: &Node) -> Option<Id> {
        let name = node.global.as_ref().unwrap_or(&node.text);
        if node.kind != "Name"
            || (!node.type_args.is_empty() && node.owner.is_empty())
            || !node.absolute && self.env.iter().any(|frame| frame.contains_key(&node.text))
        {
            return None;
        }
        self.a.templates.get(name).copied()
    }

    pub(super) fn infer_function(
        &mut self,
        id: Id,
        template: Id,
        scope: Id,
        hint: &str,
        call: Option<&[Id]>,
    ) -> Result<Vec<String>> {
        let f = self.b.nodes[template].clone();
        let site = &self.b.nodes[id];
        let skip = usize::from(site.kind == "Field");
        let params = &f.children[skip..f.children.len() - 1];
        let at = site.field.unwrap_or(site.span);
        let mut solution = Solution::default();
        if !f.owner.is_empty() {
            solution.learn(&self.b.types, &f.owner, &site.owner, at)?;
            for (param, arg) in f.type_params[f.impl_params..].iter().zip(&site.type_args) {
                solution.0.insert(param.clone(), arg.clone());
            }
            // Fully specified calls use ordinary argument checking and coercions.
            if solution.0.len() == f.type_params.len() {
                return Ok(f
                    .type_params
                    .iter()
                    .map(|p| solution.0[p].clone())
                    .collect());
            }
        }
        if let Some(args) = call {
            self.mark_callbacks(template, args, skip);
            if params.len() != args.len() {
                return Err(at.err(format!("{} expects {} arguments", f.text, params.len())));
            }
            solution.learn(&self.b.types, &f.declared, hint, at)?;
            let inputs = params
                .iter()
                .zip(args)
                .map(|(&p, &expr)| {
                    let param = &self.b.nodes[p];
                    Input {
                        expr,
                        pattern: param.declared.clone(),
                        receiver: param.text == "self" && !f.owner.is_empty(),
                    }
                })
                .collect();
            self.infer_inputs(scope, &mut solution, inputs)?;
        } else if let Some(sig) = self.b.types.0.get(hint).filter(|s| s.is("function")) {
            // A function reference has no value arguments. Match the expected
            // function pointer signature, including its return type.
            for (&p, actual) in params.iter().zip(&sig.args) {
                solution.learn(&self.b.types, &self.b.nodes[p].declared, actual, at)?;
            }
            solution.learn(&self.b.types, &f.declared, &sig.result, at)?;
        }
        solution.finish(&f.type_params, &f.text, at, f.impl_params)
    }

    pub(super) fn infer_record(&mut self, n: &Node, scope: Id, hint: &str) -> Result<String> {
        let base = self.b.types[&n.declared].clone();
        if base.params.is_empty() {
            return Ok(n.declared.clone());
        }
        let pattern = if n.open_owner {
            n.owner.clone()
        } else {
            self.b.types.apply(&n.declared, base.params.clone())
        };
        let bindings = base
            .params
            .iter()
            .cloned()
            .zip(self.b.types[&pattern].args.iter().cloned())
            .collect();
        let mut params = Set::new();
        self.b.types.parameters_in(&pattern, &mut params);
        let params = params.into_iter().collect::<Vec<_>>();
        let shape = base
            .shapes
            .iter()
            .find(|s| !base.is("enum") || s.name == n.value)
            .ok_or_else(|| n.span.err(format!("Unknown variant {}", n.text)))?;
        let mut inputs = vec![];
        for &init in &n.children {
            let field = &self.b.nodes[init];
            let member = shape
                .fields
                .iter()
                .find(|f| f.name == field.text)
                .ok_or_else(|| {
                    field
                        .span
                        .err(format!("Unknown field {} on {}", field.text, n.text))
                })?;
            inputs.push(Input {
                expr: field.x(),
                pattern: self.b.types.substitute(&member.ty, &bindings, n.span)?,
                receiver: false,
            });
        }
        let mut solution = Solution::default();

        solution.learn(&self.b.types, &pattern, hint, n.span)?;
        self.infer_inputs(scope, &mut solution, inputs)?;
        let args = solution.finish(&params, &n.declared, n.span, 0)?;
        let bindings = params.into_iter().zip(args).collect();
        let ty = self.b.types.substitute(&pattern, &bindings, n.span)?;
        self.b.types.layout(&ty, n.span)?;
        Ok(ty)
    }

    // Look through nested expressions without type checking them twice.
    // In max(1, id(byte_var)), the byte is stronger evidence than 1.
    fn evidence(&self, id: Id, depth: usize) -> Evidence {
        use Evidence::*;
        if depth >= 64 {
            return Contextual;
        }
        let n = &self.b.nodes[id];
        let children = match n.kind {
            "Name" if self.implicit_template(n).is_some() => return Contextual,
            "Number" | "String" => return Literal,
            "Block" | "Lambda" => return Callback,
            "Unary" if n.text == "&" => &n.children[..],
            "Call" if self.implicit_template(&self.b.nodes[n.x()]).is_some() => &n.children[1..],
            "Construct" if !self.b.types[&n.declared].params.is_empty() => &n.children[..],
            "Init" | "Tuple" | "Repeat" | "Array" => &n.children[..],
            "Binary" => {
                return n
                    .children
                    .iter()
                    .map(|&i| self.evidence(i, depth + 1))
                    .min()
                    .unwrap_or(Fixed);
            }
            _ => return Fixed,
        };
        children
            .iter()
            .map(|&i| self.evidence(i, depth + 1))
            .max()
            .unwrap_or(Contextual)
    }

    fn infer_inputs(
        &mut self,
        scope: Id,
        solution: &mut Solution,
        mut inputs: Vec<Input>,
    ) -> Result<()> {
        // Parameter annotations are evidence even if the lambda itself
        // needs a type from another argument before its body can be checked.
        for input in &inputs {
            let n = &self.b.nodes[input.expr];
            let sig = &self.b.types[&input.pattern];
            if n.kind == "Lambda" && sig.is("function") {
                for (&p, formal) in n.children[..n.children.len() - 1].iter().zip(&sig.args) {
                    let arg = &self.b.nodes[p];
                    solution.learn(&self.b.types, formal, &arg.declared, arg.span)?;
                }
            }
        }

        // Take concrete evidence before defaulting integer literals. Context
        // dependent expressions (especially callbacks) can then use it.
        // This order affects type checking only, never runtime evaluation.
        inputs.sort_by_cached_key(|input| self.evidence(input.expr, 0));
        for input in inputs {
            let at = self.b.nodes[input.expr].span;
            let pattern = self.b.types.substitute(&input.pattern, &solution.0, at)?;
            if !self.b.types[&pattern].symbolic {
                // Already constrained. Leave this expression to normal contextual checking.
                continue;
            }
            let actual = self.expr(input.expr, scope, &pattern)?;
            let formal = if input.receiver && !self.b.types[&actual].is("pointer") {
                &self.b.types[&input.pattern].element
            } else {
                &input.pattern
            };
            solution.learn(&self.b.types, formal, &actual, at)?;
        }
        Ok(())
    }

    // Expressions used for inference have already allocated their temporaries,
    // lambdas and specializations. Apply the final coercion without revisiting them.
    pub(super) fn argument(&mut self, id: Id, scope: Id, expected: &str) -> Result<String> {
        if let Some(actual) = self.a.types.get(&id).cloned() {
            return Ok(self.coerce(id, actual, expected));
        }
        self.expr(id, scope, expected)
    }
}
