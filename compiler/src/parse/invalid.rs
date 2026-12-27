//! @invalid describes representation bits, without constructing a live value.
use super::*;

impl Parser<'_> {
    pub(super) fn invalid_patterns(
        &mut self,
        annotations: &[annotations::Annotation],
        name: &str,
    ) -> Result<()> {
        let at = annotations[0].at;
        let [field] = self.b.types[name].shapes[0].fields.as_slice() else {
            return Err(at.err("@invalid requires a single-field struct"));
        };
        let field = field.clone();
        if !primitive(&field.ty) && !self.b.types[&field.ty].is("pointer") {
            return Err(at.err("@invalid requires a primitive or pointer field"));
        }
        // Revisit the prefix with Self and the struct's type parameters in scope.
        // angle() can split >> while parsing, so keep the distance from EOF.
        let remaining = self.tokens.len() - self.i;
        let original_len = self.tokens.len();
        let owner = self.b.types.apply(name, self.params.clone());
        self.owner = Some(owner.clone());
        let mut patterns = Set::new();
        for annotation in annotations {
            let args = annotation.args.as_ref().unwrap();
            self.i = args.start + (self.tokens.len() - original_len);
            let id = self.expr(1)?;
            self.need(")")?;
            let n = &self.b.nodes[id];
            if n.kind != "Construct"
                || n.declared != owner
                || n.form != "fields"
                || n.children.len() != 1
                || self.b.nodes[n.x()].text != field.name
            {
                return Err(n.span.err(format!(
                    "Expected @invalid(Self {{ {}: constant }})",
                    field.name
                )));
            }
            let value = self.b.nodes[n.x()].x();
            let (ty, bits) = constant(self.b, value, &field.ty, 0)?;
            if ty != field.ty {
                return Err(self.b.nodes[value]
                    .span
                    .err(format!("Expected {}, got {ty}", field.ty)));
            }
            if !patterns.insert(bits) {
                return Err(n.span.err("Duplicate @invalid representation"));
            }
        }
        self.b.types.0[name].invalid = patterns.into_iter().collect();
        self.owner = None;
        self.i = self.tokens.len() - remaining;
        Ok(())
    }
}

// Use the same literal ranges, cast rules and truncation as static initializers.
// Addresses of statics are relocations and have no fixed bits at layout time.
fn constant<'a>(b: &'a Build, id: Id, hint: &'a str, depth: usize) -> Result<(&'a str, u32)> {
    let n = &b.nodes[id];
    if depth > 128 {
        return Err(n.span.err("Constant too deep"));
    }
    let invalid = || {
        n.span
            .err("@invalid requires a compile-time constant with known bits")
    };
    Ok(match n.kind {
        "Number" => {
            let ty = if !hint.is_empty() && b.types[hint].accepts_integer_literal() {
                hint
            } else {
                "Uint"
            };
            let v = number(&n.text).map_err(|e| n.span.err(e))?;
            if (ty == "Byte" && v > 255) || (ty == "Int" && v > i32::MAX as u32) {
                return Err(n.span.err(format!("Integer out of range for {ty}")));
            }
            (ty, v)
        }
        "Bool" => ("Bool", u32::from(n.text == "true")),
        "Char" => ("Char", n.value.as_bytes()[0] as u32),
        "Sizeof" if b.types[&n.declared].ready => ("Uint", b.types[&n.declared].bytes),
        "Unary" if n.text == "-" => {
            let (ty, bits) = constant(b, n.x(), "Uint", depth + 1)?;
            if !(ty == "Int" || (b.nodes[n.x()].kind == "Number" && bits <= 1 << 31)) {
                return Err(invalid());
            }
            ("Int", bits.wrapping_neg())
        }
        "Cast" => {
            let (from, bits) = constant(b, n.x(), "", depth + 1)?;
            let to = &b.types[&n.declared];
            if !b.types[from].cast(to) {
                return Err(n.span.err(format!("Cannot cast {from} to {}", to.name)));
            }
            (
                &n.declared,
                match to.kind {
                    "byte" => bits & 255,
                    "char" => bits & 127,
                    "bool" => u32::from(bits != 0),
                    _ => bits,
                },
            )
        }
        _ => return Err(invalid()),
    })
}
