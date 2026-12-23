use super::*;
use regex::Regex;
use std::sync::LazyLock;
pub const TOKEN_PATTERN: &str = r#"@!include\b[^\n]*|\s+|//[^\n]*|"(?:\\[^\n]|[^"\\\n])*"?|'(?:\\[^\n]|[^'\\\n])*'?|\.\.|[.\[\]]|[a-zA-Z_][a-zA-Z_0-9]*|0[xX][0-9a-fA-F]+|0[bB][01]+|[0-9]+|::|->|==|!=|>=|<=|&&|\|\||<<|>>|[{}(),;:+*%/=&|^!<>-]"#;
pub const KEYWORDS: &str = "impl defer asm fn struct enum let mut return if else loop while break continue io static as sizeof byte uint bool int char true false _";
pub fn lex(source: &str, tokens: &mut Vec<Token>, tolerant: bool) -> Result<()> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("^(?:{TOKEN_PATTERN})")).unwrap());
    static RAW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(?:(?:;[^\n]*|'[^'\n]*'?|"[^"\n]*"?|[^;}'"\n]+)+|\n)"#).unwrap()
    });
    let (mut headers, mut depth, mut asm) = (vec![], 0i32, false);
    let mut rest = source;
    let mut loc = Span {
        start: 0,
        end: 0,
        line: 1,
        col: 1,
    };
    while !rest.is_empty() {
        let body = asm && !rest.starts_with('}');
        let re = if body { &RAW } else { &RE };
        let text = if let Some(m) = re.find(rest) {
            m.as_str()
        } else {
            let ch = rest.chars().next().unwrap();
            if !tolerant {
                loc.end = loc.start + ch.len_utf16();
                return Err(loc.err(format!("Unexpected character {ch}")));
            }
            &rest[..ch.len_utf8()]
        };
        loc.end = loc.start + text.encode_utf16().count();
        if !text.trim().is_empty() && (body || !text.starts_with("//")) {
            let kind = if body {
                "assembly"
            } else {
                if text == "asm" {
                    headers.push(depth)
                }
                if text == "{" && headers.last() == Some(&depth) {
                    headers.pop();
                    asm = true
                }
                if text == "}" {
                    asm = false
                }
                match text {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth -= 1,
                    _ => {}
                }
                match text.as_bytes()[0] {
                    b'@' if text.starts_with("@!include") => "include",
                    b'"' => "string",
                    b'\'' => "character",
                    b'0'..=b'9' => "number",
                    b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                        if KEYWORDS.split_whitespace().any(|x| x == text) {
                            "keyword"
                        } else {
                            "identifier"
                        }
                    }
                    _ => "operator",
                }
            };
            tokens.push(Token {
                kind,
                text: text.into(),
                span: loc,
            });
        }
        for ch in text.chars() {
            if ch == '\n' {
                loc.line += 1;
                loc.col = 1
            } else {
                loc.col += ch.len_utf16()
            }
        }
        loc.start = loc.end;
        rest = &rest[text.len()..];
    }
    tokens.push(Token {
        kind: "end",
        text: String::new(),
        span: loc,
    });
    Ok(())
}
#[derive(Serialize)]
pub struct Origin {
    file: String,
    line: usize,
    delta: isize,
    end: usize,
}
impl Build {
    pub fn translate(&self, e: &mut Diagnostic) {
        let Some(row) = self.origins.get(e.at.line.saturating_sub(1)) else {
            return;
        };
        let last = self
            .origins
            .partition_point(|r| r.end as isize - r.delta < e.at.end as isize);
        e.at.start = e.at.start.saturating_add_signed(row.delta);
        e.at.end = self
            .origins
            .get(last)
            .filter(|r| r.file == row.file)
            .map_or(row.end, |r| e.at.end.saturating_add_signed(r.delta))
            .max(e.at.start);
        e.at.line = row.line;
        e.file = Some(row.file.clone());
    }
}
pub fn valid_path(s: &str) -> bool {
    s.strip_prefix('/').is_some_and(|s| {
        s.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
    })
}
// Track declaration boundaries across expanded files. Only Ember tokens can
// open or close a scope. Comments, literals and assembly text are opaque.
#[derive(Default)]
enum Declaration {
    #[default]
    Boundary,
    UntilSemicolon,
    UntilBrace,
    StructName,
    StructParams,
    UnitStruct,
}
#[derive(Default)]
struct FileScope {
    depth: usize,
    item: Declaration,
}
impl FileScope {
    fn observe(&mut self, token: &Token) {
        if token.kind == "assembly" {
            return;
        }
        let text = token.text.as_str();
        match text {
            "(" | "{" | "[" => self.depth += 1,
            ")" | "}" | "]" => self.depth = self.depth.saturating_sub(1),
            _ => {}
        }
        if self.depth != 0 {
            return;
        }
        use Declaration::*;
        match (&self.item, text) {
            // A static initializer can itself end in a closing brace.
            (_, "io" | "static") => self.item = UntilSemicolon,
            (_, "fn" | "enum" | "impl" | "asm") => self.item = UntilBrace,
            (_, "struct") => self.item = StructName,
            // A unit struct can omit the semicolon.
            (StructName, _) if token.kind == "identifier" => self.item = UnitStruct,
            (UnitStruct, "<") => self.item = StructParams,
            (StructParams, ">") => self.item = UnitStruct,
            (UntilBrace | UnitStruct, "}") | (_, ";") => self.item = Boundary,
            _ => {}
        }
    }
    fn at_boundary(&self) -> bool {
        self.depth == 0 && matches!(self.item, Declaration::Boundary | Declaration::UnitStruct)
    }
}

#[derive(Default)]
struct Expansion {
    scope: FileScope,
    stack: Vec<String>,
    rows: Vec<String>,
    offset: usize,
    size: usize,
    origins: Vec<Origin>,
}
impl Expansion {
    fn visit(
        &mut self,
        path: &str,
        src: &str,
        read: &mut impl FnMut(&str) -> Option<String>,
        included: &mut Set<String>,
    ) -> Result<()> {
        static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*@!include\s*\(([^()]*)\)\s*;?\s*(?://.*)?\s*$").unwrap()
        });
        self.stack.push(path.into());
        let mut tokens = vec![];
        lex(src, &mut tokens, true)?;
        let mut tokens = tokens.iter().peekable();
        let mut start = 0;
        for (i, text) in src.split('\n').enumerate() {
            let len = text.encode_utf16().count();
            while let Some(t) = tokens.next_if(|t| t.span.line == i + 1 && t.kind != "include") {
                self.scope.observe(t);
            }
            if let Some(t) = tokens.next_if(|t| t.span.line == i + 1) {
                let err = |reason: String| Diagnostic {
                    at: t.span,
                    reason,
                    file: Some(path.into()),
                };
                if !self.scope.at_boundary() {
                    return Err(err(
                        "@!include is only allowed at the top level of a file".into()
                    ));
                }
                let m = INCLUDE.captures(text).ok_or_else(|| {
                    err("Expected @!include(/path/to/file) on its own line".into())
                })?;
                let name = m[1].trim();
                if !valid_path(name) {
                    return Err(err(
                        "Expected an absolute project path such as /lib/math".into()
                    ));
                }
                if self.stack.iter().any(|v| v == name) {
                    return Err(err(format!(
                        "Include cycle: {} → {name}",
                        self.stack.join(" → ")
                    )));
                }
                // Active paths are cycles. A completed dependency contributes
                // no rows, but its directive still advances the source offset.
                if !included.contains(name) {
                    if self.stack.len() >= 64 || included.len() >= 1024 {
                        return Err(err("Include expansion limit exceeded".into()));
                    }
                    let body = read(name).ok_or_else(|| err(format!("File not found: {name}")))?;
                    self.size += body.encode_utf16().count();
                    if self.size > 1_000_000 {
                        return Err(err("Include expansion limit exceeded".into()));
                    }
                    included.insert(name.into());
                    self.visit(name, &body, read, included)?;
                }
            } else {
                self.rows.push(text.into());
                self.origins.push(Origin {
                    file: path.into(),
                    line: i + 1,
                    delta: start as isize - self.offset as isize,
                    end: start + len,
                });
                self.offset += len + 1;
            }
            start += len + 1;
        }
        self.stack.pop();
        Ok(())
    }
}
pub fn expand(b: &mut Build, read: &mut impl FnMut(&str) -> Option<String>) -> Result<()> {
    if b.source.contains("@!include") {
        let mut e = Expansion::default();
        e.visit("/main", &b.source, read, &mut b.included)?;
        if !b.included.is_empty() {
            b.source = e.rows.join("\n");
            b.origins = e.origins;
        }
    }
    Ok(())
}
