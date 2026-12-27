//! Editor services operate on unsaved buffers, even when the entry doesn't build.
use crate::{
    engine::{Location, Output},
    project::{asm, ember},
};
use anyhow::Result;
use gpui::{App, Context, Task, Window};
use gpui_component::input::*;
use gpui_kit::base::input::DiagnosticSet;
use lsp_types as lsp;
use regex::Regex;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    sync::LazyLock,
};

#[path = "language/completion.rs"]
mod completion;
#[path = "language/config.rs"]
mod config;
#[path = "language/syntax.rs"]
mod syntax;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SymbolKind {
    Function,
    Label,
    Module,
    Type,
    Static,
    Local,
}
#[derive(Clone)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub name: String,
    pub qualified: String,
    pub detail: String,
    pub docs: String,
    pub at: Location,
}
#[derive(Default)]
struct FileSymbols {
    items: Vec<Symbol>,
    members: Vec<completion::Member>,
    // Source-order row indices let the virtual list skip locals without
    // scanning the file or copying symbol names on every frame.
    outline: Vec<usize>,
}
#[derive(Default)]
pub struct Index {
    pub output: std::sync::Weak<Output>,
    symbols: BTreeMap<String, FileSymbols>,
    pub marks: BTreeMap<String, BTreeMap<usize, LineDecoration>>,
}
pub type Shared = Rc<RefCell<Index>>;
impl Index {
    pub fn remove(&mut self, path: &str) {
        self.symbols.remove(path);
    }
    pub fn add(&mut self, path: &str, src: &str) {
        let mut members = vec![];
        let mut items = vec![];
        let lines: Vec<_> = src.lines().collect();
        if asm(path) || path == "<assembly>" {
            static LABEL: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"^\s*(?:@\w+:\w+\s+(\w+)|(\w+):)").unwrap());
            for (i, line) in lines.iter().enumerate() {
                if let Some(c) = LABEL.captures(line) {
                    let name = c.get(1).or_else(|| c.get(2)).unwrap();
                    items.push(Symbol {
                        kind: SymbolKind::Label,
                        name: name.as_str().into(),
                        qualified: name.as_str().into(),
                        detail: line.trim().into(),
                        docs: String::new(),
                        at: Location {
                            path: path.into(),
                            line: i + 1,
                            col: name.start() + 1,
                        },
                    });
                }
            }
        } else if ember(path) {
            let mut ts = vec![];
            let _ = ember_compiler::lex(src, &mut ts, true);
            let mut scopes = vec![completion::module(path)];
            let mut owner = String::new();
            for (i, t) in ts.iter().enumerate() {
                match t.text.as_str() {
                    "{" => {
                        scopes.push(std::mem::take(&mut owner));
                        continue;
                    }
                    "}" => {
                        if scopes.len() > 1 {
                            scopes.pop();
                        }
                        continue;
                    }
                    ";" => {
                        owner.clear();
                        continue;
                    }
                    "fn" | "let" | "static" | "mod" | "struct" | "enum" | "typealias" | "impl" => {}
                    _ => continue,
                }
                let mut j = i + 1 + usize::from(ts.get(i + 1).is_some_and(|n| n.text == "mut"));
                if matches!(t.text.as_str(), "fn" | "impl") {
                    j = completion::after_arguments(&ts, j);
                    while ts
                        .get(j)
                        .is_some_and(|x| matches!(x.text.as_str(), "*" | "&"))
                    {
                        j += 1;
                    }
                }
                let mut receiver = None;
                // The declared name in `fn Vec<T>.last(self)` is "last".
                if t.text == "fn"
                    && let Some(candidate) = ts.get(j)
                {
                    let mut k = j + 1;
                    if ts.get(k).is_some_and(|x| x.text == "<") {
                        while ts.get(k).is_some_and(|x| {
                            !matches!(x.text.as_str(), "." | "(" | "{" | ";" | "=" | "fn")
                        }) {
                            k += 1;
                        }
                    }
                    if ts.get(k).is_some_and(|x| x.text == ".") {
                        receiver = Some(&candidate.text);
                        j = k + 1;
                    }
                }
                let Some(name) = ts.get(j) else {
                    continue;
                };
                if name.kind != "identifier" && t.text != "impl" && receiver.is_none() {
                    continue;
                }
                if t.text == "impl"
                    || t.text == "mod" && ts.get(i + 2).is_some_and(|n| n.text == "{")
                {
                    owner = name.text.clone();
                }
                if t.text == "impl" {
                    continue;
                }
                let detail = lines
                    .get(t.span.line - 1)
                    .unwrap_or(&"")
                    .chars()
                    .skip(t.span.col - 1)
                    .collect::<String>()
                    .trim()
                    .split('{')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let qualified = scopes
                    .iter()
                    .chain(receiver)
                    .chain([&name.text])
                    .filter(|s| !s.is_empty())
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("::");
                if matches!(t.text.as_str(), "struct" | "enum") {
                    completion::record_members(&ts, j, &qualified, t.text == "enum", &mut members);
                }
                let docs = ts[..=i]
                    .iter()
                    .rev()
                    .take_while(|k| k.span.line == t.span.line)
                    .find(|k| !k.docs.is_empty())
                    .map(|k| k.docs.clone())
                    .unwrap_or_default();
                items.push(Symbol {
                    kind: match t.text.as_str() {
                        "fn" => SymbolKind::Function,
                        "let" => SymbolKind::Local,
                        "mod" => SymbolKind::Module,
                        "static" => SymbolKind::Static,
                        _ => SymbolKind::Type,
                    },
                    name: name.text.clone(),
                    qualified,
                    detail,
                    docs,
                    at: Location {
                        path: path.into(),
                        line: name.span.line,
                        col: name.span.col,
                    },
                });
            }
        }
        let outline = items
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.kind != SymbolKind::Local).then_some(i))
            .collect();
        self.symbols.insert(
            path.into(),
            FileSymbols {
                items,
                outline,
                members,
            },
        );
    }
    pub fn outline(&self, path: &str) -> impl ExactSizeIterator<Item = &Symbol> {
        let (items, rows) = self
            .symbols
            .get(path)
            .map(|s| (s.items.as_slice(), s.outline.as_slice()))
            .unwrap_or_default();
        rows.iter().map(move |&i| &items[i])
    }
    pub fn all(&self) -> impl Iterator<Item = &Symbol> {
        self.symbols.values().flat_map(|file| &file.items)
    }
    fn at(&self, at: &Location) -> Option<&Symbol> {
        self.symbols
            .get(&at.path)?
            .items
            .iter()
            .find(|s| s.at.line == at.line && s.at.col == at.col)
    }

    pub fn lookup(&self, path: &str, query: &str, line: usize) -> Option<&Symbol> {
        if query.contains("::")
            && let Some(out) = self.output.upgrade()
            && let Some(at) = out.definition(path, query)
            && let Some(s) = self.at(at)
        {
            return Some(s);
        }
        let name = query.rsplit("::").next()?;
        self.all().filter(|s| s.name == name).min_by_key(|s| {
            (
                query.contains("::") && !s.qualified.ends_with(query),
                s.at.path != path,
                s.at.path.starts_with("std://"),
                s.at.line > line,
                s.at.line.abs_diff(line),
            )
        })
    }
}
pub fn word(text: &Rope, offset: usize, prefix: bool) -> String {
    let pos = text.offset_to_position(offset);
    let start = text.line_start_offset(pos.line as usize);
    let end = if prefix {
        offset
    } else {
        text.word_range(offset).map(|r| r.end).unwrap_or(offset)
    };
    text.slice(start..end.max(start))
        .to_string()
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .next()
        .unwrap_or("")
        .into()
}
struct Provider {
    path: String,
    index: Shared,
    editor: gpui::WeakEntity<EditorState>,
}
impl CompletionProvider for Provider {
    fn is_completion_trigger(&self, _: usize, s: &str, _: &mut App) -> bool {
        s.len() == 1
            && (s
                .chars()
                .any(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
                || (ember(&self.path) && s == ".")
                || config::supported(&self.path)
                    && matches!(s, "[" | "{" | "," | "=" | "\"" | "'" | "." | "/" | "-"))
    }
    fn completions(
        &self,
        t: &Rope,
        o: usize,
        _: lsp::CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<lsp::CompletionResponse>> {
        if config::supported(&self.path) {
            let items = config::completions(&self.path, t, o, &self.index.borrow());
            return Task::ready(Ok(lsp::CompletionResponse::Array(items)));
        }
        let items = completion::suggestions(&self.path, t, o, &self.index.borrow());
        Task::ready(Ok(lsp::CompletionResponse::Array(items)))
    }
}
impl HoverProvider for Provider {
    fn hover(
        &self,
        _: &Rope,
        o: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<lsp::Hover>>> {
        // GPUI calls us during an editor update. Read its live diagnostics
        // after that borrow ends, so edits also clear the hover suppression.
        let editor = self.editor.clone();
        let index = self.index.clone();
        let path = self.path.clone();
        cx.spawn(async move |cx| {
            editor.read_with(cx, |ed, _| {
                hover_at(&index.borrow(), &path, ed.text(), o, ed.diagnostics())
            })
        })
    }
}
fn hover_at(
    index: &Index,
    path: &str,
    text: &Rope,
    offset: usize,
    diagnostics: Option<&DiagnosticSet>,
) -> Option<lsp::Hover> {
    // The editor has its own diagnostic popover. Returning a second hover
    // here can also surface an unrelated same-named symbol from the stdlib.
    if offset > text.len() || diagnostics.and_then(|set| set.for_offset(offset)).is_some() {
        return None;
    }
    if config::supported(path) {
        return config::hover(path, text, offset);
    }
    let s = index.lookup(
        path,
        &word(text, offset, false),
        text.offset_to_position(offset).line as usize + 1,
    )?;
    Some(lsp::Hover {
        contents: lsp::HoverContents::Markup(lsp::MarkupContent {
            kind: lsp::MarkupKind::PlainText,
            value: format!("{}\n{}\n{}:{}", s.detail, s.docs, s.at.path, s.at.line),
        }),
        range: None,
    })
}
impl LineDecorationProvider for Provider {
    fn has_gutter_icons(&self) -> bool {
        true
    }
    fn line_decorations(&self, r: Range<usize>, _: &App) -> Vec<LineDecoration> {
        self.index
            .borrow()
            .marks
            .get(&self.path)
            .map(|m| m.range(r).map(|(_, d)| d.clone()).collect())
            .unwrap_or_default()
    }
}
pub fn editor(
    path: &str,
    text: &str,
    index: &Shared,
    w: &mut Window,
    cx: &mut Context<EditorState>,
) -> EditorState {
    let lang = if asm(path) || path == "<assembly>" {
        "emberasm"
    } else if path
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("ts"))
    {
        "typescript"
    } else if path.ends_with(".toml") || path.ends_with(".lock") {
        "toml"
    } else if ember(path) {
        "ember"
    } else {
        "plaintext"
    };
    let mut ed = EditorState::new(w, cx)
        .language(lang)
        .line_number(true)
        .soft_wrap(false)
        .default_value(text.to_owned());
    ed.set_highlighter_factory(Rc::new(syntax::highlighter), cx);
    let provider = Rc::new(Provider {
        path: path.into(),
        index: index.clone(),
        editor: cx.weak_entity(),
    });
    // A check can finish while a doc is already open. GPUI caches that hover
    // until the pointer leaves the word, so dismiss it when an error arrives.
    cx.observe_self(|ed, cx| {
        if let Some(hover) = ed.hover_popover()
            && ed
                .diagnostics()
                .and_then(|set| set.for_offset(hover.symbol_range.start))
                .is_some()
        {
            ed.dismiss_hover_popover(cx);
        }
    })
    .detach();
    ed.lsp_mut().hover_provider = Some(provider.clone());
    ed.lsp_mut().completion_provider = Some(provider.clone());
    ed.create_line_decorations_collection(provider, cx);
    ed
}
pub fn position(loc: &Location) -> Position {
    Position::new(
        loc.line.saturating_sub(1) as u32,
        loc.col.saturating_sub(1) as u32,
    )
}
fn diagnostic_range(text: &Rope, loc: &Location) -> lsp::Range {
    let start = position(loc);
    let offset = text.position_to_offset(&start);
    // word_range also finds the word immediately before punctuation. Don't
    // let an error on a separator or delimiter claim the preceding symbol.
    if let Some(range) = text.word_range(offset).filter(|r| r.contains(&offset)) {
        return lsp::Range::new(
            text.offset_to_position(range.start),
            text.offset_to_position(range.end),
        );
    }
    lsp::Range::new(
        start,
        Position::new(start.line, start.character.saturating_add(1)),
    )
}
pub fn diagnostics(ed: &mut EditorState, path: &str, output: &Output) {
    let text = ed.text().clone();
    if let Some(set) = ed.diagnostics_mut() {
        set.reset(&text);
        for (loc, msg) in &output.diagnostics {
            if loc.path == path {
                set.push(lsp::Diagnostic {
                    range: diagnostic_range(&text, loc),
                    message: msg.clone(),
                    severity: Some(lsp::DiagnosticSeverity::ERROR),
                    ..Default::default()
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_outline_tracks_declarations_and_label_positions() {
        let mut index = Index::default();
        index.add(
            "a.mbr",
            "struct Vec<T> {}\nfn Vec<T>.last(self) { let x = 42 }\nstatic value = 0\nfn broken(",
        );
        index.add("b.asm", "  start:\n    mov a, 5\n next:");
        let rows = index
            .outline("a.mbr")
            .map(|s| (s.name.as_str(), s.at.line, s.at.col))
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                ("Vec", 1, 8),
                ("last", 2, 11),
                ("value", 3, 8),
                ("broken", 4, 4)
            ]
        );
        assert!(index.lookup("a.mbr", "x", 2).is_some());
        let label = index.outline("b.asm").nth(1).unwrap();
        assert_eq!(label.kind, SymbolKind::Label);
        assert_eq!(position(&label.at), Position::new(2, 1));
        index.add("a.mbr", "// empty");
        index.remove("b.asm");
        assert_eq!(index.outline("a.mbr").len(), 0);
        assert_eq!(index.outline("b.asm").len(), 0);
    }
    #[test]
    fn inline_docs_and_qualified_lookup_survive_an_incomplete_edit() {
        let mut index = Index::default();
        index.add("main.mbr", "fn alloc() {}\nfn broken(");
        index.add(
            "std://mem/mod.mbr",
            "/// Allocate bytes.\n// Keep next name stable.\nfn alloc(n: Uint) = n",
        );
        let s = index.lookup("main.mbr", "std::mem::alloc", 2).unwrap();
        assert_eq!(s.docs, "Allocate bytes.");
        assert_eq!(s.at.line, 3);
        assert_eq!(
            index.lookup("main.mbr", "alloc", 2).unwrap().at.path,
            "main.mbr"
        );
    }
    #[test]
    fn qualified_names_use_byte_offsets() {
        let text = Rope::from("λ\nstd::mem::alloc(4)");
        assert_eq!(
            word(&text, "λ\nstd::mem::al".len(), false),
            "std::mem::alloc"
        );
        assert_eq!(word(&text, "λ\nstd::mem::".len(), true), "std::mem::");
    }
    #[test]
    fn unknown_type_diagnostic_owns_its_identifier_but_not_nearby_hovers() {
        let mut index = Index::default();
        index.add(
            "std://option.mbr",
            "/// Optional value.\nenum Option<T> { Some(T), None }",
        );
        index.add("main.mbr", "fn nearby() {}");
        let src = "λ Option::Some(1) nearby()";
        let text = Rope::from(src);
        let mut set = DiagnosticSet::new(&text);
        let at = Location {
            path: "main.mbr".into(),
            line: 1,
            col: 3,
        };
        let start = src.find("Option").unwrap();
        let hover = |o, set: &DiagnosticSet| hover_at(&index, &at.path, &text, o, Some(set));
        assert!(hover(start, &set).is_some());
        set.push(lsp::Diagnostic {
            range: diagnostic_range(&text, &at),
            message: "Unknown module or type Option".into(),
            severity: Some(lsp::DiagnosticSeverity::ERROR),
            ..Default::default()
        });
        assert_eq!(
            set.iter().next().unwrap().range,
            start..start + "Option".len()
        );
        for offset in start..start + "Option".len() {
            assert!(set.for_offset(offset).is_some());
            assert!(hover(offset, &set).is_none());
        }
        assert!(hover(src.find("nearby").unwrap(), &set).is_some());
        set.reset(&text);
        assert!(hover(start, &set).is_some());
    }
}
