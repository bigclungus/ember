//! Resolve module declarations and imports before parsing types. Names are
//! qualified only in the parser stream. Source tokens retain their spans.
use super::*;

#[derive(Default)]
struct Scope {
    root: String,
    names: Map<String, String>,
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
    at: Span,
}
fn join(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.into()
    } else {
        format!("{parent}::{child}")
    }
}
fn bind(s: &mut Scope, name: &str, target: &str, at: Span) -> Result<()> {
    if let Some(prev) = s.names.get(name) {
        if prev != target {
            return Err(at.err(format!("Conflicting name {name}: {prev} and {target}")));
        }
    } else {
        s.names.insert(name.into(), target.into());
    }
    Ok(())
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
    if prev.kind == "identifier" {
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
                    return false;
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
        bind(m.scopes.get_mut("").unwrap(), &name, &name, at)?;
        m.collect(b, read, &name, &name, &remote, "", tokens, 1)?;
    }
    m.imports()?;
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
                        bind(&mut s, &name.text, &child, name.span)?;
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
                    "use" => {
                        i += 1;
                        self.use_tree(scope, &ts, &mut i, &[], at)?;
                        if ts.get(i).is_none_or(|t| t.text != ";") {
                            return Err(at.err("Expected ; after use"));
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
                    "struct" | "enum" | "fn" | "static" | "io" => {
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
                                bind(&mut s, &name.text, &key, name.span)?;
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
        at: Span,
    ) -> Result<()> {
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
                    self.use_tree(scope, ts, i, &path, at)?;
                    if ts.get(*i).is_none_or(|t| t.text != ",") {
                        break;
                    }
                    *i += 1;
                    if ts.get(*i).is_some_and(|t| t.text == "}") {
                        break;
                    }
                }
                if ts.get(*i).is_none_or(|t| t.text != "}") {
                    return Err(at.err("Expected } in use group"));
                }
                *i += 1;
                return Ok(());
            }
            if t.kind != "identifier" && t.text != "*" {
                return Err(t.span.err("Expected a name in use path"));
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
            at,
        });
        Ok(())
    }

    fn lookup(&self, scope: &str, name: &str, at: Span) -> Result<Option<String>> {
        let s = &self.scopes[scope];
        match name {
            "self" => Ok(Some(scope.into())),
            "" => Ok(Some(s.root.clone())),
            "super" if scope == s.root => Err(at.err("No parent above the root module")),
            "super" => Ok(Some(scope.rsplit_once("::").map_or("", |p| p.0).into())),
            _ => Ok(s.names.get(name).cloned()),
        }
    }
    fn imports(&mut self) -> Result<()> {
        let mut pending = std::mem::take(&mut self.imports);
        for _ in 0..64 {
            let n = pending.len();
            if n == 0 {
                return Ok(());
            }
            let mut next = vec![];
            'item: for import in pending {
                let mut key = import.scope.clone();
                let mut glob = false;
                for (i, segment) in import.path.iter().enumerate() {
                    if !self.scopes.contains_key(&key) {
                        return Err(import.at.err(format!("{key} is not a module")));
                    }
                    if segment == "*" && i + 1 == import.path.len() {
                        glob = true;
                        break;
                    }
                    let Some(target) = self.lookup(&key, segment, import.at)? else {
                        next.push(import);
                        continue 'item;
                    };
                    key = target;
                }
                if glob {
                    if import.alias.is_some() {
                        return Err(import.at.err("Cannot rename a wildcard import"));
                    }
                    let names = self.scopes[&key].names.clone();
                    for (name, target) in names {
                        bind(&mut self.scopes[&import.scope], &name, &target, import.at)?;
                    }
                } else {
                    let last = import.path.last().unwrap();
                    let name = import.alias.as_deref().unwrap_or_else(|| {
                        if last == "self" {
                            key.rsplit("::").next().unwrap()
                        } else {
                            last
                        }
                    });
                    bind(&mut self.scopes[&import.scope], name, &key, import.at)?;
                }
            }
            pending = next;
            if pending.len() == n {
                break;
            }
        }
        if let Some(i) = pending.first() {
            return Err(i.at.err(format!("Unresolved import {}", i.path.join("::"))));
        }
        Ok(())
    }

    // Collapse module path prefixes, leaving enum variants and associated
    // members for the ordinary type parser. Bare names still permit locals.
    pub(crate) fn qualify(&self, scope: &str, ts: &[Token]) -> Result<Vec<Token>> {
        let mut out = Vec::with_capacity(ts.len());
        let mut i = 0;
        while i < ts.len() {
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
                    self.lookup(scope, &t.text, t.span)?
                        .ok_or_else(|| t.span.err(format!("Unknown module or type {}", t.text)))?
                } else if let Some(name) = self.scopes[scope].names.get(&t.text) {
                    name.clone()
                } else if matches!(
                    t.text.as_str(),
                    "heap" | "alloc" | "free" | "panic" | "Self" | "self"
                ) {
                    t.text.clone()
                } else {
                    join(scope, &t.text)
                };
                while ts.get(i).is_some_and(|n| n.text == "::") && self.scopes.contains_key(&key) {
                    let part = ts
                        .get(i + 1)
                        .filter(|p| p.kind == "identifier")
                        .ok_or_else(|| t.span.err("Expected a name after ::"))?;
                    key = self.lookup(&key, &part.text, part.span)?.ok_or_else(|| {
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
            out.push(t);
        }
        Ok(out)
    }
    pub(crate) fn tokens(&mut self, b: &Build) -> Result<Vec<Token>> {
        let mut ports = vec![];
        let mut items = vec![];
        for i in 0..self.scopes.len() {
            let (scope, s) = self.scopes.get_index_mut(i).unwrap();
            let ts = std::mem::take(&mut s.body);
            let name = scope.clone();
            let mut ts = self.qualify(&name, &ts)?;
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
        ports.extend(items);
        ports.push(b.tokens.last().unwrap().clone());
        Ok(ports)
    }
}
