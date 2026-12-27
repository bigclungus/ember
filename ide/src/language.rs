//! Editor services operate on unsaved buffers, even when the entry doesn't build.
use crate::{
    engine::{Location, Output},
    project::{asm, ember},
};
use anyhow::Result;
use gpui::{App, Context, HighlightStyle, SharedString, Task, Window, rgb};
use gpui_component::input::*;
use lsp_types as lsp;
use regex::Regex;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
    sync::LazyLock,
};

#[derive(Default)]
struct Syntax {
    asm: bool,
    text: Rope,
}
static PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(ember_compiler::TOKEN_PATTERN).unwrap());
static ASM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#";[^\n]*|@\w+:\w+|%?\w+:?|"[^"\n]*"?"#).unwrap());
fn color(t: &str, assembly: bool) -> Option<u32> {
    Some(if t.starts_with("//") || assembly && t.starts_with(';') {
        0x8197a6
    } else if t.starts_with(['"', '\'']) {
        0xa3d9a5
    } else if t.starts_with('@') || t.starts_with("!@") {
        0xe6b875
    } else if t.as_bytes()[0].is_ascii_digit() {
        0xf6b886
    } else if assembly && ember_asm::reg(t).is_ok() {
        0x86c7ff
    } else if assembly && ember_asm::code(t).is_some()
        || !assembly && ember_compiler::KEYWORDS.split_whitespace().any(|k| k == t)
    {
        0xe29fd9
    } else if t.ends_with(':') || t.as_bytes()[0].is_ascii_uppercase() {
        0x6cdbcd
    } else {
        return None;
    })
}
impl InputHighlighter for Syntax {
    fn language(&self) -> SharedString {
        if self.asm { "emberasm" } else { "ember" }.into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.text = text.clone();
    }
    fn styles(
        &self,
        r: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        if r.end > self.text.len() {
            return vec![(r.clone(), HighlightStyle::default())];
        }
        let mut spans = vec![];
        let s = self.text.slice(r.clone()).to_string();
        let mut at = r.start;
        for m in (if self.asm { &ASM } else { &PATTERN }).find_iter(&s) {
            if let Some(c) = color(m.as_str(), self.asm) {
                let start = r.start + m.start();
                if at < start {
                    spans.push((at..start, HighlightStyle::default()));
                }
                at = r.start + m.end();
                spans.push((
                    start..at,
                    HighlightStyle {
                        color: Some(rgb(c).into()),
                        ..Default::default()
                    },
                ));
            }
        }
        if at < r.end {
            spans.push((at..r.end, HighlightStyle::default()));
        }
        spans
    }
    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        if self.asm {
            return vec![];
        }
        let (mut out, mut stack) = (vec![], vec![]);
        for (i, line) in text.to_string().lines().enumerate() {
            for m in PATTERN.find_iter(line) {
                match m.as_str() {
                    "{" => stack.push(i),
                    "}" => {
                        if let Some(from) = stack.pop() {
                            if i > from {
                                out.push(FoldRange::new(from, i))
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out.sort_by_key(|r| r.start_line);
        out
    }
}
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
    // Source-order row indices let the virtual list skip locals without
    // scanning the file or copying symbol names on every frame.
    outline: Vec<usize>,
}
#[derive(Default)]
pub struct Index {
    symbols: BTreeMap<String, FileSymbols>,
    pub marks: BTreeMap<String, BTreeMap<usize, LineDecoration>>,
}
pub type Shared = Rc<RefCell<Index>>;
impl Index {
    pub fn remove(&mut self, path: &str) {
        self.symbols.remove(path);
    }
    pub fn add(&mut self, path: &str, src: &str) {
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
            let mut stem = path
                .replace("std://", "std/")
                .rsplit_once('.')
                .map(|(p, _)| p.to_owned())
                .unwrap_or_default();
            for end in ["/lib", "/mod", "/main"] {
                if stem.ends_with(end) {
                    stem.truncate(stem.len() - end.len());
                }
            }
            let mut scopes = vec![stem.replace('/', "::")];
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
                if name.kind != "identifier" {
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
        self.symbols
            .insert(path.into(), FileSymbols { items, outline });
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
    pub fn lookup(&self, path: &str, query: &str, line: usize) -> Option<&Symbol> {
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
}
impl CompletionProvider for Provider {
    fn is_completion_trigger(&self, _: usize, s: &str, _: &mut App) -> bool {
        s.len() == 1
            && s.chars()
                .any(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
    }
    fn completions(
        &self,
        t: &Rope,
        o: usize,
        _: lsp::CompletionContext,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<lsp::CompletionResponse>> {
        let query = word(t, o, true);
        let prefix = query.rsplit("::").next().unwrap_or("").to_ascii_lowercase();
        let mut items = vec![];
        let mut seen = BTreeSet::new();
        let mut add = |label: &str, detail: &str, docs: &str, insert: Option<&str>| {
            if items.len() < 150
                && !label.is_empty()
                && label.to_ascii_lowercase().starts_with(&prefix)
                && seen.insert(label.to_owned())
            {
                items.push(lsp::CompletionItem {
                    label: label.into(),
                    detail: Some(detail.into()),
                    documentation: Some(lsp::Documentation::String(docs.into())),
                    insert_text: insert.map(Into::into),
                    ..Default::default()
                });
            }
        };
        for s in self.index.borrow().all() {
            if !query.contains("::") || s.qualified.starts_with(&query) {
                add(&s.name, &s.detail, &s.docs, None);
            }
        }
        if asm(&self.path) {
            for op in ember_asm::OPS.iter().chain(&ember_asm::REGS) {
                add(&op.to_ascii_lowercase(), "EmberASM", "", None);
            }
        } else if self.path.ends_with(".ts") {
            for x in "definePeripheral rw32 ro32 wo32 w1c32 clock ramPort irqLine settings initial risingEdge render registers comb canvas".split_whitespace(){add(x,"Peripheral SDK","",None);}
        } else {
            for kw in ember_compiler::KEYWORDS.split_whitespace() {
                add(kw, "Ember", "", None);
            }
            for (key, body) in [
                ("fn main", "fn main() {\n    \n}"),
                ("for loop", "let i = 0\nwhile i < 10 {\n    i = i + 1\n}"),
                ("test function", "@test\nfn check() {\n    assert(true)\n}"),
            ] {
                add(key, "Snippet", body, Some(body));
            }
        }
        Task::ready(Ok(lsp::CompletionResponse::Array(items)))
    }
}
impl HoverProvider for Provider {
    fn hover(
        &self,
        t: &Rope,
        o: usize,
        _: &mut Window,
        _: &mut App,
    ) -> Task<Result<Option<lsp::Hover>>> {
        let index = self.index.borrow();
        let s = index.lookup(
            &self.path,
            &word(t, o, false),
            t.offset_to_position(o).line as usize + 1,
        );
        Task::ready(Ok(s.map(|s| lsp::Hover {
            contents: lsp::HoverContents::Markup(lsp::MarkupContent {
                kind: lsp::MarkupKind::PlainText,
                value: format!("{}\n{}\n{}:{}", s.detail, s.docs, s.at.path, s.at.line),
            }),
            range: None,
        })))
    }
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
    } else if path.ends_with(".ts") {
        "typescript"
    } else if path.ends_with(".toml") || path.ends_with(".lock") {
        "toml"
    } else {
        "ember"
    };
    let mut ed = EditorState::new(w, cx)
        .language(lang)
        .line_number(true)
        .soft_wrap(false)
        .default_value(text.to_owned());
    if lang.starts_with("ember") {
        ed.set_highlighter_factory(
            Rc::new(|lang| {
                Some(Box::new(Syntax {
                    asm: lang == "emberasm",
                    ..Default::default()
                }))
            }),
            cx,
        );
    }
    let provider = Rc::new(Provider {
        path: path.into(),
        index: index.clone(),
    });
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
pub fn diagnostics(ed: &mut EditorState, path: &str, output: &Output) {
    let text = ed.text().clone();
    if let Some(set) = ed.diagnostics_mut() {
        set.reset(&text);
        for (loc, msg) in &output.diagnostics {
            if loc.path == path {
                let start = position(loc);
                set.push(lsp::Diagnostic {
                    range: lsp::Range::new(start, Position::new(start.line, start.character + 1)),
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
}
