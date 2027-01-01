//! One source buffer per tab. Document offsets are UTF-8 bytes, Cocoa ranges
//! are UTF-16 units, and the workbench displays one-based line numbers.
use crate::{Palette, theme};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Point, ScrollEvent, ShapedLine, TextRun,
    UTF16Selection, Window, canvas, div, fill, font, point, prelude::*, px, size,
};
use gpui_component::{
    ActiveTheme, Sizable,
    input::{self, Input, InputEvent, InputState},
};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use tree_sitter::{InputEdit, Node, Parser, Tree};

#[path = "editor/format.rs"]
mod format;
#[path = "editor/hover.rs"]
mod hover;
#[path = "editor/pairs.rs"]
mod pairs;
#[path = "editor/symbols.rs"]
mod symbols;
use symbols::Project;
pub use symbols::Symbols;

pub enum EditorEvent {
    Definition(usize, usize, usize),
    Changed,
    History(bool),
    ToggleBreakpoint(usize),
    CursorMoved,
}
impl EventEmitter<EditorEvent> for Editor {}

// The GPUI root also binds Tab to keyboard focus traversal. Bind the source
// editor context explicitly so indentation and accepting a suggestion win.
struct EditorKeys;
impl gpui::Global for EditorKeys {}

gpui::actions!(source_editor, [Complete, CancelSuggestion]);

fn install_keys(cx: &mut App) {
    if cx.has_global::<EditorKeys>() {
        return;
    }
    cx.set_global(EditorKeys);
    let editor = Some("SourceEditor");
    cx.bind_keys([
        gpui::KeyBinding::new("tab", input::IndentInline, editor),
        gpui::KeyBinding::new("shift-tab", input::OutdentInline, editor),
        gpui::KeyBinding::new("ctrl-space", Complete, editor),
        gpui::KeyBinding::new("escape", CancelSuggestion, editor),
    ]);
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Caret {
    anchor: usize,
    head: usize,
}
impl Caret {
    fn at(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }
    fn range(self) -> Range<usize> {
        self.head.min(self.anchor)..self.head.max(self.anchor)
    }
}

struct Edit {
    at: usize,
    removed: String,
    inserted: String,
    before: Caret,
    after: Caret,
    time: Instant,
    typing: bool,
}

struct Buffer {
    text: String,
    starts: Vec<usize>,
    max_cols: usize,
    caret: Caret,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    parser: Parser,
    tree: Option<Tree>,
    symbols: Symbols,
}

fn from_utf16(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return i;
        }
    }
    s.len()
}

fn sv_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

// Memory images and incomplete HDL can be very large or ambiguous. Bound
// synchronous parsing latency, leaving the buffer editable if parsing expires.
fn parse(parser: &mut Parser, text: &str, old: Option<&Tree>) -> Option<Tree> {
    let deadline = Instant::now() + Duration::from_millis(45);
    let mut timed_out = |_: &tree_sitter::ParseState| {
        if Instant::now() > deadline {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    };
    let options = tree_sitter::ParseOptions::new().progress_callback(&mut timed_out);
    let tree = parser.parse_with_options(
        &mut |i, _| text.as_bytes().get(i..).unwrap_or_default(),
        old,
        Some(options),
    );
    if tree.is_none() {
        parser.reset();
    }
    tree
}

impl Buffer {
    fn new(text: String) -> Self {
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_systemverilog::LANGUAGE.into())
            .expect("SystemVerilog grammar ABI");
        let tree = parse(&mut parser, &text, None);
        let symbols = Symbols::index(&text, tree.as_ref());
        let mut this = Self {
            text,
            symbols,
            parser,
            tree,
            starts: vec![],
            max_cols: 0,
            caret: Caret::default(),
            undo: vec![],
            redo: vec![],
        };
        this.index();
        this
    }
    fn index(&mut self) {
        self.starts.clear();
        self.starts.push(0);
        self.starts
            .extend(self.text.match_indices('\n').map(|(i, _)| i + 1));
        self.max_cols = self
            .text
            .split('\n')
            .map(|l| l.len() + l.matches('\t').count())
            .max()
            .unwrap_or(0);
    }
    fn range(&self, row: usize) -> Range<usize> {
        let start = self.starts[row];
        let mut end = self.starts.get(row + 1).map_or(self.text.len(), |v| v - 1);
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        start..end
    }
    fn row(&self, offset: usize) -> usize {
        self.starts.partition_point(|&x| x <= offset) - 1
    }
    fn coords(&self, offset: usize) -> tree_sitter::Point {
        let row = self.row(offset);
        tree_sitter::Point::new(row, offset - self.starts[row])
    }
    fn utf16(&self, r: Range<usize>) -> Range<usize> {
        let start = self.text[..r.start].encode_utf16().count();
        start..start + self.text[r].encode_utf16().count()
    }
    fn bytes(&self, r: Range<usize>) -> Range<usize> {
        from_utf16(&self.text, r.start)..from_utf16(&self.text, r.end)
    }
    fn smart_start(&self, pos: usize) -> usize {
        let r = self.range(self.row(pos));
        let text = &self.text[r.clone()];
        let indent = r.end - text.trim_start_matches([' ', '\t']).len();
        if pos == indent || indent == r.end {
            r.start
        } else {
            indent
        }
    }
    fn adjacent(&self, pos: usize, right: bool, word: bool) -> usize {
        if right {
            let mut chars = self.text[pos..].chars().peekable();
            let mut index = pos;
            if word {
                while chars.peek().is_some_and(|c| !sv_word(*c)) {
                    index += chars.next().unwrap().len_utf8();
                }
                while chars.peek().is_some_and(|c| sv_word(*c)) {
                    index += chars.next().unwrap().len_utf8();
                }
            } else if self.text[pos..].starts_with("\r\n") {
                return pos + 2;
            } else if let Some(c) = chars.next() {
                index += c.len_utf8();
            }
            index
        } else {
            let mut chars = self.text[..pos].chars().rev().peekable();
            let mut index = pos;
            if word {
                for matches in [false, true] {
                    while chars.peek().is_some_and(|c| sv_word(*c) == matches) {
                        index -= chars.next().unwrap().len_utf8();
                    }
                }
            } else if self.text[..pos].ends_with("\r\n") {
                index -= 2;
            } else if let Some(c) = chars.next() {
                index -= c.len_utf8();
            }
            index
        }
    }

    // Reuse the parse tree across edits. Large pasted regions are a single
    // undo step, even if they include hundreds of individual assignments.
    fn splice(&mut self, range: Range<usize>, value: &str, caret: Caret) {
        let start_position = self.coords(range.start);
        let old_end_position = self.coords(range.end);
        let new_end_byte = range.start + value.len();
        self.text.replace_range(range.clone(), value);
        self.index();
        let new_end_position = self.coords(new_end_byte);
        if let Some(tree) = self.tree.as_mut() {
            tree.edit(&InputEdit {
                start_byte: range.start,
                old_end_byte: range.end,
                new_end_byte,
                start_position,
                old_end_position,
                new_end_position,
            });
        }
        self.tree = parse(&mut self.parser, &self.text, self.tree.as_ref());
        self.symbols = Symbols::index(&self.text, self.tree.as_ref());
        self.caret = caret;
    }
    fn edit(&mut self, r: Range<usize>, value: &str, after: Caret) {
        let e = Edit {
            at: r.start,
            removed: self.text[r.clone()].to_owned(),
            inserted: value.to_owned(),
            before: self.caret,
            after,
            time: Instant::now(),
            typing: value.chars().count() == 1 && !value.contains('\n'),
        };
        self.splice(r, value, after);
        self.redo.clear();
        if let Some(last) = self.undo.last_mut()
            && e.removed.is_empty()
            && last.typing
            && e.typing
            && e.at == last.at + last.inserted.len()
            && e.before == last.after
            && e.time.duration_since(last.time) < Duration::from_millis(650)
        {
            last.inserted.push_str(value);
            last.after = e.after;
            last.time = e.time;
        } else {
            self.undo.push(e);
        }
    }
    fn history(&mut self, redo: bool) -> bool {
        if redo {
            let Some(e) = self.redo.pop() else {
                return false;
            };
            self.splice(e.at..e.at + e.removed.len(), &e.inserted, e.after);
            self.undo.push(e);
        } else {
            let Some(e) = self.undo.pop() else {
                return false;
            };
            self.splice(e.at..e.at + e.inserted.len(), &e.removed, e.before);
            self.redo.push(e);
        }
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Comment,
    Keyword,
    Number,
    Name,
    String,
    Signal,
}
impl Token {
    fn color(self, p: Palette) -> Hsla {
        match self {
            Self::Comment => p.green,
            Self::Keyword => p.violet,
            Self::Number => p.amber,
            Self::Name => p.accent,
            Self::String => p.bus,
            Self::Signal => p.accent,
        }
    }
}

/// Anonymous alphabetic leaves in this grammar are reserved words.
fn classify(node: Node) -> Option<Token> {
    match node.kind() {
        "one_line_comment" | "block_comment" => Some(Token::Comment),
        "string_literal" | "quoted_string" | "system_lib_string" => Some(Token::String),
        "system_tf_identifier" | "text_macro_usage" => Some(Token::Name),
        "integer_vector_type"
        | "integer_atom_type"
        | "net_type"
        | "always_keyword"
        | "edge_identifier"
        | "module_keyword" => Some(Token::Keyword),
        "unbased_unsized_literal" | "time_literal" => Some(Token::Number),
        k if k.ends_with("_number") => Some(Token::Number),
        "simple_identifier"
            if node.parent().is_some_and(|n| {
                matches!(
                    n.kind(),
                    "module_nonansi_header"
                        | "module_ansi_header"
                        | "module_instantiation"
                        | "function_body_declaration"
                        | "task_body_declaration"
                        | "package_declaration"
                )
            }) =>
        {
            Some(Token::Name)
        }
        k if !node.is_named() && k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '`') => {
            Some(Token::Keyword)
        }
        _ => None,
    }
}

/// Traverse visible subtrees without recursing on deeply nested expressions.
fn syntax(
    root: Node,
    visible: &Range<usize>,
    out: &mut Vec<(Range<usize>, Token)>,
    signal: Option<(&str, &str)>,
) {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.start_byte() >= visible.end {
            return;
        }
        if node.end_byte() > visible.start && !node.is_missing() {
            if node.kind() == "simple_identifier"
                && signal.is_some_and(|(text, name)| text.get(node.byte_range()) == Some(name))
            {
                out.push((node.byte_range(), Token::Signal));
            } else if let Some(token) = classify(node) {
                out.push((node.byte_range(), token))
            } else if cursor.goto_first_child() {
                continue;
            }
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

const KEYWORDS: &str = "always_ff always_comb always_latch always assign begin end endmodule module
    wire reg logic input output inout if else case endcase default unique priority posedge negedge
    localparam parameter typedef enum struct packed union signed unsigned bit byte integer int
    fork join join_any join_none wait disable break continue const string ref
    initial generate endgenerate genvar for foreach while forever repeat return function endfunction
    task endtask assert property endproperty assume cover import package endpackage interface
    endinterface modport class endclass automatic static time timeunit timeprecision
    $clog2 $bits $display $finish $fatal $error $warning $readmemh $readmemb $dumpfile $dumpvars
    $signed $unsigned $time $monitor";

struct Completion {
    replace: Range<usize>,
    choices: Vec<(String, bool)>,
    selected: usize,
    bounds: Bounds<Pixels>,
}

impl Completion {
    const ROW: Pixels = px(23.);
    const COUNT: usize = 6;
    fn first(&self) -> usize {
        (self.selected + 1).saturating_sub(Self::COUNT)
    }
    fn new(buf: &Buffer, project: &Project, auto: bool) -> Option<Self> {
        let pos = buf.caret.head;
        let Range { start, end } = symbols::word(&buf.text, pos);
        let prefix = &buf.text[start..pos];
        if !buf.caret.range().is_empty()
            || buf.in_literal(start)
            || prefix.starts_with(|c: char| c.is_ascii_digit())
            || buf.text[..start].ends_with('\'')
        {
            return None;
        }
        let member = buf.text[..start].ends_with('.') || buf.text[..start].ends_with("::");
        if auto
            && (pos < end
                || (prefix.is_empty() && !member)
                || KEYWORDS.split_whitespace().any(|k| k == prefix)
                || buf.symbols.local(prefix, start).is_some())
        {
            return None;
        }
        let mut choices = buf.suggestions(start, prefix, project);
        if auto && prefix.len() == 1 && !member && prefix != "$" {
            choices.retain(|(_, keyword)| !keyword);
        }
        if choices.is_empty() {
            return None;
        }
        Some(Self {
            replace: start..end,
            choices,
            selected: 0,
            bounds: Bounds::default(),
        })
    }
}

// A hard tab is displayed as two spaces. Preserve each byte on disk and
// translate the local byte offsets used for shaping, hit testing and IME.
struct DisplayLine {
    shaped: ShapedLine,
    tabs: Vec<usize>,
}
impl std::ops::Deref for DisplayLine {
    type Target = ShapedLine;
    fn deref(&self) -> &Self::Target {
        &self.shaped
    }
}
impl DisplayLine {
    fn x_for_index(&self, i: usize) -> Pixels {
        self.shaped
            .x_for_index(i + self.tabs.partition_point(|t| *t < i))
    }
    fn closest_index_for_x(&self, x: Pixels) -> usize {
        let mut i = self.shaped.closest_index_for_x(x);
        for &tab in &self.tabs {
            if i <= tab {
                break;
            }
            i -= 1;
        }
        i
    }
}

pub struct Editor {
    buf: Buffer,
    peers: Vec<(String, usize)>,
    project: Project,
    focus: FocusHandle,
    query: Entity<InputState>,
    find_open: bool,
    hits: Vec<Range<usize>>,
    marked: Option<Range<usize>>,
    debug: Option<usize>,
    signal: Option<String>,
    breaks: Vec<usize>,
    hint: Option<String>,
    diagnostics: Vec<(usize, String)>,
    preferred_col: Option<usize>,
    completion: Option<Completion>,
    bounds: Bounds<Pixels>,
    scroll: Point<Pixels>,
    visible: Vec<(usize, DisplayLine)>,
    reveal: Option<usize>,
    dragging: bool,
    scroll_drag: Option<(Pixels, Pixels)>,
    caret_visible: bool,
    last_motion: Instant,
    blink: Option<gpui::Task<()>>,
    hover: Option<usize>,
    tip: Option<hover::Hover>,
    tip_task: Option<gpui::Task<()>>,
    font_size: f32,
}
impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        install_keys(cx);
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find in file")
                .validate(|s, _| !s.contains(['\n', '\r']))
        });
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(cx);
                this.match_next(false, true, cx);
            }
        })
        .detach();
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |this, _, cx| {
            this.caret_visible = true;
            this.last_motion = Instant::now();
            this.blink = Some(cx.spawn(async move |view, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(520))
                        .await;
                    if view
                        .update(cx, |editor, cx| {
                            if editor.buf.caret.range().is_empty()
                                && editor.last_motion.elapsed() >= Duration::from_millis(500)
                            {
                                editor.caret_visible = !editor.caret_visible;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        })
        .detach();
        cx.on_blur(&focus, window, |this, _, cx| {
            this.blink = None;
            this.clear_tip();
            this.completion = None;
            cx.notify();
        })
        .detach();
        Self {
            buf: Buffer::new(text),
            peers: vec![],
            project: Vec::new(),
            focus,
            completion: None,
            query,
            find_open: false,
            hits: vec![],
            marked: None,
            debug: None,
            signal: None,
            breaks: vec![],
            hint: None,
            diagnostics: vec![],
            preferred_col: None,
            bounds: Bounds::default(),
            scroll: Point::default(),
            visible: vec![],
            reveal: None,
            dragging: false,
            scroll_drag: None,
            blink: None,
            caret_visible: true,
            last_motion: Instant::now(),
            hover: None,
            tip: None,
            tip_task: None,
            font_size: 14.,
        }
    }
    pub fn symbols(&self) -> Symbols {
        self.buf.symbols.clone()
    }
    pub fn set_project_symbols(&mut self, docs: Project, cx: &mut Context<Self>) {
        self.project = docs;
        cx.notify();
    }
    pub fn goto_position(
        &mut self,
        line: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = self
            .buf
            .range(line.saturating_sub(1).min(self.buf.starts.len() - 1));
        let offset = self.buf.text[r.clone()]
            .char_indices()
            .nth(col.saturating_sub(1))
            .map_or(r.end, |(i, _)| r.start + i);
        self.set_pos(offset, false, cx);
        self.focus(window, cx);
    }
    pub fn go_to_definition(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.jump(self.buf.caret.head, cx);
    }
    fn jump(&self, offset: usize, cx: &mut Context<Self>) -> bool {
        if let Some(d) = self.buf.definition(offset, &self.project) {
            let (i, line, col) = d.target();
            cx.emit(EditorEvent::Definition(i, line, col));
            true
        } else {
            false
        }
    }
    pub fn line_text(&self, line: usize) -> &str {
        match line.checked_sub(1).filter(|&i| i < self.buf.starts.len()) {
            Some(i) => &self.buf.text[self.buf.range(i)],
            None => "",
        }
    }
    pub fn text(&self, _: &App) -> String {
        self.buf.text.clone()
    }
    pub(super) fn source(&self) -> &str {
        &self.buf.text
    }
    pub(super) fn cursor_utf16(&self) -> usize {
        self.buf.text[..self.buf.caret.head].encode_utf16().count()
    }
    pub(super) fn goto_utf16(
        &mut self,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_pos(from_utf16(&self.buf.text, offset), false, cx);
        self.focus(window, cx);
    }
    pub(super) fn set_peers(&mut self, mut marks: Vec<(String, usize)>, cx: &mut Context<Self>) {
        for (name, pos) in &mut marks {
            *name = name
                .chars()
                .filter(|ch| !ch.is_control())
                .take(32)
                .collect();
            *pos = from_utf16(&self.buf.text, *pos);
        }
        if self.peers != marks {
            self.peers = marks;
            cx.notify();
        }
    }

    // Apply the changed span to the existing parser and preserve both ends
    // of a selection, including reverse selections. The host owns shared undo.
    // A peer edit must never enqueue a fresh local edit or reveal the caret.
    pub(super) fn apply_remote(&mut self, next: &str, cx: &mut Context<Self>) {
        let old = &self.buf.text;
        let (start, end, suffix) = crate::selection::changed_span(old, next);
        let caret = self.buf.caret;
        let mapped = crate::selection::map_selection(old, next, caret.anchor..caret.head);
        self.buf.splice(
            start..end,
            &next[start..next.len() - suffix],
            Caret {
                anchor: mapped.start,
                head: mapped.end,
            },
        );
        // Absolute offsets in the private undo stack refer to the pre-merge
        // document. Yrs tracks and undoes the local user's changes instead.
        self.buf.undo.clear();
        self.buf.redo.clear();
        self.marked = None;
        self.completion = None;
        self.preferred_col = None;
        self.hover = None;
        self.clear_tip();
        self.visible.clear();
        self.search(cx);
        cx.notify();
    }
    pub fn position(&self, _: &App) -> (usize, usize) {
        let offset = self.buf.caret.head;
        let row = self.buf.row(offset);
        (
            row + 1,
            self.buf.text[self.buf.starts[row]..offset].chars().count() + 1,
        )
    }
    pub fn goto(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = line.saturating_sub(1).min(self.buf.starts.len() - 1);
        self.set_pos(self.buf.starts[row], false, cx);
        self.focus(window, cx);
    }
    pub fn set_debug(
        &mut self,
        line: Option<usize>,
        breakpoints: Vec<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.debug != line || self.breaks != breakpoints {
            if self.debug != line
                && let Some(l) = line
            {
                self.reveal = Some(l.saturating_sub(1));
            }
            self.debug = line;
            self.breaks = breakpoints;
            cx.notify();
        }
    }
    pub fn set_hint(&mut self, hint: Option<String>, cx: &mut Context<Self>) {
        if self.hint != hint {
            self.hint = hint;
            cx.notify();
        }
    }
    pub fn set_signal(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let name = name.map(|s| s.split('[').next().unwrap_or("").to_owned());
        if self.signal != name {
            self.signal = name;
            cx.notify();
        }
    }
    pub fn set_diagnostics(&mut self, diagnostics: Vec<(usize, String)>, cx: &mut Context<Self>) {
        if self.diagnostics != diagnostics {
            self.diagnostics = diagnostics;
            cx.notify();
        }
    }
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.buf.caret.range();
        self.find_open = true;
        self.query.update(cx, |q, cx| {
            if !selected.is_empty()
                && selected.len() < 160
                && !self.buf.text[selected.clone()].contains('\n')
            {
                q.set_value(self.buf.text[selected].to_string(), window, cx);
            }
            q.focus(window, cx);
        });
        self.search(cx);
        cx.notify();
    }
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.hits.clear();
        self.focus(window, cx);
        cx.notify();
    }
    fn search(&mut self, cx: &mut Context<Self>) {
        self.hits.clear();
        if !self.find_open {
            return;
        }
        let q = self.query.read(cx).value();
        if !q.is_empty() {
            self.hits.extend(
                self.buf
                    .text
                    .match_indices(q.as_str())
                    .map(|(i, s)| i..i + s.len()),
            );
        }
        cx.notify();
    }
    fn match_next(&mut self, prev: bool, include: bool, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let selection = self.buf.caret.range();
        let i = if prev {
            let n = self.hits.partition_point(|r| r.start < selection.start);
            if n == 0 { self.hits.len() - 1 } else { n - 1 }
        } else {
            self.hits.partition_point(|r| {
                r.start < selection.start || (!include && r.start == selection.start)
            }) % self.hits.len()
        };
        self.buf.caret = Caret {
            anchor: self.hits[i].start,
            head: self.hits[i].end,
        };
        self.moved(cx);
    }
    fn moved(&mut self, cx: &mut Context<Self>) {
        self.clear_tip();
        self.last_motion = Instant::now();
        self.caret_visible = true;
        self.completion = None;
        self.preferred_col = None;
        self.reveal = Some(self.buf.row(self.buf.caret.head));
        cx.emit(EditorEvent::CursorMoved);
        cx.notify()
    }
    fn set_pos(&mut self, pos: usize, select: bool, cx: &mut Context<Self>) {
        if !select {
            self.buf.caret.anchor = pos;
        }
        self.buf.caret.head = pos;
        self.marked = None;
        self.moved(cx);
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        self.visible.clear();
        self.search(cx);
        self.moved(cx);

        cx.emit(EditorEvent::Changed);
    }
    pub(crate) fn replace(&mut self, r: Range<usize>, value: &str, cx: &mut Context<Self>) {
        if r.is_empty() && value.is_empty() {
            return;
        }
        self.buf
            .edit(r.clone(), value, Caret::at(r.start + value.len()));
        self.changed(cx);
    }
    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::History(redo));
    }
    pub(super) fn local_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.buf.history(redo) {
            self.changed(cx);
        }
    }
    fn copy(&mut self, cut: bool, cx: &mut Context<Self>) {
        let r = self.buf.caret.range();
        if !r.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.buf.text[r.clone()].to_string(),
            ));
            if cut {
                self.replace(r, "", cx)
            }
        }
    }
    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|x| x.text()) {
            self.replace(self.buf.caret.range(), &text, cx);
        }
    }
    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.buf.caret.anchor = 0;
        self.set_pos(self.buf.text.len(), true, cx);
    }
    fn change_lines(&mut self, comment: bool, unindent: bool, cx: &mut Context<Self>) {
        let r = self.buf.caret.range();
        let first = self.buf.row(r.start);
        let last = self.buf.row(if r.is_empty() { r.end } else { r.end - 1 });
        let block = self.buf.starts[first]..self.buf.range(last).end;
        let text = &self.buf.text[block.clone()];
        let uncomment = comment
            && text
                .split('\n')
                .filter(|s| !s.trim().is_empty())
                .all(|s| s.trim_start().starts_with("//"));
        let result = text
            .split('\n')
            .map(|s| {
                let t = s.trim_start_matches([' ', '\t']);
                if uncomment {
                    let t = t.strip_prefix("//").unwrap_or(t);
                    let t = t.strip_prefix(' ').unwrap_or(t);
                    format!(
                        "{}{t}",
                        &s[..s.len() - s.trim_start_matches([' ', '\t']).len()]
                    )
                } else if comment {
                    format!("{}// {t}", &s[..s.len() - t.len()])
                } else if unindent {
                    s.strip_prefix("  ")
                        .or_else(|| s.strip_prefix([' ', '\t']))
                        .unwrap_or(s)
                        .to_string()
                } else {
                    format!("  {s}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let after = if r.is_empty() {
            let pos = if result.len() >= block.len() {
                r.start + result.len() - block.len()
            } else {
                r.start
                    .saturating_sub(block.len() - result.len())
                    .max(block.start)
            };
            Caret::at(pos)
        } else {
            Caret {
                anchor: block.start,
                head: block.start + result.len(),
            }
        };
        self.buf.edit(block, &result, after);
        self.changed(cx);
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.completion.take() {
            self.replace(c.replace, &c.choices[c.selected].0, cx);
        }
    }
    fn indentation(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let r = self.buf.caret.range();
        if self.completion.is_some() && !reverse {
            self.accept(cx)
        } else if reverse || !r.is_empty() {
            self.change_lines(false, reverse, cx)
        } else {
            self.replace(r, "  ", cx)
        }
    }
    fn complete(&mut self, _: &Complete, _: &mut Window, cx: &mut Context<Self>) {
        self.clear_tip();
        self.completion = Completion::new(&self.buf, &self.project, false);
        self.reveal = Some(self.buf.row(self.buf.caret.head));
        cx.notify();
    }
    fn cancel(&mut self, _: &CancelSuggestion, w: &mut Window, cx: &mut Context<Self>) {
        if self.completion.take().is_some() {
            cx.notify()
        } else if self.find_open {
            self.close_find(w, cx)
        } else {
            cx.propagate()
        }
    }
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let cmd = mods.platform || (mods.control && !cfg!(target_os = "macos"));
        let select = mods.shift;
        let cur = self.buf.caret.head;
        let selected = self.buf.caret.range();
        let row = self.buf.row(cur);
        let line = self.buf.range(row);
        let next = matches!(key, "right" | "down" | "delete" | "pagedown");
        match key {
            "enter" if !cmd && self.completion.is_some() => self.accept(cx),
            "up" | "down" if !cmd && self.completion.is_some() => {
                let c = self.completion.as_mut().unwrap();
                let n = c.choices.len();
                c.selected = (c.selected + if next { 1 } else { n - 1 }) % n;
                cx.notify();
            }
            "a" if cmd => self.select_all(cx),
            "x" | "c" if cmd => self.copy(key == "x", cx),
            "v" if cmd => self.paste(cx),
            "z" if cmd => self.history(select, cx),
            "f" if cmd => self.find(window, cx),
            "g" if cmd && self.find_open => self.match_next(select, false, cx),
            "/" if cmd => self.change_lines(true, false, cx),
            "[" | "]" if cmd => self.change_lines(false, key == "[", cx),
            "a" if mods.control => self.set_pos(line.start, select, cx),
            "e" if mods.control => self.set_pos(line.end, select, cx),
            "home" | "end" => self.set_pos(
                if key == "home" { line.start } else { line.end },
                select,
                cx,
            ),
            "left" | "right" | "backspace" | "delete" => {
                let deleting = matches!(key, "backspace" | "delete");
                let to = if cmd {
                    if next {
                        line.end
                    } else if deleting {
                        line.start
                    } else {
                        self.buf.smart_start(cur)
                    }
                } else if !deleting && !select && !selected.is_empty() && !mods.alt {
                    if next { selected.end } else { selected.start }
                } else {
                    self.buf.adjacent(cur, next, mods.alt)
                };
                if deleting {
                    let r = if key == "backspace"
                        && !mods.alt
                        && !cmd
                        && selected.is_empty()
                        && let Some(r) = self.buf.smart_backspace(cur)
                    {
                        r
                    } else if selected.is_empty() {
                        cur.min(to)..cur.max(to)
                    } else {
                        selected
                    };
                    let suggesting = self.completion.is_some();
                    self.replace(r, "", cx);
                    if suggesting {
                        self.completion = Completion::new(&self.buf, &self.project, true);
                    }
                } else {
                    self.set_pos(to, select, cx);
                }
            }
            "up" | "down" if cmd => {
                self.set_pos(if next { self.buf.text.len() } else { 0 }, select, cx)
            }
            "up" | "down" | "pageup" | "pagedown" => {
                let lines = if key.starts_with("page") {
                    ((self.bounds.size.height / self.line_height()) as usize)
                        .saturating_sub(2)
                        .max(1)
                } else {
                    1
                };
                let to = if next {
                    (row + lines).min(self.buf.starts.len() - 1)
                } else {
                    row.saturating_sub(lines)
                };
                let dest = self.buf.range(to);
                let col = self
                    .preferred_col
                    .unwrap_or_else(|| self.buf.text[line.start..cur].chars().count());
                let offset = self.buf.text[dest.clone()]
                    .char_indices()
                    .nth(col)
                    .map_or(dest.end, |(i, _)| dest.start + i);
                self.set_pos(offset, select, cx);
                self.preferred_col = Some(col);
            }
            "enter" if !cmd => {
                self.buf.newline();
                self.changed(cx);
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }
    fn line_height(&self) -> Pixels {
        px(self.font_size + 7.)
    }
    fn gutter(&self) -> Pixels {
        px(36. + self.buf.starts.len().to_string().len().max(2) as f32 * 7.5)
    }
    fn row_at(&self, pos: Point<Pixels>) -> usize {
        (((pos.y - self.bounds.top() + self.scroll.y - px(7.)) / self.line_height()).floor()
            as usize)
            .min(self.buf.starts.len() - 1)
    }
    fn offset_at(&self, pos: Point<Pixels>) -> usize {
        let row = self.row_at(pos);
        let r = self.buf.range(row);
        let x = pos.x - self.bounds.left() - self.gutter() + self.scroll.x;
        self.visible
            .iter()
            .find(|(n, _)| *n == row)
            .map_or(r.start, |(_, line)| {
                let i = line.closest_index_for_x(x);
                r.start + self.buf.text[r].floor_char_boundary(i)
            })
    }
    fn vscroll(&self) -> Option<(Bounds<Pixels>, f32)> {
        let height = self.bounds.size.height;
        let content = self.line_height() * self.buf.starts.len() + px(14.);
        if height <= px(28.) || height >= content {
            return None;
        }
        let thumb = (height * (height / content)).max(px(24.));
        let scale = (height - thumb) / (content - height);
        Some((
            Bounds::new(
                point(
                    self.bounds.right() - px(7.),
                    self.bounds.top() + self.scroll.y * scale,
                ),
                size(px(5.), thumb),
            ),
            scale,
        ))
    }
    fn on_mouse(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_tip();
        if ev.position.x >= self.bounds.right() - px(10.)
            && let Some((thumb, scale)) = self.vscroll()
        {
            self.reveal = None;
            if ev.position.y < thumb.top() || ev.position.y > thumb.bottom() {
                self.scroll.y =
                    (ev.position.y - self.bounds.top() - thumb.size.height * 0.5) * (1. / scale);
            }
            self.scroll_drag = Some((ev.position.y, self.scroll.y));
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(c) = &mut self.completion {
            if c.bounds.contains(&ev.position) {
                let row = ((ev.position.y - c.bounds.top() - px(4.)) / Completion::ROW) as usize;
                c.selected = (c.first() + row).min(c.choices.len() - 1);
                self.accept(cx);
                cx.stop_propagation();
                return;
            }
            self.completion = None;
            cx.notify();
        }
        let row = self.row_at(ev.position);
        if ev.position.x < self.bounds.left() + self.gutter() - px(6.) {
            if ev.position.y
                <= self.bounds.top() + px(7.) + self.line_height() * self.buf.starts.len()
                    - self.scroll.y
            {
                cx.emit(EditorEvent::ToggleBreakpoint(row + 1))
            }
            cx.stop_propagation();
            return;
        }
        self.focus(window, cx);
        let offset = self.offset_at(ev.position);
        if ev.modifiers.platform || (ev.modifiers.control && !cfg!(target_os = "macos")) {
            self.set_pos(offset, false, cx);
            if self.jump(offset, cx) {
                cx.stop_propagation();
                return;
            }
        }
        self.dragging = true;
        if ev.click_count >= 3 {
            self.buf.caret.anchor = self.buf.starts[row];
            self.set_pos(
                self.buf
                    .starts
                    .get(row + 1)
                    .copied()
                    .unwrap_or(self.buf.text.len()),
                true,
                cx,
            );
        } else if ev.click_count == 2 {
            let text = &self.buf.text;
            let lo = text[..offset]
                .char_indices()
                .rev()
                .find(|(_, c)| !sv_word(*c))
                .map_or(0, |(i, c)| i + c.len_utf8());
            let hi = text[offset..]
                .find(|c| !sv_word(c))
                .map_or(text.len(), |i| offset + i);
            self.buf.caret.anchor = lo;
            self.set_pos(hi, true, cx);
        } else {
            self.set_pos(offset, ev.modifiers.shift, cx);
        }
    }
    fn mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((start, offset)) = self.scroll_drag
            && let Some((_, scale)) = self.vscroll()
        {
            self.scroll.y = offset + (ev.position.y - start) * (1. / scale);
            cx.notify();
            return;
        }
        self.hover_symbol(ev, cx);
        let hover = (ev.position.x < self.bounds.left() + self.gutter() - px(6.)
            && self.bounds.contains(&ev.position))
        .then(|| self.row_at(ev.position));
        if self.hover != hover {
            self.hover = hover;
            cx.notify();
        }
        if self.dragging && ev.pressed_button == Some(MouseButton::Left) {
            self.set_pos(self.offset_at(ev.position), true, cx);
        }
    }
    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.clear_tip();
        self.completion = None;
        self.reveal = None;
        self.scroll -= event.delta.pixel_delta(self.line_height());
        cx.stop_propagation();
        cx.notify();
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.bounds = bounds;
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, cx.entity()),
            cx,
        );
        // Match the active Ember editor scheme, including the user's custom syntax colors.
        let mut p = theme(cx);
        let colors = &cx.theme().colors;
        let caret = colors.caret;
        let selection = colors.selection;
        let style = &cx.theme().highlight_theme.style;
        p.ink = style.editor_foreground.unwrap_or(p.ink);
        p.dim = style.editor_active_line.unwrap_or(p.dim);
        let line_number = style.editor_line_number.unwrap_or(p.faint);
        let active_number = style.editor_active_line_number.unwrap_or(p.ink);
        let scheme = &style.syntax;
        p.green = scheme
            .comment
            .as_ref()
            .and_then(|s| gpui::HighlightStyle::from(s.clone()).color)
            .unwrap_or(p.green);
        p.violet = scheme
            .keyword
            .as_ref()
            .and_then(|s| gpui::HighlightStyle::from(s.clone()).color)
            .unwrap_or(p.violet);
        p.amber = scheme
            .number
            .as_ref()
            .and_then(|s| gpui::HighlightStyle::from(s.clone()).color)
            .unwrap_or(p.amber);
        p.bus = scheme
            .string
            .as_ref()
            .and_then(|s| gpui::HighlightStyle::from(s.clone()).color)
            .unwrap_or(p.bus);
        p.accent = scheme
            .function
            .as_ref()
            .and_then(|s| gpui::HighlightStyle::from(s.clone()).color)
            .unwrap_or(p.accent);
        let lh = self.line_height();
        let gutter = self.gutter();
        let left = bounds.left() + gutter;
        let rows = self.buf.starts.len();
        let view = bounds.size;
        let total_height = lh * rows + px(14.);
        let focused = self.focus.is_focused(window);
        let active = self.buf.row(self.buf.caret.head);
        let sel = self.buf.caret.range();
        let font = font(crate::palette::MONO);
        let run = |len: usize, color: Hsla| TextRun {
            len,
            color,
            font: font.clone(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let label = |t: String, color: Hsla, sz: f32, win: &Window| {
            win.text_system()
                .shape_line(t.clone().into(), px(sz), &[run(t.len(), color)], None)
        };
        let reveal = self.reveal.take();
        if let Some(r) = reveal {
            let y = lh * r.min(rows - 1) + px(7.);
            self.scroll.y = self
                .scroll
                .y
                .max(y + lh + px(4.) - view.height)
                .min(y - px(4.));
        }
        self.scroll.y = self.scroll.y.min(total_height - view.height).max(px(0.));
        let max_width = px(self.font_size * 0.65 * self.buf.max_cols as f32) + gutter + px(36.);
        self.scroll.x = self.scroll.x.min(max_width - view.width).max(px(0.));
        let start = (((self.scroll.y - px(7.)) / lh).floor() as usize).min(rows - 1);
        let until = (start + (view.height / lh).ceil() as usize + 2).min(rows);
        self.visible.clear();
        let cursor_id = self
            .buf
            .identifier(self.buf.caret.head)
            .filter(|r| sel.is_empty() || *r == sel);
        let symbol = cursor_id
            .as_ref()
            .map(|r| &self.buf.text[r.clone()])
            .or(self.signal.as_deref());
        let target = cursor_id
            .as_ref()
            .and_then(|r| self.buf.definition(r.start, &self.project))
            .map(|d| d.target());
        let brackets = self.buf.matching_brackets();
        let mut spans = vec![];
        if let Some(tree) = self.buf.tree.as_ref() {
            let vis = self.buf.starts[start]..self.buf.range(until - 1).end;
            syntax(
                tree.root_node(),
                &vis,
                &mut spans,
                symbol.map(|s| (self.buf.text.as_str(), s)),
            );
        }
        for row in start..until {
            let r = self.buf.range(row);
            let mut at = r.start;
            let mut runs = vec![];
            let offset = spans.partition_point(|(range, _)| range.end <= at);
            for (range, token) in &spans[offset..] {
                if range.start >= r.end {
                    break;
                }
                if range.start > at {
                    runs.push(run(range.start - at, p.ink));
                    at = range.start;
                }
                let stop = range.end.min(r.end);
                if stop > at {
                    runs.push(run(stop - at, token.color(p)));
                    at = stop;
                }
            }
            if at < r.end {
                runs.push(run(r.end - at, p.ink));
            }
            let src = &self.buf.text[r.clone()];
            let tabs: Vec<_> = src.match_indices('\t').map(|(i, _)| i).collect();
            if !tabs.is_empty() {
                let mut end = 0;
                let mut n = 0;
                for r in &mut runs {
                    end += r.len;
                    while n < tabs.len() && tabs[n] < end {
                        r.len += 1;
                        n += 1;
                    }
                }
            }
            let line = DisplayLine {
                shaped: window.text_system().shape_line(
                    src.replace('\t', "  ").into(),
                    px(self.font_size),
                    &runs,
                    None,
                ),
                tabs,
            };
            if reveal == Some(row) && active == row {
                let x = line.x_for_index(self.buf.caret.head - r.start);
                self.scroll.x = self
                    .scroll
                    .x
                    .max(x + gutter + px(26.) - view.width)
                    .min(x - px(8.))
                    .max(px(0.));
            }
            self.visible.push((row, line));
        }
        let origin = point(left - self.scroll.x, bounds.top() + px(7.) - self.scroll.y);
        let mask = ContentMask {
            bounds: Bounds::new(
                point(left - px(2.), bounds.top()),
                size((view.width - gutter).max(px(0.)), view.height),
            ),
        };
        for (row, line) in &self.visible {
            let row = *row;
            let no = row + 1;
            let debug = self.debug == Some(no);
            let r = self.buf.range(row);
            let y = origin.y + row * lh;
            let row_rect = Bounds::new(point(bounds.left(), y), size(view.width, lh));
            let problem = self.diagnostics.iter().find(|(n, _)| *n == no);
            if problem.is_some() {
                window.paint_quad(fill(row_rect, p.red.opacity(0.08)));
            } else if debug {
                window.paint_quad(fill(row_rect, p.warm));
                window.paint_quad(fill(
                    Bounds::new(row_rect.origin, size(px(2.), lh)),
                    p.amber,
                ));
            } else if focused && active == row {
                window.paint_quad(fill(row_rect, p.dim));
            }
            let num = label(
                no.to_string(),
                if debug {
                    p.amber
                } else if active == row && focused {
                    active_number
                } else {
                    line_number
                },
                11.5,
                window,
            );
            let _ = num.paint(
                point(left - px(12.) - num.width, y),
                lh,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            let bp = self.breaks.contains(&no);
            if bp || self.hover == Some(row) {
                let dot = Bounds::new(
                    point(bounds.left() + px(7.), y + lh * 0.5 - px(4.5)),
                    size(px(9.), px(9.)),
                );
                window.paint_quad(
                    fill(dot, if bp { p.red } else { p.red.opacity(0.36) }).corner_radii(px(5.)),
                );
            } else if debug {
                let _ = label("→".into(), p.amber, 15., window).paint(
                    point(bounds.left() + px(5.), y),
                    lh,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            window.with_content_mask(Some(mask.clone()), |window| {
                let x =
                    |pos: usize| origin.x + line.x_for_index(pos.clamp(r.start, r.end) - r.start);
                let range_box = |rng: &Range<usize>| {
                    let end = if rng.end > r.end {
                        x(r.end) + px(7.)
                    } else {
                        x(rng.end)
                    };
                    Bounds::new(
                        point(x(rng.start), y),
                        size((end - x(rng.start)).max(px(1.)), lh),
                    )
                };
                if let Some(pair) = brackets {
                    for offset in pair {
                        if r.contains(&offset) {
                            window.paint_quad(
                                fill(range_box(&(offset..offset + 1)), p.bus.opacity(0.18))
                                    .corner_radii(px(2.)),
                            );
                        }
                    }
                }
                if symbol.is_some() {
                    let first = spans.partition_point(|(h, _)| h.end <= r.start);
                    for (hit, kind) in spans[first..].iter().take_while(|(h, _)| h.start < r.end) {
                        if *kind == Token::Signal
                            && (target.is_none()
                                || self
                                    .buf
                                    .definition(hit.start, &self.project)
                                    .map(|d| d.target())
                                    == target)
                        {
                            window.paint_quad(
                                fill(range_box(hit), p.accent.opacity(0.14)).corner_radii(px(3.)),
                            );
                        }
                    }
                }
                // Keep a separately selected waveform signal visible while
                // examining references to a different source identifier.
                if cursor_id.is_some()
                    && let Some(net) = self.signal.as_deref()
                    && !net.is_empty()
                    && symbol != Some(net)
                {
                    for (i, _) in self.buf.text[r.clone()].match_indices(net) {
                        let start = r.start + i;
                        let hit = start..start + net.len();
                        if self.buf.identifier(start).as_ref() == Some(&hit) {
                            window.paint_quad(
                                fill(range_box(&hit), p.bus.opacity(0.14)).corner_radii(px(3.)),
                            );
                        }
                    }
                }
                if let Some(tip) = &self.tip
                    && tip.linked()
                    && r.contains(&tip.range.start)
                {
                    let rect = range_box(&tip.range);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(rect.left(), rect.bottom() - px(2.)),
                            size(rect.size.width, px(1.)),
                        ),
                        p.accent,
                    ));
                }
                let first = self.hits.partition_point(|h| h.end <= r.start);
                for hit in self.hits[first..].iter().take_while(|h| h.start < r.end) {
                    window.paint_quad(fill(range_box(hit), p.amber.opacity(0.22)));
                }
                if !sel.is_empty() && sel.start <= r.end && sel.end > r.start {
                    window.paint_quad(fill(range_box(&sel), selection));
                }
                let _ = line.paint(
                    point(origin.x, y),
                    lh,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if let Some(mark) = &self.marked
                    && mark.start <= r.end
                    && mark.end > r.start
                {
                    let rect = range_box(mark);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(rect.left(), rect.bottom() - px(1.)),
                            size(rect.size.width, px(1.)),
                        ),
                        p.accent,
                    ));
                }
                if active == row && focused && self.caret_visible && sel.is_empty() {
                    window.paint_quad(fill(
                        Bounds::new(point(x(sel.start), y + px(2.)), size(px(1.5), lh - px(4.))),
                        caret,
                    ));
                }
                let note = problem
                    .map(|(_, t)| (t, p.red))
                    .or_else(|| self.hint.as_ref().filter(|_| debug).map(|s| (s, p.amber)));
                let mut tag_x = origin.x + line.width + px(13.);
                if let Some((t, color)) = note {
                    let hint = label(
                        t.lines().next().unwrap_or("").to_owned(),
                        color,
                        11.,
                        window,
                    );
                    let pt = point(tag_x, y + px(2.));
                    let rect = Bounds::new(pt, size(hint.width + px(10.), lh - px(4.)));
                    tag_x = rect.right() + px(8.);
                    window.paint_quad(fill(rect, color.opacity(0.1)).corner_radii(px(4.)));
                    let _ = hint.paint(
                        point(pt.x + px(5.), y),
                        lh,
                        gpui::TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                // Keep names out of the source text and diagnostic hints.
                for (name, at) in &self.peers {
                    if !(r.start..=r.end).contains(at) || !self.buf.text.is_char_boundary(*at) {
                        continue;
                    }
                    let colors = [p.violet, p.bus, p.amber, p.accent, p.green];
                    let id = name.bytes().map(usize::from).sum::<usize>();
                    let color = colors[id % colors.len()];
                    let top = point(x(*at), y + px(1.));
                    window.paint_quad(fill(Bounds::new(top, size(px(2.), lh - px(2.))), color));
                    window.paint_quad(fill(Bounds::new(top, size(px(5.), px(3.))), color));
                    let tag = label(name.clone(), color, 11., window);
                    let pt = point(tag_x, y);
                    tag_x += tag.width + px(8.);
                    let _ = tag.paint(pt, lh, gpui::TextAlign::Left, None, window, cx);
                }
            });
        }
        if let Some((thumb, _)) = self.vscroll() {
            window.paint_quad(fill(thumb, p.faint.opacity(0.4)).corner_radii(px(2.)));
        }
        if let Some(tip) = &self.tip
            && self.completion.is_none()
        {
            tip.paint(bounds, p, window, cx);
        }
        if let Some(c) = &mut self.completion
            && focused
            && let Some((_, line)) = self.visible.iter().find(|(row, _)| *row == active)
        {
            let count = c.choices.len().min(Completion::COUNT);
            let w = px(232.).min(view.width);
            let h = Completion::ROW * count + px(8.);
            let y = origin.y + active * lh;
            let left = (origin.x + line.x_for_index(c.replace.start - self.buf.starts[active]))
                .min(bounds.right() - w)
                .max(bounds.left());
            let top = if y + lh + h <= bounds.bottom() {
                y + lh
            } else {
                (y - h).max(bounds.top())
            };
            c.bounds = Bounds::new(point(left, top), size(w, h));
            window.paint_quad(fill(c.bounds, p.rule).corner_radii(px(7.)));
            window.paint_quad(fill(c.bounds.inset(px(1.)), p.bg).corner_radii(px(6.)));
            for (i, (value, keyword)) in c.choices.iter().enumerate().skip(c.first()).take(count) {
                let y = top + px(4.) + Completion::ROW * (i - c.first());
                if i == c.selected {
                    window.paint_quad(
                        fill(
                            Bounds::new(point(left + px(4.), y), size(w - px(8.), Completion::ROW)),
                            p.select,
                        )
                        .corner_radii(px(4.)),
                    );
                }
                let kind = if *keyword { "kw" } else { "id" };
                let _ = label(
                    kind.to_string(),
                    if *keyword { p.violet } else { p.green },
                    11.,
                    window,
                )
                .paint(
                    point(left + px(10.), y),
                    Completion::ROW,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                let name = if value.chars().count() > 25 {
                    format!("{}…", value.chars().take(24).collect::<String>())
                } else {
                    value.clone()
                };
                let _ = label(name, p.ink, 12., window).paint(
                    point(left + px(34.), y),
                    Completion::ROW,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let r = self.buf.bytes(range);
        *actual = Some(self.buf.utf16(r.clone()));
        Some(self.buf.text[r].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let c = self.buf.caret;
        Some(UTF16Selection {
            range: self.buf.utf16(c.range()),
            reversed: c.head < c.anchor,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.clone().map(|r| self.buf.utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composing = self.marked.is_some();
        let r = range
            .map(|r| self.buf.bytes(r))
            .or(self.marked.take())
            .unwrap_or(self.buf.caret.range());
        if text.len() == 1
            && !composing
            && let Some(edited) = self.buf.pair(r.clone(), text.as_bytes()[0] as char)
        {
            if edited {
                self.changed(cx)
            } else {
                self.moved(cx)
            }
            return;
        }
        self.replace(r, text, cx);
        if text.chars().count() == 1 && text.starts_with(|c| sv_word(c) || c == '.' || c == ':') {
            self.completion = Completion::new(&self.buf, &self.project, true);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.buf.bytes(r))
            .or(self.marked.take())
            .unwrap_or(self.buf.caret.range());
        let start = r.start;
        let after = selection
            .map(|s| Caret {
                anchor: start + from_utf16(text, s.start),
                head: start + from_utf16(text, s.end),
            })
            .unwrap_or_else(|| Caret::at(start + text.len()));
        self.buf.edit(r, text, after);
        self.changed(cx);
        self.marked = (!text.is_empty()).then_some(start..start + text.len());
    }
    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let r = self.buf.bytes(range);
        let row = self.buf.row(r.start);
        let start = self.buf.starts[row];
        let line = &self.visible.iter().find(|(i, _)| *i == row)?.1;
        let x = line.x_for_index(r.start - start);
        let end = line.x_for_index(r.end.min(self.buf.range(row).end) - start);
        let origin = bounds.origin + point(self.gutter() + x, px(7.) + row * self.line_height())
            - self.scroll;
        Some(Bounds::new(
            origin,
            size((end - x).max(px(1.)), self.line_height()),
        ))
    }
    fn character_index_for_point(
        &mut self,
        pos: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.bounds
            .contains(&pos)
            .then(|| self.buf.text[..self.offset_at(pos)].encode_utf16().count())
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let p = theme(cx);
        div()
            .size_full()
            .bg(cx
                .theme()
                .highlight_theme
                .style
                .editor_background
                .unwrap_or(p.bg))
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(self.find_open, |d| {
                let current = self
                    .hits
                    .iter()
                    .position(|r| *r == self.buf.caret.range())
                    .map_or(0, |n| n + 1);
                let button = |id: &'static str, caption: &'static str| {
                    div()
                        .id(id)
                        .child(caption)
                        .text_color(p.sub)
                        .text_size(px(15.))
                        .rounded(px(4.))
                        .px(px(6.))
                        .hover(|s| s.bg(p.soft))
                        .cursor_pointer()
                };
                d.child(
                    div()
                        .w_full()
                        .h(px(38.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(8.))
                        .border_b_1()
                        .border_color(p.rule)
                        .on_action(
                            cx.listener(|this, _: &input::Escape, w, cx| this.close_find(w, cx)),
                        )
                        .on_action(cx.listener(|this, e: &input::Enter, _, cx| {
                            this.match_next(e.secondary, false, cx)
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.query).small().w_full()),
                        )
                        .child(
                            div()
                                .text_color(p.sub)
                                .text_size(px(11.))
                                .child(format!("{current} / {}", self.hits.len())),
                        )
                        .child(button("prev", "↑").on_click(
                            cx.listener(|this, _, _, cx| this.match_next(true, false, cx)),
                        ))
                        .child(button("next", "↓").on_click(
                            cx.listener(|this, _, _, cx| this.match_next(false, false, cx)),
                        ))
                        .child(
                            button("close", "×")
                                .on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .overflow_hidden()
                    .key_context("SourceEditor")
                    .track_focus(&self.focus)
                    .id("source-canvas")
                    .on_hover(cx.listener(|this, over: &bool, _, cx| {
                        if !*over {
                            this.clear_tip();
                            this.hover = None;
                            cx.notify();
                        }
                    }))
                    .cursor(if self.tip.as_ref().is_some_and(|t| t.linked()) {
                        CursorStyle::PointingHand
                    } else {
                        CursorStyle::IBeam
                    })
                    .on_action(cx.listener(|this, _: &input::Undo, _, cx| this.history(false, cx)))
                    .on_action(cx.listener(|this, _: &input::Redo, _, cx| this.history(true, cx)))
                    .on_action(cx.listener(|this, _: &input::Copy, _, cx| this.copy(false, cx)))
                    .on_action(cx.listener(|this, _: &input::Cut, _, cx| this.copy(true, cx)))
                    .on_action(cx.listener(|this, _: &input::Paste, _, cx| this.paste(cx)))
                    .on_action(cx.listener(|this, _: &input::SelectAll, _, cx| this.select_all(cx)))
                    .on_action(cx.listener(|this, _: &input::Search, w, cx| this.find(w, cx)))
                    .on_action(cx.listener(|this, _: &input::IndentInline, _, cx| {
                        this.indentation(false, cx)
                    }))
                    .on_action(cx.listener(|this, _: &input::OutdentInline, _, cx| {
                        this.indentation(true, cx)
                    }))
                    .on_action(cx.listener(Self::complete))
                    .on_action(cx.listener(Self::cancel))
                    .on_key_down(cx.listener(Self::on_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.dragging = false;
                            this.scroll_drag = None;
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.dragging = false;
                            this.scroll_drag = None;
                        }),
                    )
                    .on_mouse_move(cx.listener(Self::mouse_move))
                    .on_scroll(cx.listener(Self::wheel))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| {
                                entity.update(cx, |this, cx| this.paint(bounds, window, cx))
                            },
                        )
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(self.gutter() - px(6.))
                            .cursor_pointer(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_restore_utf16_and_caret() {
        let mut b = Buffer::new("// 😎\r\nmodule counter;\nendmodule".into());
        assert_eq!(b.bytes(3..5), 3..7);
        let name = b.text.find("counter").unwrap();
        let r = name..name + 7;
        assert_eq!(b.bytes(b.utf16(r.clone())), r);
        b.edit(r, "alu", Caret::at(name + 3));
        assert!(b.text.contains("module alu"));
        assert_eq!(b.row(b.caret.head), 1);
        assert!(b.history(false));
        assert!(b.text.contains("counter"));
        assert!(b.history(true));
        assert!(b.text.contains("module alu"));
    }
    #[test]
    fn undo_typing_restores_replaced_selection() {
        let mut b = Buffer::new("reg a;".into());
        b.caret = Caret { anchor: 0, head: 3 };
        for (i, c) in "logic".chars().enumerate() {
            b.edit(b.caret.range(), &c.to_string(), Caret::at(i + 1));
        }
        assert_eq!(b.text, "logic a;");
        assert!(b.history(false));
        assert_eq!(b.text, "reg a;");
        assert_eq!(b.caret.range(), 0..3);
        assert!(b.history(true));
        assert_eq!(b.text, "logic a;");
    }
    #[test]
    fn completion_uses_identifiers_but_ignores_comments() {
        let mut b = Buffer::new(
            "module m; logic [7:0] opcode; // operand\nassign w = op; endmodule".into(),
        );
        let start = b.text.rfind("op;").unwrap();
        b.caret = Caret::at(start + 2);
        let c = Completion::new(&b, &vec![], false).unwrap();
        assert_eq!(c.replace, start..start + 2);
        assert_eq!(c.choices, vec![("opcode".into(), false)]);
        b.edit(start..start + 2, "alw", Caret::at(start + 3));
        let c = Completion::new(&b, &vec![], false).unwrap();
        assert!(c.choices.contains(&("always_comb".into(), true)));
        assert!(c.choices.contains(&("always_ff".into(), true)));
    }
    #[test]
    fn word_movement_handles_crlf_and_unicode() {
        let b = Buffer::new("α_2\r\n  $display".into());
        assert_eq!(b.adjacent(0, true, true), 4);
        assert_eq!(b.adjacent(4, true, false), 6);
        assert_eq!(b.adjacent(6, false, false), 4);
        assert_eq!(b.adjacent(b.text.len(), false, true), 8);
        assert_eq!(b.adjacent(8, false, true), 0);
    }
    #[test]
    fn waveform_selection_only_matches_signal_tokens() {
        let b =
            Buffer::new("module m(input wire en); // en\nassign enabled = en; endmodule".into());
        let mut spans = vec![];
        syntax(
            b.tree.as_ref().unwrap().root_node(),
            &(0..b.text.len()),
            &mut spans,
            Some((&b.text, "en")),
        );
        assert_eq!(spans.iter().filter(|(_, k)| *k == Token::Signal).count(), 2);
    }
    #[test]
    fn recognizes_sv_constructs() {
        let b = Buffer::new(
            "module alu(input logic [3:0] a);\n// test\nalways_comb x = a + 4'd1;\nendmodule"
                .into(),
        );
        let mut spans = vec![];
        syntax(
            b.tree.as_ref().unwrap().root_node(),
            &(0..b.text.len()),
            &mut spans,
            None,
        );
        for (name, color) in [
            ("module", Token::Keyword),
            ("alu", Token::Name),
            ("logic", Token::Keyword),
            ("always_comb", Token::Keyword),
            ("// test", Token::Comment),
            ("4'd1", Token::Number),
        ] {
            assert!(
                spans
                    .iter()
                    .any(|(r, t)| *t == color && &b.text[r.clone()] == name),
                "{name} missing: {spans:?}"
            );
        }
    }
}

#[cfg(test)]
#[path = "editor/tests.rs"]
mod behavior;
