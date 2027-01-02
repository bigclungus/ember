//! Completion and hover while a TOML document is incomplete. The schema is
//! shared by both GPUI editors. Paths and text come from the workspace index.
use super::{Index, lsp};
use gpui_component::input::{Rope, RopeExt};
use indexmap::IndexMap;
use regex::Regex;
use serde::Deserialize;
use std::{collections::BTreeSet, ops::Range, sync::LazyLock};

#[derive(Deserialize)]
struct Field {
    example: String,
    help: String,
    choices: Vec<String>,
}

#[derive(Deserialize)]
struct Table {
    help: String,
    fields: IndexMap<String, Field>,
}

type Schema = IndexMap<String, Table>;

#[derive(Deserialize)]
struct Catalog {
    schemas: IndexMap<String, Schema>,
    dependency: Table,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../web/ide-toml-schema.json"))
        .expect("invalid IDE TOML schema")
});

fn schema(path: &str) -> Option<&'static Schema> {
    CATALOG.schemas.get(path.rsplit('/').next()?)
}

pub(super) fn supported(path: &str) -> bool {
    schema(path).is_some()
}

fn heading(line: &str) -> Option<&str> {
    let title = line.split('#').next()?.trim();
    (title.starts_with('[') && title.ends_with(']')).then_some(title)
}

// Mask punctuation inside string values, retaining byte positions within
// the line. An open quote is common when requesting value suggestions.
fn code(line: &str) -> String {
    static STRINGS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r##""(?:[^"\\]|\\.)*"?|'[^']*'?|#.*"##).unwrap());
    STRINGS
        .replace_all(line, |c: &regex::Captures<'_>| {
            if c[0].starts_with('#') {
                String::new()
            } else {
                "_".repeat(c[0].len())
            }
        })
        .into_owned()
}

fn is_key(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn key(line: &str) -> Option<&str> {
    let name = line.split_once('=')?.0.trim();
    (!name.is_empty() && name.chars().all(|c| is_key(c) || c == '.')).then_some(name)
}

fn dependency_scope(schema: &Schema, section: &str, prefix: &str) -> bool {
    schema.contains_key("[dependencies]")
        && (section.starts_with("[dependencies.")
            || section == "[dependencies]" && (prefix.contains('{') || prefix.contains('.')))
}

pub(super) fn hover(path: &str, text: &Rope, offset: usize) -> Option<lsp::Hover> {
    let schema = schema(path)?;
    let src = text.to_string();
    let start = text.line_start_offset(text.offset_to_position(offset).line as usize);
    let line = src[start..].split('\n').next()?;
    let col = offset.checked_sub(start)?;
    let masked = code(line);
    if col >= masked.len() && masked.len() < line.len() {
        return None;
    }
    let help = if let Some(h) = heading(line) {
        if dependency_scope(schema, h, "") {
            &CATALOG.dependency.help
        } else {
            &schema.get(h)?.help
        }
    } else {
        let section = src[..start].lines().rev().find_map(heading).unwrap_or("");
        let before = masked.get(..col)?;
        let after = masked.get(col..)?;
        let left = before.trim_end_matches(is_key).len();
        let rest = after.trim_start_matches(is_key);
        let name = &masked[left..masked.len() - rest.len()];
        if name.is_empty() || !rest.trim_start().starts_with('=') {
            return None;
        }
        if dependency_scope(schema, section, before) {
            &CATALOG.dependency.fields.get(name)?.help
        } else if section == "[dependencies]" {
            &CATALOG.dependency.help
        } else {
            let table = schema.get(section)?;
            table.fields.get(name).map_or(&table.help, |f| &f.help)
        }
    };
    Some(lsp::Hover {
        contents: lsp::HoverContents::Markup(lsp::MarkupContent {
            kind: lsp::MarkupKind::PlainText,
            value: help.clone(),
        }),
        range: None,
    })
}

// GPUI inserts literal text, so use the default values in snippet tab stops.
fn example(field: &Field) -> String {
    static STOP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$\{\d+:([^}]*)\}").unwrap());
    STOP.replace_all(&field.example, "$1").into_owned()
}

fn directories(index: &Index, file: &str, members: bool) -> Vec<String> {
    let base = &file[..file.rfind('/').map_or(0, |i| i + 1)];
    let mut dirs = BTreeSet::new();
    for path in index.symbols.keys() {
        let Some((dir, leaf)) = path.strip_prefix(base).and_then(|p| p.rsplit_once('/')) else {
            continue;
        };
        if !dir.split('/').all(|s| {
            !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| is_key(c) || c == '.')
        }) {
            continue;
        }
        if matches!(leaf, "lib.mbr" | "lib.ember")
            || members && matches!(leaf, "main.mbr" | "main.ember" | "ember.toml")
        {
            dirs.insert(if members {
                dir.to_owned()
            } else {
                format!("./{dir}")
            });
        }
    }
    dirs.into_iter().collect()
}

fn banks(src: &str) -> Vec<String> {
    static BANK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^\s*name\s*=\s*["']([A-Za-z]\w*)["']"#).unwrap());
    let mut names = vec![];
    let mut bank = false;
    for line in src.lines() {
        if let Some(h) = heading(line) {
            bank = h == "[[banks]]";
        } else if bank && let Some(c) = BANK.captures(line) {
            names.push(c[1].to_owned());
        }
    }
    names
}

pub(super) fn completions(
    path: &str,
    text: &Rope,
    offset: usize,
    index: &Index,
) -> Vec<lsp::CompletionItem> {
    let mut items = vec![];
    let Some(schema) = schema(path) else {
        return items;
    };
    let src = text.to_string();
    let start = text.line_start_offset(text.offset_to_position(offset).line as usize);
    let line = src[start..].split('\n').next().unwrap_or("");
    let col = offset - start;
    let (prefix, suffix) = line.split_at(col);
    let before = code(prefix);
    if before.len() != prefix.len() {
        return items; // comment
    }
    let mut add = |label: &str, range: Range<usize>, insert: String, help: &str| {
        // GPUI expects explicit edit ranges for replacement. insert_text alone
        // would append to a partially typed key instead.
        let query = line[range.start..col].to_ascii_lowercase();
        if !label.to_ascii_lowercase().contains(&query) || items.len() >= 150 {
            return;
        }
        items.push(lsp::CompletionItem {
            label: label.into(),
            detail: Some(help.into()),
            documentation: Some(lsp::Documentation::String(help.into())),
            text_edit: Some(lsp::CompletionTextEdit::Edit(lsp::TextEdit {
                range: lsp::Range::new(
                    text.offset_to_position(start + range.start),
                    text.offset_to_position(start + range.end),
                ),
                new_text: insert,
            })),
            ..Default::default()
        });
    };
    let masked = code(line);
    let mut section = "";
    let mut keys = BTreeSet::new();
    let mut members = false;
    for prev in src[..start].lines() {
        if let Some(h) = heading(prev) {
            section = h;
            keys.clear();
            members = false;
        } else {
            if let Some(k) = key(prev) {
                keys.insert(k);
            }
            if section == "[workspace]" {
                members = (members || key(prev) == Some("members") && code(prev).contains('['))
                    && !code(prev).contains(']');
            }
        }
    }
    for next in src[start..]
        .lines()
        .skip(1)
        .take_while(|l| heading(l).is_none())
    {
        if let Some(k) = key(next) {
            keys.insert(k);
        }
    }
    members = (members
        || section == "[workspace]" && key(&before) == Some("members") && before.contains('['))
        && !before.contains(']');
    let opening = prefix.trim_start();
    if !members && (opening.is_empty() || opening.starts_with('[')) {
        let from = col - opening.len();
        let to = if opening.is_empty() {
            col
        } else {
            line.len()
                - suffix
                    .trim_start_matches(|c| is_key(c) || c == '.' || c == ']')
                    .len()
        };
        for (name, table) in schema {
            if name.is_empty() || name == "[[parts]]" {
                continue;
            }
            if name.starts_with("[nodes.") {
                if section != "[[nodes]]" {
                    continue;
                }
            } else if !name.starts_with("[[")
                && src.lines().any(|l| heading(l) == Some(name.as_str()))
            {
                continue;
            }
            add(name, from..to, name.clone(), &table.help);
        }
        if !opening.is_empty() {
            return items;
        }
    }

    let inline = before.rfind('{').filter(|at| !before[*at..].contains('}'));
    let fragment = if inline.is_some() {
        before.rsplit(['{', ',']).next().unwrap_or("")
    } else {
        &before
    };
    let alias = dependency_scope(schema, section, &before);
    let scope = if alias {
        Some(&CATALOG.dependency)
    } else {
        schema.get(section)
    };
    let name = if members {
        Some("members")
    } else {
        key(fragment).and_then(|k| k.rsplit('.').next())
    };
    let from = prefix.trim_end_matches(is_key).len();
    let to = line.len() - suffix.trim_start_matches(is_key).len();
    if section == "[dependencies]" && !alias {
        if name.is_some() && !before.split_once('=').unwrap().1.trim().is_empty() {
            return items;
        }
        let left = if name.is_some() { "" } else { "alias = " };
        for k in ["git", "path"] {
            let field = &CATALOG.dependency.fields[k];
            add(
                &format!("{k} dependency"),
                from..to,
                format!("{left}{{ {k} = {} }}", example(field)),
                &field.help,
            );
        }
        return items;
    }
    if let Some(k) = name {
        let port = section == "[nodes.ports]"
            || (section == "[[nodes]]" && inline.is_some() && key(&before) == Some("ports"));
        let field = scope.and_then(|table| table.fields.get(k));
        let help = if port {
            &schema["[nodes.ports]"].help
        } else if let Some(field) = field {
            &field.help
        } else {
            return items;
        };
        let cut = if members {
            before.rfind(['[', ','])
        } else {
            before.rfind('=')
        };
        let value = prefix[cut.map_or(0, |i| i + 1)..].trim_start();
        let quote = value.chars().next().filter(|c| matches!(*c, '"' | '\''));
        let mut from = col - value.len();
        let mut to = line.len()
            - suffix
                .trim_start_matches(|c| is_key(c) || c == '.' || c == '/')
                .len();
        let mut close = false;
        if let Some(q) = quote {
            if value[1..].contains(q) {
                return items;
            }
            from += 1;
            if let Some(i) = suffix.find(q) {
                to = col + i;
            } else {
                close = true;
            }
        }
        let choices = if port {
            banks(&src)
        } else {
            match k {
                "path" => directories(index, path, false),
                "members" if members => directories(index, path, true),
                "entry" if section == "[firmware]" => index
                    .symbols
                    .keys()
                    .filter(|p| {
                        crate::project::valid(p)
                            && (crate::project::ember(p) || crate::project::asm(p))
                    })
                    .cloned()
                    .collect(),
                "source" => index
                    .symbols
                    .keys()
                    .filter(|p| !p.contains(':') && p.to_ascii_lowercase().ends_with(".ts"))
                    .map(|p| format!("/{}", p.trim_start_matches('/')))
                    .collect(),
                _ => field.unwrap().choices.clone(),
            }
        };
        if choices.is_empty()
            && quote.is_none()
            && !members
            && let Some(spec) = field
        {
            add(k, from..to, example(spec), help);
        }
        for choice in choices {
            let replacement = if let Some(q) = quote {
                if close {
                    format!("{choice}{q}")
                } else {
                    choice.clone()
                }
            } else if port || members || field.is_some_and(|f| f.example.starts_with('"')) {
                serde_json::to_string(&choice).unwrap()
            } else {
                choice.clone()
            };
            add(&choice, from..to, replacement, help);
        }
        return items;
    }
    if let Some(open) = inline {
        keys.clear();
        let current = before[open + 1..].matches(',').count();
        for (i, part) in masked[open + 1..].split(',').enumerate() {
            if i != current
                && let Some(k) = key(part)
            {
                keys.insert(k);
            }
        }
    }
    if let Some(table) = scope {
        for (k, field) in &table.fields {
            if keys.contains(k.as_str())
                || alias
                    && (keys.contains("path")
                        || k == "path" && (keys.contains("git") || keys.contains("rev")))
            {
                continue;
            }
            let insert = if line[to..].trim_start().starts_with('=') {
                k.clone()
            } else {
                format!("{k} = {}", example(field))
            };
            add(k, from..to, insert, &field.help);
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hints(path: &str, marked: &str) -> IndexMap<String, String> {
        let mut index = Index::default();
        for name in [
            "std/lib.mbr",
            "sandbox/main.mbr",
            "boot.asm",
            "sandbox/drivers/lib.ember",
            "devices/counter.ts",
            "docs://sdk.ts",
            "std://core/lib.mbr",
        ] {
            index.add(name, "");
        }
        let text = marked.replace('|', "");
        let rope = Rope::from(text.as_str());
        completions(path, &rope, marked.find('|').unwrap(), &index)
            .into_iter()
            .map(|item| {
                let Some(lsp::CompletionTextEdit::Edit(edit)) = item.text_edit else {
                    panic!("completion requires an explicit replacement range")
                };
                let mut applied = text.clone();
                applied.replace_range(
                    rope.position_to_offset(&edit.range.start)
                        ..rope.position_to_offset(&edit.range.end),
                    &edit.new_text,
                );
                (item.label, applied)
            })
            .collect()
    }

    fn help(path: &str, marked: &str) -> String {
        let rope = Rope::from(marked.replace('|', "").as_str());
        match hover(path, &rope, marked.find('|').unwrap()).map(|h| h.contents) {
            Some(lsp::HoverContents::Markup(m)) => m.value,
            _ => String::new(),
        }
    }

    #[test]
    fn firmware_uses_workspace_entries_and_numeric_widths() {
        let path = "fpga.toml";
        let entries = hints(path, "[firmware]\nentry = |");
        assert!(entries["sandbox/main.mbr"].ends_with("entry = \"sandbox/main.mbr\""));
        assert!(entries["boot.asm"].ends_with("entry = \"boot.asm\""));
        assert!(!entries.contains_key("std://core/lib.mbr"));
        let widths = hints(path, "[firmware]\nwidth = |");
        assert!(widths["16"].ends_with("width = 16"));
        assert!(help(path, "[firmware]\nwi|dth = 16").contains("little-endian"));
    }

    #[test]
    fn workspace_headers_members_and_repeated_overrides() {
        let path = "ember.workspace.toml";
        let rule = "[[dependency-overrides]]";
        assert_eq!(hints(path, "[[dep|]]")[rule], rule);
        assert_eq!(
            hints(path, "[workspace]\nme|mbers = []")["members"],
            "[workspace]\nmembers = []"
        );
        let members = "[workspace]\nmembers = [\n  \"sandbox\",\n  \"s|t\"\n]";
        assert!(hints(path, members)["std"].ends_with("  \"std\"\n]"));
        let fields = hints(path, "[[dependency-overrides]]\ngit = 'g'\n|\nrev = 'v'");
        assert!(!fields.contains_key("git") && !fields.contains_key("rev"));
        assert!(fields.contains_key("path") && fields.contains_key(rule));
        let aliases = hints(
            path,
            "[[dependency-overrides]]\ngit = 'g'\n[[dependency-overrides]]\n|",
        );
        assert!(aliases.contains_key("git"));
        let local = hints(
            path,
            "[workspace]\nmembers = ['std']\n[[dependency-overrides]]\npath = \"|",
        );
        assert!(local["./std"].ends_with("path = \"./std\""));
        assert!(help(path, "[[dependency-overrides]]\nr|ev = \"tag\"").contains("Omit rev"));
        assert!(hints(path, "# members = [|").is_empty());
    }

    #[test]
    fn manifest_paths_are_relative_and_git_fields_are_exclusive() {
        let path = "sandbox/ember.toml";
        assert_eq!(hints(path, "[dep|")["[dependencies]"], "[dependencies]");
        let install = hints(path, "[dependencies]\nstd = |");
        assert!(install["git dependency"].contains("https://github.com/owner/repo"));
        let git = hints(path, "[dependencies]\nstd = { git = '⭐ #,', | }");
        assert_eq!(git.keys().map(String::as_str).collect::<Vec<_>>(), ["rev"]);
        let local = hints(path, "[dependencies]\ndrv = { path = \"|\" }");
        assert_eq!(local.len(), 1);
        assert!(local["./drivers"].ends_with("path = \"./drivers\" }"));
        assert!(hints(path, "[dependencies]\ndrv = { path = 'x', | }").is_empty());
        let rev = hints(path, "[dependencies]\nstd = { git = '⭐ #,', rev = 'HE|' }");
        assert!(rev["HEAD"].ends_with("rev = 'HEAD' }"));
        assert!(help(path, "[dependencies]\nstd = { g|it = 'x' }").contains("GitHub"));
        assert!(hints(path, "[dependencies.std]\nrev = 'x'\ng|").contains_key("git"));
        assert!(help("ember.lock", "[com|mits]").contains("pins"));
        assert!(help(path, "[dependencies]\n# g|it = 1").is_empty());
    }

    #[test]
    fn board_hints_follow_the_current_device_or_bank() {
        let file = "board.toml";
        let bank = hints(file, "[[banks]]\npolicy = |");
        assert!(bank["priority"].ends_with("policy = \"priority\""));
        assert_eq!(
            hints(file, "[[banks]]\nlanes = |")["2"],
            "[[banks]]\nlanes = 2"
        );
        let sources = hints(file, "[[nodes]]\nsource = |");
        assert_eq!(sources.len(), 1);
        assert!(sources["/devices/counter.ts"].ends_with("source = \"/devices/counter.ts\""));
        let node = "[[banks]]\nname = 'vram'\n[[nodes]]\n";
        assert!(!hints(file, &format!("{node}|")).contains_key("lanes"));
        let ports = hints(file, &format!("{node}[nodes.ports]\nvideo = |"));
        assert!(ports["vram"].ends_with("video = \"vram\""));
        let inline = hints(file, &format!("{node}ports = {{ video = \"|\" }}"));
        assert!(inline["vram"].ends_with("video = \"vram\" }"));
        assert!(help(file, "[[nodes]]\ni|rq = 256").contains("polling"));
        assert!(hints("unrelated.toml", "[|").is_empty());
    }
}
