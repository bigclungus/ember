//! Complete from the live lexical scope plus the most recent workspace index.
//! A syntax error in the expression being typed must not require a good build.
use super::*;
use ember_compiler::Token;
use lsp::CompletionItemKind as Kind;

pub(super) fn module(path: &str) -> String {
    let path = path.replace("std://", "std/");
    let stem = path.rsplit_once('.').map_or(path.as_str(), |(p, _)| p);
    let (dir, leaf) = stem.rsplit_once('/').unwrap_or(("", stem));
    if matches!(leaf, "lib" | "mod" | "main") {
        dir
    } else {
        stem
    }
    .replace('/', "::")
}

fn at(ts: &[Token], i: usize) -> &str {
    ts.get(i).map_or("", |t| t.text.as_str())
}

// Skip a balanced parameter list, including the lexer’s combined >> token.
fn skip(ts: &[Token], start: usize) -> usize {
    let mut depth = 0i32;
    for (i, t) in ts.iter().enumerate().skip(start) {
        match t.text.as_str() {
            "(" | "<" | "[" => depth += 1,
            ")" | ">" | "]" => depth -= 1,
            ">>" => depth -= 2,
            "{" | "}" | ";" | "=" | "fn" | "let" => return i,
            _ => (),
        }
        if depth <= 0 {
            return i + 1;
        }
    }
    ts.len()
}

pub(super) fn after_arguments(ts: &[Token], i: usize) -> usize {
    if at(ts, i) == "<" { skip(ts, i) } else { i }
}

pub(super) struct Member {
    owner: String,
    name: String,
    ty: String,
    docs: String,
    variant: bool,
}

// Collect only direct members. Commas in generic arguments, tuples, function
// signatures or variant payloads cannot begin another field or variant.
pub(super) fn record_members(
    ts: &[Token],
    i: usize,
    owner: &str,
    variant: bool,
    out: &mut Vec<Member>,
) {
    let start = after_arguments(ts, i + 1);
    if at(ts, start) != "{" {
        return;
    }
    let mut start = start + 1;
    let mut depth = 0i32;
    for (i, t) in ts.iter().enumerate().skip(start) {
        match t.text.as_str() {
            "," | "}" | "" if depth == 0 => {
                if start < i
                    && ts[start].kind == "identifier"
                    && (variant || at(ts, start + 1) == ":")
                {
                    out.push(Member {
                        owner: owner.into(),
                        name: ts[start].text.clone(),
                        ty: ts[start + 1 + usize::from(!variant)..i]
                            .iter()
                            .map(|x| x.text.as_str())
                            .collect(),
                        docs: ts[start].docs.clone(),
                        variant,
                    });
                }
                if t.text != "," {
                    break;
                }
                start = i + 1;
            }
            "{" | "(" | "<" | "[" => depth += 1,
            "}" | ")" | ">" | "]" => depth = (depth - 1).max(0),
            ">>" => depth = (depth - 2).max(0),
            "fn" | "struct" | "enum" | "impl" => break,
            _ => (),
        }
    }
}

#[derive(Default)]
struct Scope {
    values: BTreeMap<String, String>,
    types: BTreeSet<String>,
    imports: BTreeMap<String, String>,
    globs: Vec<String>,
    owner: String,
    module: String,
}

fn type_name(ts: &[Token], mut i: usize) -> String {
    while matches!(at(ts, i), "*" | "&" | "::") {
        i += 1
    }
    let start = i;
    while at(ts, i + 1) == "::" && ts.get(i + 2).is_some_and(|t| t.kind == "identifier") {
        i += 2
    }
    ts.get(start..=i)
        .unwrap_or_default()
        .iter()
        .map(|t| t.text.as_str())
        .collect()
}

// A use may end at a newline and nested groups share the same enclosing path.
fn imports(scope: &mut Scope, ts: &[Token]) {
    let mut parents = vec![];
    let mut path = String::new();
    for (i, t) in ts.iter().enumerate() {
        match t.text.as_str() {
            "{" => parents.push(path.clone()),
            "," => path = parents.last().cloned().unwrap_or_default(),
            "}" => {
                if parents.pop().is_none() {
                    break;
                }
                path = parents.last().cloned().unwrap_or_default();
            }
            "::" => {
                if !path.is_empty() {
                    path.push_str("::")
                }
            }
            "*" => {
                scope.globs.push(path.trim_end_matches("::").into());
                if parents.is_empty() {
                    break;
                }
            }
            "as" => (),
            _ if t.kind == "identifier" || t.text == "_" => {
                if i == 0 || at(ts, i - 1) != "as" {
                    path.push_str(&t.text)
                }
                if !matches!(at(ts, i + 1), "::" | "as") {
                    if t.text != "_" {
                        scope.imports.insert(t.text.clone(), path.clone());
                    }
                    if parents.is_empty() {
                        break;
                    }
                }
            }
            _ => break,
        }
    }
}

fn generics(scope: &mut Scope, ts: &[Token], i: usize) -> usize {
    let end = after_arguments(ts, i);
    if end > i {
        for tok in &ts[i + 1..end] {
            if tok.kind == "identifier" {
                scope.types.insert(tok.text.clone());
            }
        }
    }
    end
}

fn signature(ts: &[Token], i: usize, scope: &mut Scope, owner: &str) {
    let mut j = generics(scope, ts, i + 1);
    if at(ts, i) == "impl" {
        scope.owner = type_name(ts, j);
        return;
    }
    if at(ts, i) == "mod" {
        if at(ts, j + 1) == "{" {
            scope.module = at(ts, j).into()
        }
        return;
    }
    let name = at(ts, j);
    j = generics(scope, ts, j + 1);
    if at(ts, j) == "::" {
        scope.owner = name.into();
        j = generics(scope, ts, j + 2);
    }
    if at(ts, i) != "fn" || at(ts, j) != "(" {
        return;
    }
    j += 1;
    while j < ts.len() && !matches!(at(ts, j), ")" | "{" | "=" | "fn" | "") {
        if at(ts, j) == "noinline" {
            j += 1
        }
        let name = at(ts, j);
        if name == "self" {
            scope.values.insert(
                name.into(),
                if scope.owner.is_empty() {
                    owner.into()
                } else {
                    scope.owner.clone()
                },
            );
        } else if at(ts, j + 1) == ":" {
            scope.values.insert(name.into(), type_name(ts, j + 2));
        }
        while j < ts.len() && !matches!(at(ts, j), "," | ")" | "{" | ";" | "fn" | "=") {
            j = if matches!(at(ts, j), "(" | "<" | "[") {
                skip(ts, j)
            } else {
                j + 1
            };
        }
        if at(ts, j) != "," {
            break;
        }
        j += 1;
    }
}

fn owner(scopes: &[Scope]) -> &str {
    scopes
        .iter()
        .rev()
        .find_map(|s| (!s.owner.is_empty()).then_some(s.owner.as_str()))
        .unwrap_or("")
}

fn expand(scopes: &[Scope], path: &str) -> String {
    let (head, rest) = path.split_once("::").unwrap_or((path, ""));
    let head = if head == "Self" {
        owner(scopes)
    } else {
        scopes
            .iter()
            .rev()
            .find_map(|s| s.imports.get(head))
            .map_or(head, String::as_str)
    };
    if rest.is_empty() {
        head.into()
    } else {
        format!("{head}::{rest}")
    }
}

fn binding(scopes: &[Scope], name: &str) -> Option<String> {
    scopes
        .iter()
        .rev()
        .find_map(|s| s.values.get(name))
        .map(|t| expand(scopes, t))
}

fn inferred(ts: &[Token], i: usize, scopes: &[Scope], index: &Index, path: &str) -> String {
    match ts.get(i).map(|x| x.kind) {
        Some("number") => return "Uint".into(),
        Some("character") => return "Char".into(),
        _ => (),
    }
    if matches!(at(ts, i), "true" | "false") {
        return "Bool".into();
    }
    let name = type_name(ts, i);
    if let Some(ty) = binding(scopes, &name) {
        return ty;
    }
    let name = expand(scopes, &name);
    if let Some((parent, _)) = name.rsplit_once("::")
        && parent
            .rsplit("::")
            .next()
            .is_some_and(|p| p.starts_with(char::is_uppercase))
    {
        return parent.into();
    }
    if name
        .rsplit("::")
        .next()
        .is_some_and(|n| n.starts_with(char::is_uppercase))
    {
        return name;
    }
    if let Some(s) = index.lookup(path, &name, ts.get(i).map_or(0, |t| t.span.line))
        && s.kind == SymbolKind::Function
        && let Some((_, ret)) = s.detail.rsplit_once("):")
    {
        return ret
            .trim_start()
            .trim_start_matches(['&', '*'])
            .split(['<', ' ', '=', ';'])
            .next()
            .unwrap_or("")
            .to_owned();
    }
    String::new()
}

fn lexical(ts: &[Token], index: &Index, path: &str) -> Vec<Scope> {
    let mut stack = vec![Scope::default()];
    let mut header = Scope::default();
    for (i, t) in ts.iter().enumerate() {
        match t.text.as_str() {
            "fn" | "struct" | "enum" | "typealias" | "impl" | "mod" => {
                header = Scope::default();
                signature(ts, i, &mut header, owner(&stack));
            }
            "{" => stack.push(std::mem::take(&mut header)),
            "}" => {
                if stack.len() > 1 {
                    stack.pop();
                }
                header = Scope::default();
            }
            ";" => header = Scope::default(),
            "use" => imports(stack.last_mut().unwrap(), &ts[i + 1..]),
            "let" | "static" => {
                let j = i + 1 + usize::from(at(ts, i + 1) == "mut");
                let scope = stack.last_mut().unwrap();
                if matches!(at(ts, j), "(" | "[") {
                    for token in &ts[j + 1..skip(ts, j)] {
                        if token.kind == "identifier" {
                            scope.values.insert(token.text.clone(), String::new());
                        }
                    }
                } else if ts.get(j).is_some_and(|t| t.kind == "identifier") {
                    let ty = match at(ts, j + 1) {
                        ":" => type_name(ts, j + 2),
                        "=" => inferred(ts, j + 2, &stack, index, path),
                        _ => String::new(),
                    };
                    stack
                        .last_mut()
                        .unwrap()
                        .values
                        .insert(ts[j].text.clone(), ty);
                }
            }
            _ => (),
        }
    }
    stack.push(header);
    stack
}

struct Choices<'a> {
    query: &'a str,
    range: lsp::Range,
    entries: BTreeMap<String, (u8, lsp::CompletionItem)>,
}

impl Choices<'_> {
    fn add(&mut self, rank: u8, name: &str, kind: Kind, detail: &str, docs: &str, insert: &str) {
        if name.is_empty()
            || !name
                .get(..self.query.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(self.query))
        {
            return;
        }
        if self.entries.get(name).is_some_and(|(old, _)| *old <= rank) {
            return;
        }
        self.entries.insert(
            name.into(),
            (
                rank,
                lsp::CompletionItem {
                    label: name.into(),
                    kind: Some(kind),
                    detail: Some(detail.into()),
                    documentation: (!docs.is_empty())
                        .then(|| lsp::Documentation::String(docs.into())),
                    // GPUI's default range is the entire trigger sequence. It may
                    // include module or receiver names and punctuation, or only the
                    // final keystroke when reopening the menu in the middle of a word.
                    filter_text: Some(self.query.into()),
                    text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                        range: self.range,
                        new_text: insert.into(),
                    })),
                    ..Default::default()
                },
            ),
        );
    }
    fn symbol(&mut self, rank: u8, name: &str, s: &Symbol, types_only: bool) {
        let kind = match s.kind {
            SymbolKind::Type if s.detail.starts_with("enum ") => Kind::ENUM,
            SymbolKind::Type => Kind::STRUCT,
            SymbolKind::Module => Kind::MODULE,
            _ if types_only => return,
            SymbolKind::Function => Kind::FUNCTION,
            _ => Kind::VARIABLE,
        };
        self.add(rank, name, kind, &s.detail, &s.docs, name)
    }
    fn finish(self) -> Vec<lsp::CompletionItem> {
        let mut entries: Vec<_> = self.entries.into_values().collect();
        entries.sort_by(|(a, x), (b, y)| {
            let key = |rank: &u8, item: &lsp::CompletionItem| {
                (*rank, !item.label.starts_with(self.query), item.label.len())
            };
            key(a, x)
                .cmp(&key(b, y))
                .then_with(|| x.label.cmp(&y.label))
        });
        entries
            .into_iter()
            .take(150)
            .map(|(_, item)| item)
            .collect()
    }
}

fn code_before(line: &str, asm: bool) -> bool {
    let mut quote = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q {
                quote = None
            }
        } else if matches!(c, '\'' | '"') {
            quote = Some(c)
        } else if asm && c == ';' || !asm && c == '/' && chars.peek() == Some(&'/') {
            return false;
        }
    }
    quote.is_none()
}

fn in_module<'a>(qualified: &'a str, scope: &str) -> Option<&'a str> {
    let (parent, leaf) = qualified.rsplit_once("::").unwrap_or(("", qualified));
    (parent == scope).then_some(leaf)
}

fn type_context(ts: &[Token]) -> bool {
    let mut n = ts.len();
    while n > 0 && matches!(at(ts, n - 1), "*" | "&") {
        n -= 1
    }
    if n == 0 {
        return false;
    }
    match at(ts, n - 1) {
        ":" | "as" | "impl" => true,
        "<" => n > 1 && ts[n - 2].span.end == ts[n - 1].span.start,
        "=" => ts[..n - 1]
            .iter()
            .rev()
            .take_while(|t| !matches!(t.text.as_str(), "{" | "}" | "=" | ";" | "let" | "fn"))
            .any(|t| t.text == "typealias"),
        _ => false,
    }
}

fn qualifier(ts: &[Token]) -> Option<(usize, String)> {
    if ts.last()?.text != "::" {
        return None;
    }
    let mut i = ts.len() - 1;
    // Permit explicit receiver type arguments, e.g. Vec<Byte>::new.
    let mut depth = 0i32;
    while i > 0 {
        match at(ts, i - 1) {
            ">>" => depth += 2,
            ">" => depth += 1,
            "<" if depth > 0 => depth -= 1,
            _ if depth == 0 => break,
            _ => (),
        }
        i -= 1;
    }
    let end = i;
    while i > 0
        && (ts[i - 1].kind == "identifier"
            || matches!(
                at(ts, i - 1),
                "Uint" | "Byte" | "Word" | "Int" | "Char" | "Bool"
            ))
    {
        i -= 1;
        if i == 0 || at(ts, i - 1) != "::" {
            break;
        }
        i -= 1;
    }
    let name = ts[i..end]
        .iter()
        .map(|t| t.text.as_str())
        .collect::<String>();
    Some((i, name.trim_start_matches("::").into()))
}

fn receiver_type(ts: &[Token], scopes: &[Scope], index: &Index, path: &str) -> String {
    let Some(end) = ts.len().checked_sub(1) else {
        return String::new();
    };
    if end == 0 {
        return String::new();
    }
    let mut i = end - 1;
    while i > 1 && at(ts, i - 1) == "." {
        i -= 2
    }
    if at(ts, i) == ")" {
        let mut depth = 1;
        while i > 0 && depth != 0 {
            i -= 1;
            match at(ts, i) {
                "(" => depth -= 1,
                ")" => depth += 1,
                _ => (),
            }
        }
        if i > 0 {
            i -= 1
        }
        while i >= 2 && at(ts, i - 1) == "::" {
            i -= 2
        }
        return inferred(ts, i, scopes, index, path);
    }
    let mut ty = inferred(ts, i, scopes, index, path);
    while i + 2 < end {
        let Some(member) = index
            .symbols
            .values()
            .flat_map(|f| &f.members)
            .find(|m| m.name == at(ts, i + 2) && m.owner == ty && !m.variant)
        else {
            return String::new();
        };
        ty = member
            .ty
            .trim_start_matches('*')
            .split('<')
            .next()
            .unwrap_or("")
            .into();
        i += 2;
    }
    ty
}

fn scope_matches(name: &str, scope: &str) -> bool {
    !scope.is_empty()
        && (name == scope || name.strip_suffix(scope).is_some_and(|p| p.ends_with("::")))
}

fn scoped(
    choices: &mut Choices,
    path: &str,
    index: &Index,
    scope: &str,
    dot: bool,
    types_only: bool,
) {
    let mut targets = vec![scope.to_owned()];
    // Prefer compiler aliases and re-exports for dependency identity. Resolve
    // owners back to physical modules when a package has a custom alias.
    if let Some(output) = index.output.upgrade() {
        let prefix = format!("{scope}::");
        let prefix = output.qualified(path, &prefix).unwrap_or(prefix);
        if let Some(loc) = output.definition(path, scope)
            && let Some(s) = index.at(loc)
        {
            targets.insert(0, s.qualified.clone());
        }
        if !dot {
            for (key, loc) in output
                .definitions
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
            {
                let name = &key[prefix.len()..];
                if !name.contains("::")
                    && let Some(s) = index.at(loc)
                {
                    choices.symbol(0, name, s, types_only)
                }
            }
        }
    }
    if let Some(s) = index.lookup(path, scope, 0)
        && s.kind == SymbolKind::Type
        && s.detail.starts_with("typealias ")
        && let Some((_, ty)) = s.detail.split_once('=')
    {
        targets.push(ty.trim().split(['<', ';', ' ']).next().unwrap_or("").into());
    }
    let exact = |parent: &str| targets.iter().any(|t| t == parent);
    let local = |parent: &str| targets.iter().any(|t| scope_matches(parent, t));
    // When there is an exact namespace, do not leak members of another
    // package that happens to end with the same component.
    let strict = index
        .all()
        .any(|s| s.qualified.rsplit_once("::").is_some_and(|(p, _)| exact(p)))
        || index
            .symbols
            .values()
            .flat_map(|f| &f.members)
            .any(|m| exact(&m.owner));
    let matches = |parent: &str| exact(parent) || !strict && local(parent);
    for s in index
        .all()
        .filter(|s| s.kind != SymbolKind::Local && s.kind != SymbolKind::Label)
    {
        let Some((parent, _)) = s.qualified.rsplit_once("::") else {
            continue;
        };
        if !matches(parent) {
            continue;
        }
        if dot {
            if s.kind == SymbolKind::Function
                && s.detail
                    .split_once('(')
                    .is_some_and(|(_, p)| p.trim_start().starts_with("self"))
            {
                choices.add(1, &s.name, Kind::METHOD, &s.detail, &s.docs, &s.name)
            }
        } else {
            choices.symbol(1, &s.name, s, types_only)
        }
    }
    if !types_only {
        for m in index.symbols.values().flat_map(|f| &f.members) {
            if dot == m.variant || !matches(&m.owner) {
                continue;
            }
            let detail = if dot {
                format!("{}: {}", m.name, m.ty)
            } else {
                format!("{}::{}{}", m.owner, m.name, m.ty)
            };
            choices.add(
                0,
                &m.name,
                if dot { Kind::FIELD } else { Kind::ENUM_MEMBER },
                &detail,
                &m.docs,
                &m.name,
            )
        }
    }
}

fn ember_items(path: &str, ts: &[Token], index: &Index, choices: &mut Choices) {
    let scopes = lexical(ts, index, path);
    let last = ts.last().map_or("", |t| t.text.as_str());
    if last == "." {
        let ty = receiver_type(ts, &scopes, index, path);
        if !ty.is_empty() {
            scoped(choices, path, index, &ty, true, false)
        }
        return;
    }
    if let Some((i, scope)) = qualifier(ts) {
        let scope = expand(&scopes, &scope);
        scoped(choices, path, index, &scope, false, type_context(&ts[..i]));
        return;
    }
    if matches!(
        last,
        "let" | "mut" | "static" | "fn" | "struct" | "enum" | "typealias"
    ) {
        return;
    }
    let types = type_context(ts);
    let mut current = module(path);
    for scope in &scopes {
        if !scope.module.is_empty() {
            if !current.is_empty() {
                current.push_str("::")
            }
            current.push_str(&scope.module)
        }
    }
    for scope in scopes.iter().rev() {
        if !types {
            for (name, ty) in &scope.values {
                choices.add(
                    0,
                    name,
                    Kind::VARIABLE,
                    if ty.is_empty() { "Local" } else { ty },
                    "",
                    name,
                )
            }
        }
        for name in &scope.types {
            choices.add(0, name, Kind::TYPE_PARAMETER, "Type parameter", "", name)
        }
        for (name, target) in &scope.imports {
            if let Some(s) = index
                .all()
                .find(|s| scope_matches(&s.qualified, target) && s.kind != SymbolKind::Local)
            {
                choices.symbol(2, name, s, types)
            } else {
                choices.add(3, name, Kind::REFERENCE, target, "", name)
            }
        }
    }
    if !owner(&scopes).is_empty() {
        choices.add(0, "Self", Kind::STRUCT, owner(&scopes), "", "Self")
    }
    if let Some(output) = index.output.upgrade() {
        for (key, loc) in &output.definitions {
            if !key.contains("::")
                && let Some(s) = index.at(loc)
                && (s.at.path == path || current.is_empty())
            {
                choices.symbol(2, key, s, types)
            }
        }
    }
    let globs: Vec<_> = scopes.iter().flat_map(|s| &s.globs).collect();
    for s in index
        .all()
        .filter(|s| s.kind != SymbolKind::Local && s.kind != SymbolKind::Label)
    {
        if s.at.path == path && in_module(&s.qualified, &current).is_some() {
            choices.symbol(1, &s.name, s, types)
        } else if !globs.is_empty()
            && s.qualified
                .rsplit_once("::")
                .is_some_and(|(p, _)| globs.iter().any(|g| scope_matches(p, g)))
        {
            choices.symbol(3, &s.name, s, types)
        }
    }
    for name in ["Uint", "Int", "Word", "Bool", "Char", "Byte"] {
        choices.add(2, name, Kind::CLASS, "Ember type", "", name);
    }
    if !types {
        for name in ember_compiler::KEYWORDS
            .split_whitespace()
            .chain(["switch", "assert", "panic", "heap"])
        {
            choices.add(4, name, Kind::KEYWORD, "Ember", "", name)
        }
        for (label, body) in [
            ("fn main", "fn main() {\n    \n}"),
            (
                "while loop",
                "let mut i = 0\nwhile i < 10 {\n    i = i + 1\n}",
            ),
            ("test function", "@test\nfn check() {\n    assert(true)\n}"),
        ] {
            choices.add(5, label, Kind::SNIPPET, "Snippet", body, body)
        }
    }
}

pub(super) fn suggestions(
    path: &str,
    text: &Rope,
    offset: usize,
    index: &Index,
) -> Vec<lsp::CompletionItem> {
    let line = text.offset_to_position(offset).line as usize;
    let start = text.line_start_offset(line);
    let prefix = text.slice(start..offset).to_string();
    let assembly = asm(path) || path == "<assembly>";
    if !code_before(&prefix, assembly) {
        return vec![];
    }
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let query = prefix.rsplit(|c| !ident(c)).next().unwrap_or("");
    if query.starts_with(|c: char| c.is_ascii_digit()) {
        return vec![];
    }
    let left = offset - query.len();
    let right = offset + text.chars_at(offset).take_while(|c| ident(*c)).count();
    let range = lsp::Range::new(
        text.offset_to_position(left),
        text.offset_to_position(right),
    );
    let mut choices = Choices {
        query,
        range,
        entries: Default::default(),
    };
    if assembly {
        for s in index.outline(path) {
            choices.symbol(0, &s.name, s, false)
        }
        for op in ember_asm::OPS.iter().chain(&ember_asm::REGS) {
            let name = op.to_ascii_lowercase();
            choices.add(1, &name, Kind::KEYWORD, "EmberASM", "", &name)
        }
    } else if path.ends_with(".ts") {
        for name in "definePeripheral rw32 ro32 wo32 w1c32 clock ramPort irqLine settings initial risingEdge render registers comb canvas".split_whitespace(){
            choices.add(1,name,Kind::FUNCTION,"Peripheral SDK","",name);
        }
    } else if ember(path) {
        // Bound live work independently of project size. The persistent
        // declaration index covers every module including later declarations.
        let mut from = left.saturating_sub(24_000);
        while !text.is_char_boundary(from) {
            from += 1
        }
        let mut tokens = vec![];
        let _ = ember_compiler::lex(&text.slice(from..left).to_string(), &mut tokens, true);
        tokens.pop(); // end marker
        ember_items(path, &tokens, index, &mut choices);
    }
    choices.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(marked: &str) -> Vec<lsp::CompletionItem> {
        let mut index = Index::default();
        index.add("linked_list/mod.mbr","/// List docs\nstruct LinkedList<T> { head: T, count: Uint }\nimpl<T> LinkedList<T> { fn first(self): T = self.head; fn new(): Self {} }\nfn length(): Uint = 0\nmod nested { struct LinkNode }");
        index.add(
            "other.mbr",
            "struct LinkedOther {}\nfn leaked() { let wrong = 2 }",
        );
        index.add("program.asm", "link_asm:");
        let src = marked.replace('|', "");
        index.add("main.mbr", &src);
        suggestions(
            "main.mbr",
            &Rope::from(src.as_str()),
            marked.find('|').unwrap(),
            &index,
        )
    }
    fn labels(marked: &str) -> Vec<String> {
        items(marked).into_iter().map(|item| item.label).collect()
    }
    #[test]
    fn scoped_types_replace_only_the_terminal_identifier() {
        let marked = "fn main() { let text = \"🔥\"; let x: linked_list::Li|st<Byte> }";
        assert_eq!(labels(marked), ["LinkedList"]);
        let item = items(marked).remove(0);
        assert_eq!(
            item.documentation,
            Some(lsp::Documentation::String("List docs".into()))
        );
        let Some(lsp::CompletionTextEdit::Edit(edit)) = item.text_edit else {
            panic!("explicit replacement required")
        };
        let mut src = marked.replace('|', "");
        let rope = Rope::from(src.as_str());
        src.replace_range(
            rope.position_to_offset(&edit.range.start)..rope.position_to_offset(&edit.range.end),
            &edit.new_text,
        );
        assert_eq!(src, marked.replace("Li|st", "LinkedList"));
        assert_eq!(
            labels("use linked_list as ll\nfn f() { let x: ll::li| }"),
            ["LinkedList"]
        );
        assert_eq!(labels("fn f() { linked_list::nested::Li| }"), ["LinkNode"]);
        assert!(labels("fn f() { unrelated::Li| }").is_empty());
    }

    #[test]
    fn local_scope_excludes_other_blocks_and_future_bindings() {
        let marked = "fn before() { let leaked = 4 }\nfn run<T>(localArg: T) { let local = 1; if true { let lost = 2 } lo|; let lonely = 4 }";
        let names = labels(marked);
        assert_eq!(&names[..2], ["local", "localArg"]);
        assert!(names.iter().all(|x| x != "lost" && x != "lonely"));
        assert!(labels("fn main() { wr| }").is_empty());
        assert!(labels("fn f(x: Uint) { let y: x| }").is_empty());
        assert_eq!(labels("fn f<T>(x: T) { let y: T| }"), ["T"]);
        assert!(labels("// lin|").is_empty());
        assert!(labels("let s = \"lin|\"").is_empty());
    }
    #[test]
    fn imports_and_methods_respect_the_receiver() {
        let src =
            "use linked_list::{LinkedList as List, length}\nfn f(list: *List<Byte>) { list.| }";
        assert_eq!(labels(src), ["head", "count", "first"]);
        assert_eq!(labels(&src.replace("list.|", "len|")), ["length"]);
        assert_eq!(labels(&src.replace("list.|", "List<Byte>::n|")), ["new"]);
        assert_eq!(labels(&src.replace("list.|", "let x: Li|")), ["List"]);
        assert_eq!(
            labels("use linked_list::*\nfn f() { let list = LinkedList::new(); list.f| }"),
            ["first"]
        );
        assert_eq!(
            labels("struct Box<T> { value: T } impl<T> Box<T> { fn read(self): T { self.v| } }"),
            ["value"]
        );
        assert_eq!(
            labels("enum Opt<T> { none, some(T) }\nfn f() { Opt::s| }"),
            ["some"]
        );
        assert_eq!(
            labels("struct Box<T> { value: T } fn Box<T>::read(self): T { self.v| }"),
            ["value"]
        );
        assert!(labels("fn main() { unknown.f| }").is_empty());
    }

    #[cfg(feature = "ui-tests")]
    #[gpui::test]
    fn gpui_accept_preserves_qualified_type(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext as _;
        cx.update(gpui_kit::init);
        let source = "let x: linked_list::Li";
        let item = items("let x: linked_list::Li|").remove(0);
        let mut ed = None;
        let window = cx.open_window(gpui::size(gpui::px(480.), gpui::px(180.)), |w, cx| {
            ed = Some(cx.new(|cx| editor("main.mbr", source, &Shared::default(), w, cx)));
            gpui::EmptyView
        });
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        ed.unwrap().update_in(cx, |ed, w, cx| {
            ed.set_selected_range(source.len()..source.len(), cx);
            ed.insert_completion(&item, 7..source.len(), w, cx);
            assert_eq!(ed.value().to_string(), "let x: linked_list::LinkedList");
        });
    }
}
