use super::*;
use regex::Regex;
use std::sync::LazyLock;
pub const TOKEN_PATTERN: &str = r#"(?:@!(?:memory|stack|include)|(?:@!|!@)repo)\b[^\n]*|@|\\|\s+|//[^\n]*|"(?:\\[^\n]|[^"\\\n])*"?|'(?:\\[^\n]|[^'\\\n])*'?|\.\.|[.\[\]]|[a-zA-Z_][a-zA-Z_0-9]*|0[xX][0-9a-fA-F]+|0[bB][01]+|[0-9]+|::|->|==|!=|>=|<=|&&|\|\||<<|>>|[{}(),;:+*%/=&|^!<>-]"#;
pub const KEYWORDS: &str = "mod use export typealias impl inline noinline infix asm fn struct enum let mut return match if else loop while break continue static as sizeOf Byte Uint Word Bool Int Char true false _";
pub fn lex(source: &str, tokens: &mut Vec<Token>, tolerant: bool) -> Result<()> {
    lex_with_origins(source, tokens, tolerant, &[])
}

// Check physical adjacency as we consume each line, including skipped comments.
// Counting doc lines afterwards cannot detect an include inside a comment block.
pub(crate) fn lex_with_origins(
    source: &str,
    tokens: &mut Vec<Token>,
    tolerant: bool,
    origins: &[Origin],
) -> Result<()> {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("^(?:{TOKEN_PATTERN})")).unwrap());
    static RAW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^(?:(?:;[^\n]*|'[^'\n]*'?|"[^"\n]*"?|[^;}'"\n]+)+|\n)"#).unwrap()
    });
    let (mut headers, mut depth, mut asm) = (vec![], 0i32, false);
    let mut continued_line = None;
    let mut doc_lines = Vec::new();
    let mut line_start = true;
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
        if !body && line_start && text.starts_with("//") {
            if text.starts_with("////") {
                doc_lines.clear();
            } else if let Some(line) = text.strip_prefix("///") {
                let line = line.trim_end_matches('\r');
                doc_lines.push(line.strip_prefix(' ').unwrap_or(line));
            }
            // A plain // line neither contributes text nor ends the group.
        } else if !body && text == "\\" {
            doc_lines.clear();
            // Escape exactly one physical newline. A further blank line
            // still terminates a complete statement.
            let tail = rest[1..].trim_start_matches([' ', '\t']);
            if tail.starts_with('\n') || tail.starts_with("\r\n") {
                continued_line = Some(loc.line + 1);
            } else if !tolerant {
                return Err(loc.err("Expected a newline after the continuation backslash"));
            }
        } else if !text.trim().is_empty() && (body || !text.starts_with("//")) {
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
                    b'@' if text.starts_with("@!memory") => "memory",
                    b'@' if text.starts_with("@!stack") => "stack",
                    b'@' if text.starts_with("@!include") => "include",
                    b'@' | b'!' if text.starts_with("@!repo") || text.starts_with("!@repo") => {
                        "repo"
                    }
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
            let docs = if !body && line_start {
                doc_lines.join("\n")
            } else {
                String::new()
            };
            doc_lines.clear();
            tokens.push(Token {
                kind,
                docs,
                continued: continued_line.take() == Some(loc.line),
                end_line: None,
                global: None,
                text: text.into(),
                span: loc,
            });
        }
        if !text.trim().is_empty() {
            line_start = false;
        }
        for ch in text.chars() {
            if ch == '\n' {
                if !doc_lines.is_empty()
                    && (line_start
                        || (!origins.is_empty()
                            && !matches!(origins.get(loc.line - 1..=loc.line),
                            Some([a, b]) if a.file == b.file && a.line + 1 == b.line)))
                {
                    doc_lines.clear();
                }
                line_start = true;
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
        docs: String::new(),
        continued: false,
        end_line: None,
        global: None,
        text: String::new(),
        span: loc,
    });
    Ok(())
}
#[derive(Serialize)]
pub struct Origin {
    pub file: String,
    line: usize,
    delta: isize,
    end: usize,
}
impl Build {
    pub(crate) fn source_file(&self, at: Span) -> Option<&str> {
        self.origins
            .get(at.line.checked_sub(1)?)
            .map(|r| r.file.as_str())
    }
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
    UntilValue,
    Expression,
    Alias,
    Module,
    Import,
    UntilBrace,
    StructName,
    StructParams,
    UnitStruct,
}
#[derive(Default)]
struct FileScope {
    depth: usize,
    item: Declaration,
    complete: bool,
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
            // A generic return type and '=' can share the >= token.
            (UntilBrace | UntilValue, "=" | ">=") => self.item = Expression,
            (Expression, "asm") => {}
            (_, "static") => self.item = UntilValue,
            (_, "typealias") => self.item = Alias,
            (_, "use" | "export") => self.item = Import,
            (_, "mod") => self.item = Module,
            (_, "inline" | "infix" | "fn" | "enum" | "impl" | "asm") => self.item = UntilBrace,
            (_, "struct") => self.item = StructName,
            // A unit struct can omit the semicolon.
            (StructName, _) if token.kind == "identifier" => self.item = UnitStruct,
            (UnitStruct, "<") => self.item = StructParams,
            (StructParams, ">") => self.item = UnitStruct,
            (UntilBrace | UnitStruct | Module, "}") | (_, ";") => self.item = Boundary,
            _ => {}
        }
        self.complete = match self.item {
            Module => token.kind == "identifier",
            Import => token.kind == "identifier" || matches!(text, "}" | "*" | "_"),
            Alias => {
                token.kind == "identifier"
                    || primitive(text)
                    || matches!(text, ")" | ">" | ">>" | "!")
            }
            Expression => {
                matches!(token.kind, "identifier" | "number" | "string" | "character")
                    || primitive(text)
                    || matches!(text, "true" | "false" | ")" | "]" | "}")
            }
            _ => false,
        };
    }
    fn ends_before(&self, next: Option<&Token>) -> bool {
        self.depth == 0
            && self.complete
            && next.is_none_or(|n| {
                matches!(n.kind, "end" | "include" | "repo" | "memory" | "stack")
                    || matches!(
                        n.text.as_str(),
                        "@" | "fn"
                            | "inline"
                            | "infix"
                            | "asm"
                            | "impl"
                            | "struct"
                            | "enum"
                            | "static"
                            | "mod"
                            | "use"
                            | "export"
                            | "typealias"
                    )
            })
    }
    fn at_boundary(&self) -> bool {
        self.depth == 0 && matches!(self.item, Declaration::Boundary | Declaration::UnitStruct)
    }
}

// Module collection removes imports and flattens nested modules.
// Preserve declaration boundaries before that reordering. Only the parser
// stream receives virtual terminators, leaving source and editor spans intact.
pub(crate) fn declaration_tokens(tokens: Vec<Token>) -> Vec<Token> {
    let mut scope = FileScope::default();
    let mut out = Vec::with_capacity(tokens.len());
    let mut tokens = tokens.into_iter().peekable();
    while let Some(t) = tokens.next() {
        scope.observe(&t);
        let terminate = scope.ends_before(tokens.peek())
            && tokens.peek().is_none_or(|next| next.starts_line_after(&t));
        let mut span = t.span;
        out.push(t);
        if terminate {
            span.col += span.end - span.start;
            span.start = span.end;
            out.push(Token {
                kind: "operator",
                text: ";".into(),
                span,
                ..Default::default()
            });
            scope = FileScope::default();
        }
    }
    out
}

// GitHub's web and clone URLs identify the same repository. Canonicalize
// before alias checks so two spellings cannot bypass an include guard.
pub(crate) fn repository(url: &str) -> Option<String> {
    let (host, path) = url.split_once("://")?.1.split_once('/')?;
    let path = path.strip_suffix('/').unwrap_or(path);
    if !valid_path(&format!("/{path}")) {
        return None;
    }
    if host.eq_ignore_ascii_case("github.com") {
        let (org, name) = path.split_once('/')?;
        if name.contains('/') || org.contains(['.', '_']) {
            return None;
        }
        let full = path.to_ascii_lowercase();
        return Some(format!(
            "https://github.com/{}.git",
            full.strip_suffix(".git").unwrap_or(&full)
        ));
    }
    path.ends_with(".git")
        .then(|| url.trim_end_matches('/').into())
}

pub(crate) fn revision(mut repo: String, rev: Option<&str>) -> Option<String> {
    if let Some(rev) = rev.filter(|r| *r != "master") {
        if rev
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "(),".contains(c))
            || rev.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return None;
        }
        repo.push('@');
        repo.push_str(&rev.replace('%', "%25").replace('#', "%23"));
    }
    Some(repo)
}

#[derive(Default)]
struct Expansion {
    memory: Option<(u32, Span)>,
    stack_size: Option<(u32, Span)>,
    // Each repository owns an alias table. The empty key is the editor project.
    repos: Map<String, Map<String, String>>,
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
        resolver: &project::Resolver,
    ) -> Result<()> {
        static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*@!include\s*\(([^()]*)\)\s*;?\s*(?://.*)?\s*$").unwrap()
        });
        static REPO: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"^\s*(?:@!|!@)repo\s*\(\s*([a-zA-Z_][a-zA-Z_0-9]*)\s*,\s*(https?://[a-zA-Z0-9.-]+(?::[0-9]+)?/[a-zA-Z0-9./_-]+)\s*(?:,\s*([^(),\s]+)\s*)?\)\s*;?\s*(?://.*)?\s*$").unwrap()
        });
        let owner = path.rsplit_once('#').map_or("", |p| p.0);
        self.stack.push(path.into());
        let mut tokens = vec![];
        lex(src, &mut tokens, true)?;
        let mut tokens = tokens.iter().peekable();
        let mut start = 0;
        for (i, text) in src.split('\n').enumerate() {
            let len = text.encode_utf16().count();
            while let Some(t) = tokens.next_if(|t| {
                t.span.line == i + 1 && !matches!(t.kind, "include" | "repo" | "memory" | "stack")
            }) {
                self.scope.observe(t);
            }
            if let Some(t) = tokens.next_if(|t| t.span.line == i + 1) {
                let err = |reason: String| Diagnostic {
                    at: t.span,
                    reason,
                    file: Some(path.into()),
                };
                if !t.continued && self.scope.ends_before(tokens.peek().copied()) {
                    self.scope = FileScope::default();
                }
                if !self.scope.at_boundary() {
                    return Err(err(format!(
                        "@!{} is only allowed at the top level of a file",
                        t.kind
                    )));
                }
                if matches!(t.kind, "memory" | "stack") {
                    if path != "/main" || self.stack.len() != 1 {
                        return Err(err(
                            "Only the application entry file may configure memory or stack".into(),
                        ));
                    }
                    let key = format!("@!{}", t.kind);
                    let spec = text
                        .split("//")
                        .next()
                        .unwrap()
                        .trim()
                        .trim_end_matches(';')
                        .trim_end();
                    let size = spec
                        .strip_prefix(&key)
                        .and_then(|s| s.trim().strip_prefix('('))
                        .and_then(|s| s.strip_suffix(')'))
                        .and_then(parse_size)
                        .ok_or_else(|| err(format!("Expected {key}(size) in bytes, KiB or MiB")))?;
                    let setting = if t.kind == "memory" {
                        &mut self.memory
                    } else {
                        &mut self.stack_size
                    };
                    if setting.replace((size, t.span)).is_some() {
                        return Err(err(format!("Duplicate {key}")));
                    }
                    start += len + 1;
                    continue;
                }
                if t.kind == "repo" {
                    let m = REPO.captures(text).ok_or_else(|| {
                        err("Expected !@repo(alias, https://host/path.git) or !@repo(alias, https://host/path.git, revision) on its own line".into())
                    })?;
                    let repo = repository(&m[2]).ok_or_else(|| {
                        err(
                            "Expected a repository URL like https://github.com/owner/repo.git"
                                .into(),
                        )
                    })?;
                    // Source keys are <repository>[@revision]#/path. Keep the
                    // original key for master, including an explicit master.
                    let repo = revision(repo, m.get(3).map(|v| v.as_str()))
                        .ok_or_else(|| err("Invalid repository revision".into()))?;
                    let repo = resolver.resolve(repo);
                    let aliases = self.repos.entry(owner.into()).or_default();
                    if let Some(prev) = aliases.get(&m[1])
                        && prev != &repo
                    {
                        return Err(err(format!(
                            "Repository alias {} already refers to {prev}",
                            &m[1]
                        )));
                    }
                    aliases.insert(m[1].into(), repo);
                    start += len + 1;
                    continue;
                }
                let m = INCLUDE.captures(text).ok_or_else(|| {
                    err("Expected @!include(/path/to/file) on its own line".into())
                })?;
                let spec = m[1].trim();
                let invalid = || err("Expected an absolute project path or alias/path".into());
                let slash = spec.find('/').ok_or_else(invalid)?;
                let (alias, file) = spec.split_at(slash);
                if !valid_path(file) {
                    return Err(invalid());
                }
                let url = if alias.is_empty() {
                    owner
                } else {
                    self.repos
                        .get(owner)
                        .and_then(|a| a.get(alias))
                        .ok_or_else(|| {
                            err(format!(
                                "Unknown repository alias {alias}. Declare it with @!repo first"
                            ))
                        })?
                };
                // The source provider sees opaque keys. Aliases of the same
                // repository share cycle checks, include guards and origins.
                let key = if url.is_empty() {
                    file.into()
                } else {
                    // Remote package names omit the optional extension and
                    // the directory entry filename.
                    let stem = file
                        .strip_suffix(".ember")
                        .or_else(|| file.strip_suffix(".mbr"))
                        .unwrap_or(file);
                    let package = stem
                        .strip_suffix("/index")
                        .filter(|s| !s.is_empty() && stem != file)
                        .unwrap_or(stem);
                    format!("{url}#{package}")
                };
                let mut local = None;
                if url.starts_with("path:") {
                    let base = project::local_name(&key);
                    for suffix in [".mbr", ".ember", "/index.mbr", "/index.ember"] {
                        if let Some(text) = read(&format!("{base}{suffix}")) {
                            if local.is_some() {
                                return Err(err(format!("Ambiguous include: {base}")));
                            }
                            local = Some((format!("{key}{suffix}"), text));
                        }
                    }
                    if local.is_none() {
                        return Err(err(format!("File not found: {base}")));
                    }
                }
                let name = local
                    .as_ref()
                    .map_or(key.as_str(), |(path, _)| path.as_str());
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
                    let body = match &local {
                        Some((_, text)) => text.clone(),
                        None => read(name).ok_or_else(|| err(format!("File not found: {name}")))?,
                    };
                    self.size += body.encode_utf16().count();
                    if self.size > 1_000_000 {
                        return Err(err("Include expansion limit exceeded".into()));
                    }
                    included.insert(name.into());
                    self.visit(name, &body, read, included, resolver)?;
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
pub fn parse_size(s: &str) -> Option<u32> {
    let s = s.trim();
    let (digits, unit) = if let Some(d) = s.strip_suffix("MiB") {
        (d, 1048576)
    } else if let Some(d) = s.strip_suffix("KiB") {
        (d, 1024)
    } else {
        (s.strip_suffix('B').unwrap_or(s), 1)
    };
    digits.trim().parse::<u32>().ok()?.checked_mul(unit)
}
pub fn expand(b: &mut Build, read: &mut impl FnMut(&str) -> Option<String>) -> Result<()> {
    let mut e = Expansion {
        repos: std::mem::take(&mut b.repos),
        ..Default::default()
    };
    if !e.repos.is_empty() || b.source.contains("@!") || b.source.contains("!@repo") {
        e.visit(
            if b.library { "/lib.mbr" } else { "/main" },
            &b.source,
            &mut |key| {
                let source = read(key);
                if source.is_none() && key.contains('#') {
                    b.missing = Some(key.to_owned());
                }
                source
            },
            &mut b.included,
            &b.resolver,
        )?;
        if !b.included.is_empty()
            || !e.repos.is_empty()
            || e.memory.is_some()
            || e.stack_size.is_some()
        {
            b.repos = e.repos;
            b.source = e.rows.join("\n");
            b.origins = e.origins;
        }
    }
    let first = Span {
        line: 1,
        col: 1,
        ..Default::default()
    };
    let error = |at: Span, msg: String| Diagnostic {
        at,
        file: Some("/main".into()),
        reason: msg,
    };
    let cap = b.target.memory.unwrap_or(ember_cpu::STACK_TOP);
    let (mem, at) = e.memory.unwrap_or((cap, first));
    let stack_cap = b.target.stack.unwrap_or(mem);
    let (stack, st) = e
        .stack_size
        .unwrap_or((b.target.stack.unwrap_or(65536), at));
    if mem > cap || cap > ember_cpu::STACK_TOP || mem == 0 || mem % 4 != 0 {
        return Err(error(
            at,
            format!(
                "Memory request {mem} bytes must be word aligned and fit the target limit of {} bytes",
                cap.min(ember_cpu::STACK_TOP)
            ),
        ));
    }
    if stack > stack_cap || stack < 8 || stack >= mem || stack % 4 != 0 {
        return Err(error(
            st,
            format!(
                "Stack request {stack} bytes must be word aligned, at least 8 bytes, within the target limit of {stack_cap} and smaller than {mem} bytes of memory. Set @!stack(...)"
            ),
        ));
    }
    b.memory_bytes = mem;
    b.stack_bytes = stack;
    Ok(())
}

// Keep each module's original spelling for Tokens and the debugger. The
// resolver feeds a separate, qualified token stream into the parser.
pub(crate) fn append_module(
    b: &mut Build,
    path: &str,
    text: &str,
    read: &mut impl FnMut(&str) -> Option<String>,
    at: Span,
) -> Result<Vec<Token>> {
    if b.origins.is_empty() {
        let mut start = 0;
        for (i, line) in b.source.split('\n').enumerate() {
            let end = start + line.encode_utf16().count();
            b.origins.push(Origin {
                file: if b.library { "/lib.mbr" } else { "/main" }.into(),
                line: i + 1,
                delta: 0,
                end,
            });
            start = end + 1;
        }
    }
    if !b.included.insert(path.into()) {
        return Err(at.err(format!(
            "Already loaded {path}. Use one module declaration per file"
        )));
    }
    let offset = b.source.encode_utf16().count() + 1;
    if b.included.len() > 1024 || offset + text.encode_utf16().count() > 1_000_000 {
        return Err(at.err("Module expansion limit exceeded"));
    }
    let mut e = Expansion {
        repos: std::mem::take(&mut b.repos),
        offset,
        size: offset + text.encode_utf16().count(),
        ..Default::default()
    };
    e.visit(
        path,
        text,
        &mut |key| {
            let src = read(key);
            if src.is_none() && key.contains('#') {
                b.missing = Some(key.into());
            }
            src
        },
        &mut b.included,
        &b.resolver,
    )?;
    b.repos = e.repos;
    let body = e.rows.join("\n");
    let lines = b.origins.len();
    b.source.push('\n');
    b.source.push_str(&body);
    if e.origins.is_empty() {
        e.origins.push(Origin {
            file: path.into(),
            line: 1,
            delta: -(offset as isize),
            end: 0,
        });
    }
    b.origins.extend(e.origins);
    let shift = |s: &mut Span| {
        s.start += offset;
        s.end += offset;
        s.line += lines;
    };
    let mut tokens = vec![];
    lex_with_origins(&body, &mut tokens, false, &b.origins[lines..]).map_err(|mut err| {
        shift(&mut err.at);
        err
    })?;
    for t in &mut tokens {
        shift(&mut t.span);
    }
    b.tokens.pop();
    b.tokens.extend_from_slice(&tokens);
    tokens.pop();
    Ok(tokens)
}
