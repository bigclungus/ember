//! A small lexical index from the editor's current, unsaved syntax trees.
//! A declaration has a byte scope in its own buffer, never in another document.
use super::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct Symbols(Arc<HashMap<String, Vec<Decl>>>);

pub(super) type Project = Vec<(usize, String, Symbols)>;
#[derive(Debug)]
pub(super) struct Decl {
    name: String,
    scope: Range<usize>,
    owner: Option<String>,
    instance_of: Option<String>,
    kind: &'static str,
    pub(super) detail: String,
    line: usize,
    col: usize,
}
#[derive(Debug)]
pub(super) struct Definition<'a> {
    pub file: usize,
    pub filename: &'a str,
    pub decl: &'a Decl,
}
impl Definition<'_> {
    pub fn target(&self) -> (usize, usize, usize) {
        (self.file, self.decl.line, self.decl.col)
    }
    pub fn label(&self) -> String {
        let place = if self.file == usize::MAX {
            format!("Line {}", self.decl.line)
        } else {
            format!("{} · {}", self.filename, self.decl.line)
        };
        format!("{}  ·  {}", self.decl.kind, place)
    }
    pub fn detail(&self) -> &str {
        &self.decl.detail
    }
}

pub(super) fn word(text: &str, pos: usize) -> Range<usize> {
    let left = text[..pos]
        .char_indices()
        .rev()
        .find(|(_, c)| !sv_word(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let right = text[pos..]
        .find(|c| !sv_word(c))
        .map_or(text.len(), |i| pos + i);
    left..right
}

fn ancestor<'a>(node: Node<'a>, kinds: &[&str]) -> Option<Node<'a>> {
    let mut n = node;
    loop {
        if kinds.contains(&n.kind()) {
            return Some(n);
        }
        n = n.parent()?;
    }
}

fn raw<'a>(text: &'a str, n: Node) -> &'a str {
    text.get(n.byte_range()).unwrap_or("")
}

const MODULES: &[&str] = &[
    "module_declaration",
    "interface_declaration",
    "package_declaration",
    "class_declaration",
];
const SCOPES: &[&str] = &[
    "module_declaration",
    "package_declaration",
    "class_declaration",
    "interface_declaration",
    "task_declaration",
    "function_declaration",
    "seq_block",
    "generate_block",
    "for_loop_statement",
    "loop_statement",
];
const INSTANCES: &[&str] = &[
    "module_instantiation",
    "interface_instantiation",
    "program_instantiation",
];

fn owner(text: &str, node: Node) -> Option<String> {
    let m = ancestor(node, MODULES)?;
    let n = m
        .child_by_field_name("name")
        .or_else(|| m.named_child(0)?.child_by_field_name("name"))?;
    Some(raw(text, n).to_owned())
}

/// Single-line signatures keep the information useful when declarations span rows.
fn summary(text: &str, n: Node, kind: &str) -> String {
    let detail = raw(text, n);
    let line = match kind {
        "Module" | "Class" | "Package" | "Interface" | "Instance" => {
            detail.split(['(', ';']).next().unwrap_or(detail)
        }
        "Function" | "Task" => detail.split(';').next().unwrap_or(detail),
        _ => detail,
    };
    let s = line
        .split_whitespace()
        .take(32)
        .collect::<Vec<_>>()
        .join(" ");
    if s.chars().count() > 148 {
        format!("{}…", s.chars().take(147).collect::<String>())
    } else {
        s
    }
}

fn declaration(id: Node, text: &str) -> Option<Decl> {
    let parent = id.parent()?;
    let is = |field: &str| parent.child_by_field_name(field) == Some(id);
    let first = parent.named_child(0) == Some(id);
    let mut definition = parent;
    let mut scope_node = Some(parent);
    let mut instance_of = None;
    let kind = match parent.kind() {
        "module_nonansi_header" | "module_ansi_header" if is("name") => {
            scope_node = None;
            "Module"
        }
        "interface_ansi_header" | "interface_nonansi_header" if is("name") => {
            scope_node = None;
            "Interface"
        }
        "package_declaration" if is("name") => {
            scope_node = None;
            "Package"
        }
        "class_declaration" if is("name") => {
            scope_node = None;
            "Class"
        }
        "ansi_port_declaration" if is("port_name") => "Port",
        "tf_port_item" if is("name") => "Argument",
        "list_of_port_identifiers"
        | "list_of_variable_identifiers"
        | "list_of_variable_port_identifiers" => {
            definition = parent.parent()?;
            if ancestor(parent, &["port_declaration", "tf_port_declaration"]).is_some() {
                "Port"
            } else {
                "Variable"
            }
        }
        "variable_decl_assignment" if is("name") => {
            definition = ancestor(parent, &["data_declaration", "for_variable_declaration"])
                .unwrap_or(parent);
            "Variable"
        }
        "net_decl_assignment" if first => {
            definition = ancestor(parent, &["net_declaration"]).unwrap_or(parent);
            "Net"
        }
        "param_assignment" | "type_assignment" if first => {
            definition = ancestor(
                parent,
                &[
                    "parameter_declaration",
                    "local_parameter_declaration",
                    "parameter_port_declaration",
                ],
            )
            .unwrap_or(parent);
            "Parameter"
        }
        "type_declaration" if is("type_name") => "Type",
        "enum_name_declaration" if first => "Enum value",
        "function_body_declaration" | "task_body_declaration" if is("name") => {
            definition = parent.parent()?;
            scope_node = definition.parent();
            if parent.kind() == "function_body_declaration" {
                "Function"
            } else {
                "Task"
            }
        }
        "name_of_instance" if is("instance_name") => {
            definition = ancestor(parent, INSTANCES)?;
            instance_of = definition
                .child_by_field_name("instance_type")
                .map(|n| raw(text, n).to_owned());
            "Instance"
        }
        "list_of_genvar_identifiers" | "genvar_initialization" if first => "Genvar",
        "macro_identifier" | "text_macro_name"
            if first && ancestor(parent, &["text_macro_definition"]).is_some() =>
        {
            definition = ancestor(parent, &["text_macro_definition"])?;
            scope_node = None;
            "Macro"
        }
        _ => return None,
    };
    let scope = scope_node
        .and_then(|n| ancestor(n, SCOPES))
        .map_or(0..text.len() + 1, |n| n.byte_range());
    let mut detail = summary(text, definition, kind);
    // ANSI declarations can inherit the previous port's direction and type.
    if matches!(kind, "Port" | "Argument") && definition == parent && detail == raw(text, id) {
        let mut prev = parent.prev_named_sibling();
        while let Some(p) = prev {
            if p.kind() == parent.kind()
                && let Some(name) = p
                    .child_by_field_name("port_name")
                    .or_else(|| p.child_by_field_name("name"))
            {
                let prefix = text[p.start_byte()..name.start_byte()].trim();
                if !prefix.is_empty() {
                    detail = format!(
                        "{} {detail}",
                        prefix.split_whitespace().collect::<Vec<_>>().join(" ")
                    );
                    break;
                }
            }
            prev = p.prev_named_sibling();
        }
    }
    let pos = id.start_position();
    Some(Decl {
        name: raw(text, id).to_string(),
        scope,
        owner: scope_node.and_then(|n| owner(text, n)),
        instance_of,
        kind,
        detail,
        line: pos.row + 1,
        col: text[id.start_byte() - pos.column..id.start_byte()]
            .chars()
            .count()
            + 1,
    })
}

impl Symbols {
    pub fn index(text: &str, tree: Option<&Tree>) -> Self {
        let Some(tree) = tree else {
            return Self::default();
        };
        let mut map = HashMap::<String, Vec<Decl>>::new();
        let mut cursor = tree.walk();
        'walk: loop {
            let n = cursor.node();
            if matches!(n.kind(), "simple_identifier" | "escaped_identifier")
                && !n.is_missing()
                && let Some(d) = declaration(n, text)
            {
                map.entry(d.name.clone()).or_default().push(d)
            }
            if cursor.goto_first_child() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
        Self(Arc::new(map))
    }
    fn entries(&self) -> impl Iterator<Item = &Decl> {
        self.0.values().flatten()
    }
    fn get(&self, name: &str) -> impl Iterator<Item = &Decl> {
        self.0.get(name).into_iter().flatten()
    }
    pub(super) fn local(&self, name: &str, pos: usize) -> Option<&Decl> {
        self.get(name)
            .filter(|d| d.scope.contains(&pos))
            .min_by_key(|d| d.scope.len())
    }
}

impl Buffer {
    pub(super) fn leaf(&self, at: usize) -> Option<Node<'_>> {
        if at >= self.text.len() {
            return None;
        }
        self.tree
            .as_ref()?
            .root_node()
            .descendant_for_byte_range(at, at + 1)
    }
    pub(super) fn in_literal(&self, at: usize) -> bool {
        let Some(n) = self.leaf(at) else {
            return false;
        };
        ancestor(
            n,
            &[
                "one_line_comment",
                "block_comment",
                "string_literal",
                "quoted_string",
                "system_lib_string",
                "integral_number",
                "real_number",
                "unbased_unsized_literal",
            ],
        )
        .is_some()
    }
    pub(super) fn identifier(&self, pos: usize) -> Option<Range<usize>> {
        let r = word(&self.text, pos);
        if r.is_empty() || self.in_literal(r.start) {
            return None;
        }
        self.leaf(r.start)
            .filter(|n| n.kind() == "simple_identifier")
            .map(|_| r)
    }
    /// Resolve both .port(actual) and instance.member, including cross-file ports.
    pub(super) fn member_owner(&self, start: usize) -> Option<String> {
        let preceding = self.text[..start].trim_end();
        if let Some(left) = preceding.strip_suffix("::") {
            return Some(left[word(left, left.len())].to_owned());
        }
        let left = preceding.strip_suffix('.')?.trim_end();
        let name = &left[word(left, left.len())];
        if !name.is_empty() {
            return self.symbols.local(name, start)?.instance_of.clone();
        }
        if let Some(instance) = self
            .leaf(start)
            .or_else(|| self.leaf(start.saturating_sub(1)))
            .and_then(|n| ancestor(n, INSTANCES))
        {
            return instance
                .child_by_field_name("instance_type")
                .map(|n| raw(&self.text, n).to_owned());
        }
        // In an incomplete instantiation the parser can still be recovering.
        let stmt = left.rsplit(';').next()?.trim();
        let name = stmt.split(|c| !sv_word(c)).next()?;
        (!name.is_empty() && !KEYWORDS.split_whitespace().any(|k| k == name))
            .then(|| name.to_owned())
    }
    pub(super) fn definition<'a>(
        &'a self,
        offset: usize,
        project: &'a Project,
    ) -> Option<Definition<'a>> {
        let range = self.identifier(offset)?;
        let name = &self.text[range.clone()];
        let owner = self.member_owner(range.start);
        let local = |decl| Definition {
            file: usize::MAX,
            filename: "",
            decl,
        };
        if let Some(owner) = owner.as_deref() {
            let member = |d: &&Decl| d.owner.as_deref() == Some(owner);
            if let Some(d) = self.symbols.get(name).find(member) {
                return Some(local(d));
            }
            for (file, filename, symbols) in project {
                if let Some(decl) = symbols.get(name).find(member) {
                    return Some(Definition {
                        file: *file,
                        filename,
                        decl,
                    });
                }
            }
            return None;
        }
        if let Some(d) = self.symbols.local(name, range.start) {
            return Some(local(d));
        }
        for (file, filename, symbols) in project {
            if let Some(decl) = symbols.get(name).find(|d| {
                d.owner.is_none() || matches!(d.kind, "Type" | "Function" | "Task" | "Enum value")
            }) {
                return Some(Definition {
                    file: *file,
                    filename,
                    decl,
                });
            }
        }
        None
    }
    pub(super) fn suggestions(
        &self,
        start: usize,
        prefix: &str,
        project: &Project,
    ) -> Vec<(String, bool)> {
        let owner = self.member_owner(start);
        let mut seen = std::collections::HashSet::new();
        let mut choices = Vec::new();
        let mut add = |name: &str| {
            if name != prefix && name.starts_with(prefix) && seen.insert(name.to_string()) {
                choices.push((name.to_string(), false));
            }
        };
        for d in self.symbols.entries() {
            if owner
                .as_ref()
                .map_or_else(|| d.scope.contains(&start), |m| d.owner.as_ref() == Some(m))
            {
                add(&d.name);
            }
        }
        for (_, _, symbols) in project {
            for d in symbols.entries() {
                if owner.as_ref().map_or_else(
                    || d.owner.is_none() || matches!(d.kind, "Type" | "Enum value"),
                    |m| d.owner.as_ref() == Some(m),
                ) {
                    add(&d.name);
                }
            }
        }
        choices.sort_unstable();
        if owner.is_none() {
            for kw in KEYWORDS.split_whitespace() {
                if kw.starts_with(prefix) && kw != prefix && seen.insert(kw.to_owned()) {
                    choices.push((kw.to_owned(), true));
                }
            }
        }
        choices
    }
}
