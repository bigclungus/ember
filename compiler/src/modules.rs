//! Resolve module declarations and imports before parsing types. Names are
//! qualified only in the parser stream. Source tokens retain their spans.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

// Keep literals intact and treat qualified operands as a single name.
pub(crate) static ASM_OPERAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"'[^']*'|"[^"]*"|(?:::)?\b[a-zA-Z_][a-zA-Z0-9_]*(?:::[a-zA-Z_][a-zA-Z0-9_]*)*\b"#)
        .unwrap()
});

#[derive(Default)]
struct Scope {
    root: String,
    // Only populated on roots. The empty owner identifies the local project.
    owner: String,
    dependencies: Map<String, String>,
    // Declarations enter both tables. Imports and re-exports enter just one.
    names: Map<String, String>,
    explicit: Set<String>,
    ambiguous: Map<String, Set<String>>,
    exports: Map<String, String>,
    body: Vec<Token>,
}
#[derive(Default)]
pub(crate) struct Modules {
    scopes: Map<String, Scope>,
    values: Set<String>,
    imports: Vec<Import>,
    loaded: Map<String, String>,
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

fn ambiguity<'a>(name: &str, targets: impl Iterator<Item = &'a String>) -> String {
    let options = targets
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" and ");
    format!(
        "Ambiguous name {name} from wildcard imports: {options}. Use an explicit import or a qualified path"
    )
}

impl Scope {
    fn declare(&mut self, name: &str, target: &str, at: Span) -> Result<()> {
        self.explicit.insert(name.into());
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
    if ts[i].starts_line_after(prev) {
        return true;
    }
    if prev.kind == "identifier" || primitive(&prev.text) {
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
    let mut probe = vec![];
    if let Some(source) = expr {
        let _ = lex(source, &mut probe, false);
    }
    // First settle local names (including renamed imports and wildcards).
    // Only then ask the host for dependencies that are still needed. Each
    // newly loaded library may in turn declare its own repository aliases.
    let mut rounds = 0;
    loop {
        let unresolved = m.imports(b)?;
        let requests = m.external_paths(b, &probe);
        if requests.is_empty() {
            for e in unresolved {
                b.report(e);
            }
            break;
        }
        rounds += 1;
        for ((root, alias), (repo, at)) in requests {
            if rounds > 64 || m.scopes.len() >= 1024 {
                return Err(at.err("Library dependency limit exceeded"));
            }
            m.load_library(b, read, &root, &alias, &repo, at)?;
        }
    }
    // For example, a driver's "std" can be the application's "old_std".
    // Preserve that mapping for editor navigation without exposing one
    // package's private dependency names to the other.
    let mut redirects = Map::new();
    for s in m.scopes.values().filter(|s| !s.dependencies.is_empty()) {
        let names: Map<_, _> = s
            .dependencies
            .iter()
            .filter(|(alias, target)| alias != target && !s.names.contains_key(*alias))
            .map(|(alias, target)| (alias.clone(), target.clone()))
            .collect();
        if !names.is_empty() {
            redirects.insert(
                s.owner.as_str(),
                PackageAliases {
                    files: Set::new(),
                    redirects: names,
                },
            );
        }
    }
    if !redirects.is_empty() {
        for file in b
            .origins
            .iter()
            .map(|row| row.file.as_str())
            .collect::<Set<_>>()
        {
            let owner = file.rsplit_once('#').map_or("", |(owner, _)| owner);
            if let Some(package) = redirects.get_mut(owner) {
                package.files.insert(project::local_name(file));
            }
        }
        b.package_aliases = redirects.into_values().collect();
    }
    for (scope, s) in &m.scopes {
        for (name, targets) in &s.ambiguous {
            if let Err(reason) = m.glob_target(name, targets, false) {
                b.ambiguous_globs.insert(join(scope, name), reason);
            }
        }
        for (name, target) in s.exports.iter().chain(
            s.names
                .iter()
                .filter(|(name, _)| scope.is_empty() && !s.ambiguous.contains_key(*name)),
        ) {
            if let Some(&at) = b.definitions.get(target) {
                b.definitions.entry(join(scope, name)).or_insert(at);
            }
        }
    }
    b.checkpoint()?;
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
    let local = remote
        .strip_prefix("path:")
        .and_then(|s| s.strip_suffix('#'));
    if !remote.is_empty() && local.is_none() {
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
        let physical = format!("{}{path}", local.unwrap_or(""));
        if let Some(body) = read(&physical) {
            if let Some((prev, _)) = &found {
                return Err(at.err(format!("Ambiguous module: both {prev} and {path} exist")));
            }
            found = Some((format!("{remote}{path}"), body));
        }
    }
    found.ok_or_else(|| {
        at.err(format!(
            "Module not found. Expected {}",
            candidates
                .iter()
                .map(|p| format!("{}{p}", local.unwrap_or("")))
                .collect::<Vec<_>>()
                .join(" or ")
        ))
    })
}

impl Modules {
    // Repository names are a fallback only at the start of an unqualified
    // path. Never insert them in the names or exports of a source module.
    fn first(&self, scope: &str, name: &str, at: Span) -> Result<Option<String>> {
        let local = self.lookup(scope, scope, name, at)?;
        let root = &self.scopes[scope].root;
        Ok(local.or_else(|| self.scopes[root].dependencies.get(name).cloned()))
    }

    fn external_paths(&self, b: &Build, probe: &[Token]) -> Map<(String, String), (String, Span)> {
        let mut requests = Map::new();
        let mut note = |s: &Scope, name: &str, rooted: bool, at: Span| {
            let root = &self.scopes[&s.root];
            let start = if rooted { root } else { s };
            if start.names.contains_key(name) || matches!(name, "self" | "super" | "Self") {
                return;
            }
            let alias = b.repos.get(&root.owner).and_then(|table| table.get(name));
            let repo = match alias {
                Some(url) if !rooted && !root.dependencies.contains_key(name) => url.as_str(),
                // The sibling lib.mbr remains a local module visible via ::lib.
                None if name == "lib"
                    && s.root.is_empty()
                    && !b.library
                    && !root.names.contains_key(name) =>
                {
                    ""
                }
                _ => return,
            };
            requests
                .entry((s.root.clone(), name.to_string()))
                .or_insert_with(|| (repo.to_string(), at));
        };
        for import in &self.imports {
            let rooted = import.path[0].is_empty();
            if let Some(name) = import.path.get(rooted as usize) {
                note(&self.scopes[&import.scope], name, rooted, import.at);
            }
        }
        for (s, ts) in self
            .scopes
            .values()
            .map(|s| (s, s.body.as_slice()))
            .chain(std::iter::once((&self.scopes[""], probe)))
        {
            for (i, t) in ts.iter().enumerate() {
                if t.kind == "assembly" {
                    for operand in ASM_OPERAND.find_iter(ember_asm::tokenize(&t.text).unwrap_or(""))
                    {
                        let path = operand.as_str();
                        if !path.starts_with(['\'', '"']) && path.contains("::") {
                            let name = path.trim_start_matches("::").split("::").next().unwrap();
                            note(s, name, path.starts_with("::"), t.span);
                        }
                    }
                }
                if t.kind != "identifier" {
                    continue;
                }
                if i > 0 && ts[i - 1].text == "::" {
                    // Skip subsequent segments of paths like local::std::item.
                    if t.text == "lib" && root_prefix(ts, i - 1) {
                        note(s, &t.text, true, t.span);
                    }
                } else if ts
                    .get(i + 1)
                    .is_some_and(|n| n.text == "::" && !n.starts_line_after(t))
                {
                    note(s, &t.text, false, t.span);
                }
            }
        }
        requests
    }

    fn load_library(
        &mut self,
        b: &mut Build,
        read: &mut impl FnMut(&str) -> Option<String>,
        root: &str,
        alias: &str,
        repo: &str,
        at: Span,
    ) -> Result<()> {
        let target = if !repo.is_empty() && self.loaded.contains_key(repo) {
            self.loaded[repo].clone()
        } else {
            let remote = if repo.is_empty() {
                String::new()
            } else {
                format!("{repo}#")
            };
            let root = repo.strip_prefix("path:").unwrap_or(&remote);
            if !root.is_empty()
                && let Some(text) = read(&format!("{root}/ember.toml"))
            {
                b.repos
                    .insert(repo.into(), project::aliases(&text, root, &b.resolver)?);
            }
            let (path, body) = load(b, read, &remote, "/lib", true, at)?;
            let tokens = source::append_module(b, &path, &body, read, at)?;
            // The AST normally uses the alias in qualified names. A local root
            // item or a different repository can already own that spelling.
            let target = if !repo.is_empty()
                && (self.scopes.contains_key(alias) || self.scopes[""].names.contains_key(alias))
            {
                format!("{alias}#{}", self.scopes.len())
            } else {
                alias.to_string()
            };
            self.collect(b, read, &target, &target, &remote, "", tokens, 1)?;
            if !repo.is_empty() {
                self.loaded.insert(repo.to_string(), target.clone());
                self.scopes[&target].owner = repo.to_string();
            }
            target
        };
        if repo.is_empty() {
            self.scopes[""].declare(alias, &target, at)?;
        } else {
            self.scopes[root].dependencies.insert(alias.into(), target);
        }
        Ok(())
    }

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
        let ts = source::declaration_tokens(ts);
        let mut i = 0;
        let mut nesting = 0usize;
        while i < ts.len() {
            let t = &ts[i];
            if t.text == "@"
                && t.kind != "assembly"
                && !(i > 0 && ts[i - 1].text == "return" && !t.starts_line_after(&ts[i - 1]))
            {
                let start = i;
                let attrs = annotations::prefix(&ts, &mut i)?;
                let at = attrs[0].at;
                if nesting != 0 && !(nesting == 1 && attrs[0].kind == annotations::Kind::Deref) {
                    return Err(
                        at.err("Annotations are only allowed on file or module declarations")
                    );
                }
                if attrs[0].kind == annotations::Kind::Test {
                    // Drop test bodies before resolving names and dependencies.
                    let (name, end) = testing::declaration(&ts[i..], at)?;
                    let local = root.is_empty()
                        && remote.is_empty()
                        && !b.source_file(at).is_some_and(|p| p.contains('#'));
                    b.has_local_tests |= local;
                    if local && let Some(tests) = &mut b.tests {
                        tests.push(join(scope, name));
                    } else {
                        i += end;
                    }
                } else {
                    // Keep argument paths visible to dependency resolution.
                    s.body.extend_from_slice(&ts[start..i]);
                }
                continue;
            }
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
                        b.definitions.insert(child.clone(), name.span);
                        let path = format!("{dir}/{}", name.text);
                        // A module declared by a remote include belongs to that
                        // repository even if the include is in the local root.
                        let origin = b
                            .source_file(at)
                            .and_then(|p| p.rsplit_once('#'))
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
                    "io" if ts.get(i + 2).is_some_and(|t| t.text == ":") => {
                        return Err(at.err("The io declaration was removed. Configure devices in Hardware and use their register addresses"));
                    }
                    "struct" | "enum" | "typealias" | "fn" | "static" => {
                        if let Some(name) = ts.get(i + 1).filter(|t| t.kind == "identifier") {
                            // fn Type<T>::method belongs to Type, not this module.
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
                                if matches!(t.text.as_str(), "fn" | "static") {
                                    self.values.insert(key.clone());
                                }
                                s.declare(&name.text, &key, name.span)?;
                                b.definitions.insert(key, name.span);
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
                .filter(|t| t.kind == "identifier" || (t.text == "_" && directive.text == "use"))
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
            _ if scope == from => {
                if let Some(targets) = s.ambiguous.get(name) {
                    return Err(at.err(ambiguity(name, targets.iter())));
                }
                Ok(s.names.get(name).cloned())
            }
            _ => Ok(s.exports.get(name).cloned()),
        }
    }

    fn hidden_import(&self, from: &str, scope: &str, name: &str) -> Option<String> {
        (scope != from && self.scopes[scope].names.contains_key(name)).then(|| {
            let module = if scope.is_empty() { "::" } else { scope };
            format!("Module {module} does not export {name}")
        })
    }

    fn root_hint(&self, b: &Build, scope: &str, name: &str) -> String {
        let root = &self.scopes[&self.scopes[scope].root];
        if b.repos
            .get(&root.owner)
            .is_some_and(|aliases| aliases.contains_key(name))
            && !self.scopes[scope].names.contains_key(name)
        {
            format!(". {name} is a repository alias. Remove the leading :: to use it")
        } else {
            String::new()
        }
    }

    fn imports(&mut self, b: &Build) -> Result<Vec<Diagnostic>> {
        let imports = std::mem::take(&mut self.imports);
        // Collect exclusions before expanding any wildcard, including grouped
        // imports. Still resolve the discarded path below to catch typos.
        let mut exclusions: Map<_, Set<&str>> = Map::new();
        // Reserve explicit spellings even if their targets are resolved in a
        // later round. A glob must never temporarily supply a different item.
        for import in &imports {
            if import.export || import.path.last().is_some_and(|p| p == "*") {
                continue;
            }
            if import.alias.as_deref() == Some("_") {
                let (name, path) = import.path.split_last().unwrap();
                exclusions
                    .entry((&import.scope, path))
                    .or_default()
                    .insert(name);
                continue;
            }
            let name = import
                .alias
                .as_ref()
                .or_else(|| import.path.iter().rev().find(|p| p.as_str() != "self"));
            if let Some(name) = name {
                self.scopes[&import.scope].explicit.insert(name.clone());
            }
        }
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
                        let excluded = exclusions.get(&(&import.scope, &import.path[..i]));
                        for (name, target) in self.scopes[&key].exports.clone() {
                            if import.export {
                                changed |= self.bind_import(import, &name, &target)?;
                                continue;
                            }
                            let dest = &mut self.scopes[&import.scope];
                            if dest.explicit.contains(&name)
                                || excluded.is_some_and(|set| set.contains(name.as_str()))
                            {
                                continue;
                            }
                            if let Some(prev) = dest.names.get(&name) {
                                if prev != &target {
                                    let targets = dest.ambiguous.entry(name).or_default();
                                    targets.insert(prev.clone());
                                    changed |= targets.insert(target);
                                }
                            } else {
                                dest.names.insert(name, target);
                                changed = true;
                            }
                        }
                        next.push(import);
                        continue 'item;
                    }
                    let target = if i == 0 {
                        self.first(&import.scope, segment, import.at)?
                    } else {
                        self.lookup(&import.scope, &key, segment, import.at)?
                    };
                    let Some(target) = target else {
                        if unresolved.len() < MAX_ERRORS {
                            let message = self
                                .hidden_import(&import.scope, &key, segment)
                                .unwrap_or_else(|| {
                                    let kind = if import.export { "export" } else { "import" };
                                    let mut message =
                                        format!("Unresolved {kind} {}", import.path.join("::"));
                                    if i == 1 && import.path[0].is_empty() {
                                        message.push_str(&self.root_hint(
                                            b,
                                            &import.scope,
                                            segment,
                                        ));
                                    }
                                    message
                                });
                            unresolved.push(import.at.err(message));
                        }
                        next.push(import);
                        continue 'item;
                    };
                    key = target;
                }
                if import.alias.as_deref() == Some("_") {
                    continue;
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
                self.imports = imports;
                return Ok(unresolved);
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

    // Assembly labels are local to each body. Resolve Ember operands only
    // after codegen knows all the labels, including forward references.
    pub(crate) fn asm_name(&self, scope: &str, path: &str, at: Span) -> Option<String> {
        let mut parts = path.split("::").peekable();
        let first = parts.next()?;
        let mut key = if let Some(targets) = self.scopes[scope].ambiguous.get(first) {
            self.glob_target(first, targets, parts.peek().is_some())
                .ok()?
                .to_owned()
        } else {
            self.first(scope, first, at).ok()??
        };
        for part in parts {
            if !self.scopes.contains_key(&key) {
                return None;
            }
            key = self.lookup(scope, &key, part, at).ok()??;
        }
        Some(key)
    }

    // Collapse module path prefixes, leaving enum variants and associated
    // members for the ordinary type parser. Bare names still permit locals.
    pub(crate) fn qualify(&self, scope: &str, ts: &[Token], b: &mut Build) -> Vec<Token> {
        let mut out = Vec::with_capacity(ts.len());
        let mut i = 0;
        while i < ts.len() && !b.full() {
            match self.path(b, scope, ts, i) {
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

    // A module cannot be a value, and functions/statics cannot start a
    // qualified path. Types can appear in either position. Keep imports
    // themselves strict because an alias has no such context.
    fn glob_target<'a>(
        &self,
        name: &str,
        targets: &'a Set<String>,
        prefix: bool,
    ) -> std::result::Result<&'a str, String> {
        let candidates = targets.iter().filter(|key| {
            if prefix {
                !self.values.contains(*key)
            } else {
                !self.scopes.contains_key(*key)
            }
        });
        let mut iter = candidates.clone();
        match (iter.next(), iter.next()) {
            (Some(key), None) => Ok(key),
            (None, _) => Err(ambiguity(name, targets.iter())),
            _ => Err(ambiguity(name, candidates)),
        }
    }

    fn path(&self, b: &Build, scope: &str, ts: &[Token], mut i: usize) -> Result<(Token, usize)> {
        let mut t = ts[i].clone();
        if t.kind == "assembly" {
            // Retain the definition scope even when this code is inlined elsewhere.
            t.global = Some(scope.to_owned());
            return Ok((t, i + 1));
        }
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
            let path = ts
                .get(i)
                .is_some_and(|n| n.text == "::" && !n.starts_line_after(&t));
            let mut key = if rooted {
                self.scopes[scope].root.clone()
            } else if let Some(targets) = self.scopes[scope].ambiguous.get(&t.text) {
                match self.glob_target(&t.text, targets, path) {
                    Ok(target) => target.to_owned(),
                    Err(reason) if path => return Err(t.span.err(reason)),
                    // A local binding can still shadow conflicting values.
                    Err(_) => join(scope, &t.text),
                }
            } else if path && t.text != "Self" {
                self.first(scope, &t.text, t.span)?
                    .ok_or_else(|| t.span.err(format!("Unknown module or type {}", t.text)))?
            } else if let Some(name) = self.scopes[scope].names.get(&t.text) {
                name.clone()
            } else if matches!(
                t.text.as_str(),
                "heap" | "panic" | "assert" | "Self" | "self"
            ) {
                t.text.clone()
            } else {
                join(scope, &t.text)
            };
            while ts
                .get(i)
                .is_some_and(|n| n.text == "::" && (t.text.is_empty() || !n.starts_line_after(&t)))
                && self.scopes.contains_key(&key)
            {
                let part = ts
                    .get(i + 1)
                    .filter(|p| p.kind == "identifier")
                    .ok_or_else(|| t.span.err("Expected a name after ::"))?;
                let target = if key == scope
                    && let Some(targets) = self.scopes[scope].ambiguous.get(&part.text)
                {
                    let prefix = ts
                        .get(i + 2)
                        .is_some_and(|next| next.text == "::" && !next.starts_line_after(part));
                    Some(
                        self.glob_target(&part.text, targets, prefix)
                            .map_err(|reason| part.span.err(reason))?
                            .to_owned(),
                    )
                } else {
                    self.lookup(scope, &key, &part.text, part.span)?
                };
                key = target.ok_or_else(|| {
                    if let Some(message) = self.hidden_import(scope, &key, &part.text) {
                        return part.span.err(message);
                    }
                    let module = if key.is_empty() { "::" } else { &key };
                    let mut message = format!("Unknown item {} in module {module}", part.text);
                    if rooted && t.text.is_empty() {
                        message.push_str(&self.root_hint(b, scope, &part.text));
                    }
                    part.span.err(message)
                })?;
                t.text.push_str("::");
                t.text.push_str(&part.text);
                t.span.end = part.span.end;
                t.end_line = Some(part.span.line);
                i += 2;
            }
            if key != t.text {
                t.global = Some(key);
            }
        }
        Ok((t, i))
    }
    pub(crate) fn tokens(&mut self, b: &mut Build) -> Result<Vec<Token>> {
        let mut items = vec![];
        for i in 0..self.scopes.len() {
            let (scope, s) = self.scopes.get_index_mut(i).unwrap();
            let ts = std::mem::take(&mut s.body);
            let name = scope.clone();
            items.extend(self.qualify(&name, &ts, b));
        }
        b.checkpoint()?;
        items.push(b.tokens.last().unwrap().clone());
        Ok(items)
    }
}
