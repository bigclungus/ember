//! Declaration prefixes share one grammar. Module collection needs the target
//! before resolving imports. Struct arguments need the later type environment.
use super::*;
use std::ops::Range;

#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) enum Kind {
    Test,
    Invalid,
    Deref,
}

pub(crate) struct Annotation {
    pub kind: Kind,
    pub at: Span,
    pub args: Option<Range<usize>>,
}

pub(crate) fn prefix(ts: &[Token], i: &mut usize) -> Result<Vec<Annotation>> {
    let mut annotations = Vec::new();
    while ts.get(*i).is_some_and(|t| t.text == "@") {
        let mut at = ts[*i].span;
        let name = ts
            .get(*i + 1)
            .filter(|t| t.kind == "identifier")
            .ok_or_else(|| at.err("Expected an annotation name after @"))?;
        at.end = name.span.end;
        let kind = match name.text.as_str() {
            "test" => Kind::Test,
            "invalid" => Kind::Invalid,
            "deref" => Kind::Deref,
            other => return Err(at.err(format!("Unknown annotation @{other}"))),
        };
        *i += 2;
        let args = if ts.get(*i).is_some_and(|t| t.text == "(") {
            *i += 1;
            let start = *i;
            let mut depth = 1;
            loop {
                let Some(t) = ts.get(*i).filter(|t| t.kind != "end") else {
                    return Err(at.err(format!("Unclosed arguments to @{}", name.text)));
                };
                *i += 1;
                match t.text.as_str() {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            Some(start..*i - 1)
        } else {
            None
        };
        annotations.push(Annotation { kind, at, args });
    }
    let target = ts.get(*i).map(|t| t.text.as_str());
    let mut test = false;
    let mut deref = false;
    for annotation in &annotations {
        let at = annotation.at;
        match annotation.kind {
            Kind::Test => {
                if test {
                    return Err(at.err("Duplicate @test"));
                }
                if annotation.args.is_some() {
                    return Err(at.err("@test takes no arguments"));
                }
                if target != Some("fn") {
                    return Err(at.err("@test applies only to a function"));
                }
                test = true;
            }
            Kind::Deref => {
                if deref {
                    return Err(at.err("Duplicate @deref"));
                }
                if annotation.args.is_some() {
                    return Err(at.err("@deref takes no arguments"));
                }
                if !matches!(target, Some("fn" | "inline" | "asm")) {
                    return Err(at.err("@deref applies only to a method"));
                }
                deref = true;
            }
            Kind::Invalid => {
                if annotation.args.as_ref().is_none_or(Range::is_empty) {
                    return Err(at.err("@invalid requires a representation in parentheses"));
                }
                if target != Some("struct") {
                    return Err(at.err("@invalid applies only to a struct"));
                }
            }
        }
    }
    if test && deref {
        return Err(annotations[0].at.err("@test and @deref cannot be combined"));
    }
    Ok(annotations)
}
