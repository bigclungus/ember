//! Resolve module declarations and imports before parsing types. Names are
//! qualified only in the parser stream. Source tokens retain their spans.
use super::*;

#[derive(Default)]
struct Scope {
    root: String,
    // Declarations enter both tables. Imports and re-exports enter just one.
    names: Map<String, String>,
    exports: Map<String, String>,
    body: Vec<Token>,
}
#[derive(Default)]
pub(crate) struct Modules {
    scopes: Map<String, Scope>,
    imports: Vec<Import>,
}
struct Import {
    scope: String,
    path: Vec<String>,
    alias: Option<String>,
    export: bool,
    at: Span,
}
fn join(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.into()
    } else {
        format!("{parent}::{child}")
    }
}
fn bind(names: &mut Map<String, String>, name: &str, target: &str, at: Span) -> Result<bool> {
    if let Some(prev) = names.get(name) {
        if prev != target {
            return Err(at.err(format!("Conflicting name {name}: {prev} and {target}")));
        }
        return Ok(false);
    }
    names.insert(name.into(), target.into());
    Ok(true)
}

impl Scope {
    fn declare(&mut self, name: &str, target: &str, at: Span) -> Result<()> {
        bind(&mut self.names, name, target, at)?;
        bind(&mut self.exports, name, target, at)?;
        Ok(())
    }
}

// A separator after an identifier or a generic type belongs to that path.
// A comparison or shift can also precede a root path, as in x > ::limit.
fn root_prefix(ts: &[Token], i: usize) -> bool {
    if ts[i].text != "::" {
        return false;
    }
    let Some(prev) = ts[..i].last() else {
        return true;
    };
    if prev.kind == "identifier"
        || matches!(
            prev.text.as_str(),
            "Uint" | "Int" | "Bool" | "Byte" | "Char"
        )
    {
        return false;
    }
    if !matches!(prev.text.as_str(), ">" | ">>") {
        return true;
    }
    let mut depth = 0;
    for (j, t) in ts[..i].iter().enumerate().rev() {
        match t.text.as_str() {
            // In type arguments these operators are prefixes. After a name
            // they are binary operators, e.g. a < b && n > ::limit.
            "&" | "&&" | "*"
                if j > 0
                    && (ts[j - 1].kind == "identifier"
                        || matches!(ts[j - 1].text.as_str(), ")" | ">" | ">>")) =>
            {
                break;
            }
            "::" if j > 0 && matches!(ts[j - 1].text.as_str(), ">" | ">>") => break,
            ">" => depth += 1,
            ">>" => depth += 2,
            "<" => {
                depth -= 1;
                if depth == 0 {
                    // In impl<T> ::pkg::Type<T>, the first angle list
                    // declares parameters and ends before the root path.
                    return j > 0 && matches!(ts[j - 1].text.as_str(), "impl" | "fn");
                }
            }
            _ if matches!(t.kind, "identifier" | "number" | "keyword")
                || matches!(
                    t.text.as_str(),
                    "::" | "," | "(" | ")" | "->" | "*" | "&" | "&&" | "!"
                ) => {}
            _ => break,
        }
    }
    true
}

pub(crate) fn resolve(
    b: &mut Build,
    read: &mut impl FnMut(&str) -> Option<String>,
    expr: Option<&str>,
) -> Result<Modules> {
    let mut m = Modules::default();
    let mut root = b.tokens.clone();
    root.pop();
    m.collect(b, read, "", "", "", "", root, 0)?;
    // A local lib or a repository alias is loaded only when referenced.
    let mut externs = Map::new();
    for (scope, s) in &m.scopes {
        let mut note_external = |name: &str, rooted: bool, at: Span| {
            let start = if rooted { &m.scopes[&s.root] } else { s };
            if start.root.is_empty() && !start.names.contains_key(name) {
                externs.entry(name.to_string()).or_insert(at);
            }
        };
        for (i, t) in s.body.iter().enumerate() {
            if t.kind != "identifier" {
                continue;
            }
            let rooted = i > 0 && root_prefix(&s.body, i - 1);
            if rooted || s.body.get(i + 1).is_some_and(|next| next.text == "::") {
                note_external(&t.text, rooted, t.span);
            }
        }
        for i in m.imports.iter().filter(|i| i.scope == *scope) {
            let rooted = i.path[0].is_empty();
            if let Some(name) = i.path.get(rooted as usize) {
                note_external(name, rooted, i.at);
            }
        }
    }
    if let Some(source) = expr {
        let mut ts = vec![];
        let _ = lex(source, &mut ts, false);
        for w in ts.windows(2) {
            if w[1].text == "::" {
                externs.entry(w[0].text.clone()).or_insert(w[0].span);
            }
        }
    }
    for (name, at) in externs {
        if m.scopes[""].names.contains_key(&name) {
            continue;
        }
        let repo = b.repos.get("").and_then(|r| r.get(&name)).cloned();
        if (name != "lib" || b.library) && repo.is_none() {
            continue;
        }
        let remote = repo.map_or_else(String::new, |r| format!("{r}#"));
        let (path, body) = load(b, read, &remote, "/lib", true, at)?;
        let tokens = source::append_module(b, &path, &body, read, at)?;
        m.scopes[""].declare(&name, &name, at)?;
        m.collect(b, read, &name, &name, &remote, "", tokens, 1)?;
    }
    m.imports(b)?;
    Ok(m)
}

fn load(
    b: &mut Build,
    read: &mut impl FnMut(&str) -> Option<String>,
    remote: &str,
    stem: &str,
    lib: bool,
    at: Span,
) -> Result<(String, String)> {
    if !remote.is_empty() {
        // A browser provider resolves the candidate paths against its pinned tree.
        let key = format!("{remote}{stem}.mbr");
        let Some(body) = read(&key) else {
            b.missing = Some(key.clone());
            return Err(at.err(format!("File not found: {key}")));
        };
        return Ok((key, body));
    }
    let mut candidates = vec![format!("{stem}.mbr"), format!("{stem}.ember")];
    if !lib {
        candidates.extend([format!("{stem}/mod.mbr"), format!("{stem}/mod.ember")]);
    }
    let mut found = None;
    for path in &candidates {
        if let Some(body) = read(path) {
            if let Some((prev, _)) = &found {
                return Err(at.err(format!("Ambiguous module: both {prev} and {path} exist")));
            }
            found = Some((path.clone(), body));
        }
    }
    found.ok_or_else(|| {
        at.err(format!(
            "Module not found. Expected {}",
            candidates.join(" or ")
        ))
    })
}

impl Modules {
    #[allow(clippy::too_many_arguments)]
    fn collect(
        &mut self,
        b: &mut Build,
        read: &mut impl FnMut(&str) -> Option<String>,
        scope: &str,
        root: &str,
        remote: &str,
        dir: &str,
        ts: Vec<Token>,
        depth: usize,
    ) -> Result<()> {
        let mut s = Scope {
            root: root.into(),
            ..Default::default()
        };
        self.scopes.insert(scope.into(), Scope::default());
        // Prototype only. These declarations are split or moved by the
        // module and alias passes before expression parsing can run.
        let mut stream = Vec::new();
        let mut header_depth = 0usize;
        let mut header = false;
        for (i, t) in ts.iter().enumerate() {
            if header_depth == 0
                && matches!(
                    t.text.as_str(),
                    "io" | "typealias" | "mod" | "use" | "export"
                )
            {
                header = t.text != "mod" || !ts.get(i + 2).is_some_and(|next| next.text == "{");
            }
            match t.text.as_str() {
                "{" | "(" | "[" => header_depth += 1,
                "}" | ")" | "]" => header_depth = header_depth.saturating_sub(1),
                ";" if header_depth == 0 => header = false,
                _ => {}
            }
            stream.push(t.clone());
            if header
                && header_depth == 0
                && ts.get(i + 1).is_none_or(|next| {
                    next.span.line != t.span.line
                        && matches!(
                            next.text.as_str(),
                            "fn" | "infix"
                                | "asm"
                                | "impl"
                                | "io"
                                | "struct"
                                | "enum"
                                | "static"
                                | "mod"
                                | "use"
                                | "export"
                                | "typealias"
                        )
                })
            {
                stream.push(Token {
                    kind: "operator",
                    text: ";".into(),
                    span: t.span,
                    ..Default::default()
                });
                header = false;
            }
        }
        let ts = stream;
        let mut i = 0;
        let mut nesting = 0usize;
        while i < ts.len() {
            let t = &ts[i];
            if nesting == 0 {
                let at = t.span;
                match t.text.as_str() {
                    "mod" => {
                        let name = ts
                            .get(i + 1)
                            .filter(|n| n.kind == "identifier")
                            .ok_or_else(|| at.err("Expected a module name"))?;
                        let child = join(scope, &name.text);
                        if depth >= 64 || self.scopes.len() >= 1024 || child.len() > 4096 {
                            return Err(at.err("Module nesting or count limit exceeded"));
                        }
                        if self.scopes.contains_key(&child) || s.names.contains_key(&name.text) {
                            return Err(name.span.err(format!("Duplicate module {child}")));
                        }
                        s.declare(&name.text, &child, name.span)?;
                        let path = format!("{dir}/{}", name.text);
                        // A module declared by a remote include belongs to that
                        // repository even if the include is in the local root.
                        let origin = b
                            .source_file(at)
                            .and_then(|p| p.split_once('#'))
                            .map(|(url, _)| format!("{url}#"));
                        let remote = origin.as_deref().unwrap_or(remote);
                        let mut child_root = root;
                        let mut child_dir = path.as_str();
                        let body = match ts.get(i + 2).map(|t| t.text.as_str()) {
                            Some(";") => {
                                let lib = scope.is_empty() && name.text == "lib" && !b.library;
                                let (file, text) = load(b, read, remote, &path, lib, at)?;
                                if lib {
                                    child_root = &child;
                                    child_dir = "";
                                }
                                i += 3;
                                source::append_module(b, &file, &text, read, at)?
                            }
                            Some("{") => {
                                let start = i + 3;
                                let mut level = 1;
                                i = start;
                                while i < ts.len() && level != 0 {
                                    match ts[i].text.as_str() {
                                        "{" => level += 1,
                                        "}" => level -= 1,
                                        _ => {}
                                    }
                                    i += 1;
                                }
                                if level != 0 {
                                    return Err(at.err(format!("Unclosed module {child}")));
                                }
                                ts[start..i - 1].to_vec()
                            }
                            _ => return Err(at.err("Expected ; or { after module name")),
                        };
                        self.collect(
                            b,
                            read,
                            &child,
                            child_root,
                            remote,
                            child_dir,
                            body,
                            depth + 1,
                        )?;
                        continue;
                    }
                    "use" | "export" => {
                        i += 1;
                        self.use_tree(scope, &ts, &mut i, &[], t)?;
                        if ts.get(i).is_none_or(|t| t.text != ";") {
                            return Err(at.err(format!("Expected ; after {}", t.text)));
                        }
                        i += 1;
                        continue;
                    }
                    "io" if b.library
                        || !root.is_empty()
                        || matches!(b.source_file(at), Some("/lib.mbr" | "/lib.ember")) =>
                    {
                        return Err(at.err("Libraries cannot declare IO devices"));
                    }
                    "struct" | "enum" | "typealias" | "fn" | "static" | "io" => {
                        if let Some(name) = ts.get(i + 1).filter(|t| t.kind == "identifier") {
                            // fn Type<T>.method belongs to Type, not this module.
                            let mut j = i + 2;
                            if t.text == "fn" && ts.get(j).is_some_and(|t| t.text == "<") {
                                while j < ts.len() && ts[j].text != ">" && ts[j].text != "(" {
                                    j += 1;
                                }
                                j += 1;
                            }
                            if t.text != "fn"
                                || !ts.get(j).is_some_and(|t| t.text == "." || t.text == "::")
                            {
                                let key = join(scope, &name.text);
                                if self.scopes.contains_key(&key) {
                                    return Err(name.span.err(format!("Duplicate name {key}")));
                                }
                                s.declare(&name.text, &key, name.span)?;
                            }
                        }
                    }
                    _ => {}
                }
            }
            match t.text.as_str() {
                "{" | "(" | "[" => nesting += 1,
                "}" | ")" | "]" => nesting = nesting.saturating_sub(1),
                _ => {}
            }
            s.body.push(t.clone());
            i += 1;
        }
        self.scopes.insert(scope.into(), s);
        Ok(())
    }

    fn use_tree(
        &mut self,
        scope: &str,
        ts: &[Token],
        i: &mut usize,
        prefix: &[String],
        directive: &Token,
    ) -> Result<()> {
        let at = directive.span;
        let mut path = prefix.to_vec();
        if prefix.is_empty() && ts.get(*i).is_some_and(|t| t.text == "::") {
            // An empty first component represents the leading separator.
            path.push(String::new());
            *i += 1;
        }
        loop {
            if path.len() >= 64 {
                return Err(at.err("Import path too deep"));
            }
            let t = ts
                .get(*i)
                .ok_or_else(|| at.err("Expected an import path"))?;
            *i += 1;
            if t.text == "{" {
                if path.is_empty() || path.len() == prefix.len() {
                    return Err(t.span.err("Expected a path before the group"));
                }
                loop {
                    self.use_tree(scope, ts, i, &path, directive)?;
                    if ts.get(*i).is_none_or(|t| t.text != ",") {
                        break;
                    }
                    *i += 1;
                    if ts.get(*i).is_some_and(|t| t.text == "}") {
                        break;
                    }
                }
                if ts.get(*i).is_none_or(|t| t.text != "}") {
                    return Err(at.err("Expected } in import group"));
                }
                *i += 1;
                return Ok(());
            }
            if t.kind != "identifier" && t.text != "*" {
                return Err(t.span.err("Expected a name in import path"));
            }
            path.push(t.text.clone());
            if !ts.get(*i).is_some_and(|t| t.text == "::") {
                break;
            }
            *i += 1;
        }
        let alias = if ts.get(*i).is_some_and(|t| t.text == "as") {
            *i += 1;
            let n = ts
                .get(*i)
                .filter(|t| t.kind == "identifier")
                .ok_or_else(|| at.err("Expected an import alias"))?;
            *i += 1;
            Some(n.text.clone())
        } else {
            None
        };
        self.imports.push(Import {
            scope: scope.into(),
            path,
            alias,
            export: directive.text == "export",
            at,
        });
        Ok(())
    }

    fn lookup(&self, from: &str, scope: &str, name: &str, at: Span) -> Result<Option<String>> {
        let s = &self.scopes[scope];
        match name {
            "self" => Ok(Some(scope.into())),
            "" => Ok(Some(s.root.clone())),
            "super" if scope == s.root => Err(at.err("No parent above the root module")),
            "super" => Ok(Some(scope.rsplit_once("::").map_or("", |p| p.0).into())),
            _ if scope == from => Ok(s.names.get(name).cloned()),
            _ => Ok(s.exports.get(name).cloned()),
        }
    }

    fn hidden_import(&self, from: &str, scope: &str, name: &str) -> Option<String> {
        (scope != from && self.scopes[scope].names.contains_key(name)).then(|| {
            let module = if scope.is_empty() { "::" } else { scope };
            format!("Module {module} does not export {name}")
        })
    }

    fn imports(&mut self, b: &mut Build) -> Result<()> {
        let imports = std::mem::take(&mut self.imports);
        let mut pending: Vec<_> = imports.iter().collect();
        // Revisit globs until exports stop growing so a later declaration
        // can supply a name to an earlier wildcard, even across modules.
        for _ in 0..64 {
            let mut changed = false;
            let mut unresolved = Vec::new();
            let mut next = vec![];
            'item: for import in pending {
                let mut key = import.scope.clone();
                for (i, segment) in import.path.iter().enumerate() {
                    if !self.scopes.contains_key(&key) {
                        return Err(import.at.err(format!("{key} is not a module")));
                    }
                    if segment == "*" && i + 1 == import.path.len() {
                        if import.alias.is_some() {
                            return Err(import.at.err("Cannot rename a wildcard import"));
                        }
                        for (name, target) in self.scopes[&key].exports.clone() {
                            changed |= self.bind_import(import, &name, &target)?;
                        }
                        next.push(import);
                        continue 'item;
                    }
                    let Some(target) = self.lookup(&import.scope, &key, segment, import.at)? else {
                        if unresolved.len() < MAX_ERRORS {
                            let message = self
                                .hidden_import(&import.scope, &key, segment)
                                .unwrap_or_else(|| {
                                    let kind = if import.export { "export" } else { "import" };
                                    format!("Unresolved {kind} {}", import.path.join("::"))
                                });
                            unresolved.push(import.at.err(message));
                        }
                        next.push(import);
                        continue 'item;
                    };
                    key = target;
                }
                let last = import.path.last().unwrap();
                let name = import.alias.as_deref().unwrap_or_else(|| {
                    if last == "self" {
                        key.rsplit("::").next().unwrap()
                    } else {
                        last
                    }
                });
                changed |= self.bind_import(import, name, &key)?;
            }
            if !changed || next.is_empty() {
                for e in unresolved {
                    b.report(e);
                }
                return b.checkpoint();
            }
            pending = next;
        }
        Err(pending[0].at.err("Import resolution depth limit exceeded"))
    }

    fn bind_import(&mut self, import: &Import, name: &str, target: &str) -> Result<bool> {
        let dest = &mut self.scopes[&import.scope];
        let names = if import.export {
            &mut dest.exports
        } else {
            &mut dest.names
        };
        bind(names, name, target, import.at)
    }

    // Collapse module path prefixes, leaving enum variants and associated
    // members for the ordinary type parser. Bare names still permit locals.
    pub(crate) fn qualify(&self, scope: &str, ts: &[Token], b: &mut Build) -> Vec<Token> {
        let mut out = Vec::with_capacity(ts.len());
        let mut i = 0;
        while i < ts.len() && !b.full() {
            match self.path(scope, ts, i) {
                Ok((token, next)) => {
                    out.push(token);
                    i = next;
                }
                Err(e) => {
                    b.report(e);
                    // A failed prefix invalidates the rest of this path.
                    if ts[i].text != "::" {
                        i += 1;
                    }
                    while ts.get(i).is_some_and(|t| t.text == "::") {
                        i += 2;
                    }
                }
            }
        }
        out
    }

    fn path(&self, scope: &str, ts: &[Token], mut i: usize) -> Result<(Token, usize)> {
        let mut t = ts[i].clone();
        let rooted = root_prefix(ts, i);
        if rooted {
            // Leave the separator for the path loop. Preserve the original
            // spelling and span so locals cannot shadow an absolute name.
            t.kind = "identifier";
            t.text.clear();
        } else {
            i += 1;
        }
        if t.kind == "identifier" {
            let path = ts.get(i).is_some_and(|n| n.text == "::");
            let mut key = if rooted {
                self.scopes[scope].root.clone()
            } else if path && t.text != "Self" {
                self.lookup(scope, scope, &t.text, t.span)?
                    .ok_or_else(|| t.span.err(format!("Unknown module or type {}", t.text)))?
            } else if let Some(name) = self.scopes[scope].names.get(&t.text) {
                name.clone()
            } else if matches!(t.text.as_str(), "heap" | "panic" | "Self" | "self") {
                t.text.clone()
            } else {
                join(scope, &t.text)
            };
            while ts.get(i).is_some_and(|n| n.text == "::") && self.scopes.contains_key(&key) {
                let part = ts
                    .get(i + 1)
                    .filter(|p| p.kind == "identifier")
                    .ok_or_else(|| t.span.err("Expected a name after ::"))?;
                key = self
                    .lookup(scope, &key, &part.text, part.span)?
                    .ok_or_else(|| {
                        if let Some(message) = self.hidden_import(scope, &key, &part.text) {
                            return part.span.err(message);
                        }
                        let module = if key.is_empty() { "::" } else { &key };
                        part.span
                            .err(format!("Unknown item {} in module {module}", part.text))
                    })?;
                t.text.push_str("::");
                t.text.push_str(&part.text);
                t.span.end = part.span.end;
                i += 2;
            }
            if key != t.text {
                t.global = Some(key);
            }
        }
        Ok((t, i))
    }
    pub(crate) fn tokens(&mut self, b: &mut Build) -> Result<Vec<Token>> {
        let mut ports = vec![];
        let mut items = vec![];
        for i in 0..self.scopes.len() {
            let (scope, s) = self.scopes.get_index_mut(i).unwrap();
            let ts = std::mem::take(&mut s.body);
            let name = scope.clone();
            let mut ts = self.qualify(&name, &ts, b);
            let mut start = 0;
            while ts.get(start).is_some_and(|t| t.text == "io") {
                while start < ts.len() && ts[start].text != ";" {
                    start += 1;
                }
                if start < ts.len() {
                    start += 1;
                }
            }
            ports.extend(ts.drain(..start));
            items.extend(ts);
        }
        b.checkpoint()?;
        ports.extend(items);
        ports.push(b.tokens.last().unwrap().clone());
        Ok(ports)
    }
}
