//! Line-oriented token rules shared by the desktop and web editors.
//! Style names come from GPUI’s highlight theme.
use gpui::{Context, HighlightStyle, SharedString, Window};
use gpui_component::input::*;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Ember,
    AsmHeader,
    InlineAsm,
    Assembly,
    Toml,
    TypeScript,
    Verilog,
    VerilogComment,
}

pub(super) fn highlighter(language: &str) -> Option<Box<dyn InputHighlighter>> {
    let root = match language {
        "ember" => Mode::Ember,
        "emberasm" => Mode::Assembly,
        "toml" => Mode::Toml,
        "typescript" => Mode::TypeScript,
        "verilog" => Mode::Verilog,
        _ => return None,
    };
    Some(Box::new(Syntax {
        root,
        text: Rope::new(),
        lines: vec![],
    }))
}

// Use ASCII word classes. Keep strings and comments ahead of
// braces so literal delimiters cannot switch into or out of inline assembly.
static EMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"//.*|(?:@!|!@)(?-u:\w+)|"(?:[^"\\]|\\.)*"?|'(?:[^'\\]|\\.)*'?|(?-u:\b(?:0[xX][\da-fA-F]+|0[bB][10]+|\d+)\b|[a-zA-Z_]\w*)|[+\-*/%!=<>&|^\\]+|[{}()\[\]]"#
).unwrap()
});
static ASM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#";.*|"(?:[^"\\]|\\.)*"?|'(?:[^'\\]|\\.)*'?|(?-u:\b(?:0[xX][\da-fA-F]+|0[bB][10]+|\d+)\b|@[\w:]+|%\w+|\w+)|[+\-#{}()\[\]]"#
).unwrap()
});
static TOML_SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[+([^\]]+)\]+").unwrap());
static TOML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"#.*|"(?:[^"\\]|\\.)*"?|'[^']*'?|(?-u:[\w-]+)\s*=|(?-u:\b(?:true|false|0x[\da-fA-F_]+|[\d_]+)\b)|[{}()\[\]]"#
).unwrap()
});
static TYPESCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"//.*|'(?:[^'\\]|\\.)*'?|"(?:[^"\\]|\\.)*"?|(?-u:\b(?:const|let|function|export|import|default|return|if|else|from|type|interface|new|definePeripheral|clock|irqLine|ramPort|rw32|ro32|wo32|w1c32|0x[0-9a-fA-F]+|\d+)\b)|[{}()\[\]]"#
).unwrap()
});
// Verilog apostrophes introduce based literals, not character strings.
static VERILOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"//.*|/\*|"(?:[^"\\]|\\.)*"?|(?-u:(?:\d[\d_]*)?'[sS]?[bBoOdDhH][a-fA-F0-9_xXzZ?]+|'[01xXzZ]|\d[\d_]*|[`$]?[a-zA-Z_][\w$]*)|[+\-*%!=<>&|^~@#]+|/|[{}()\[\]]"#
    ).unwrap()
});

fn call_follows(suffix: &str) -> bool {
    let rest = suffix.trim_start();
    rest.starts_with('(')
        || rest
            .strip_prefix('<')
            .and_then(|args| args.split_once('>'))
            .is_some_and(|(_, tail)| tail.starts_with('('))
}

const BRACKETS: [&str; 3] = [
    "punctuation.bracket",
    "punctuation.special",
    "punctuation.delimiter",
];

// Cache nesting independently of the scheme and the viewport. Fold markers
// only count structural delimiters, while all brackets contribute to depth.
#[derive(Clone, Copy)]
struct Line {
    next: Mode,
    depth: u16,
    opens: u16,
    closes: u16,
    section: bool,
}

impl Line {
    fn new(next: Mode, depth: u16) -> Self {
        Self {
            next,
            depth,
            opens: 0,
            closes: 0,
            section: false,
        }
    }

    fn bracket(&mut self, opening: bool) -> &'static str {
        let level = if opening {
            let level = self.depth;
            self.depth = self.depth.saturating_add(1);
            level
        } else {
            self.depth = self.depth.saturating_sub(1);
            self.depth
        };
        BRACKETS[usize::from(level) % BRACKETS.len()]
    }

    fn open(&mut self) {
        self.opens = self.opens.saturating_add(1);
    }
    fn close(&mut self) {
        if self.opens > 0 {
            self.opens -= 1;
        } else {
            self.closes = self.closes.saturating_add(1);
        }
    }
}

fn scan(
    mode: Mode,
    depth: u16,
    line: &str,
    mut emit: impl FnMut(Range<usize>, &'static str),
) -> Line {
    let mut state = Line::new(mode, depth);
    let section = if mode == Mode::Toml && depth == 0 {
        TOML_SECTION.captures(line).and_then(|c| c.get(1))
    } else {
        None
    };
    let mut at = 0;
    while at < line.len() {
        if state.next == Mode::VerilogComment {
            let Some(close) = line[at..].find("*/") else {
                emit(at..line.len(), "comment");
                break;
            };
            let end = at + close + 2;
            emit(at..end, "comment");
            at = end;
            state.next = Mode::Verilog;
            continue;
        }
        if let Some(name) = section
            && at == name.start()
        {
            state.section = true;
            emit(name.range(), "type");
            at = name.end();
            continue;
        }
        let pattern = match state.next {
            Mode::Ember | Mode::AsmHeader => &EMBER,
            Mode::InlineAsm | Mode::Assembly => &ASM,
            Mode::Toml => &TOML,
            Mode::TypeScript => &TYPESCRIPT,
            Mode::Verilog | Mode::VerilogComment => &VERILOG,
        };
        let Some(m) = pattern.find_at(line, at) else {
            break;
        };
        at = m.end();
        let word = m.as_str();
        let first = word.as_bytes()[0];
        let after = &line[at..];
        let name = match word {
            "{" | "(" | "[" => {
                if word == "{" && state.next == Mode::AsmHeader {
                    state.next = Mode::InlineAsm;
                }
                if word == "{" || (word == "[" && mode == Mode::Toml && section.is_none()) {
                    state.open();
                }
                state.bracket(true)
            }
            "}" | ")" | "]" => {
                if word == "}" && state.next == Mode::InlineAsm {
                    state.next = Mode::Ember;
                }
                if word == "}" || (word == "]" && mode == Mode::Toml && section.is_none()) {
                    state.close();
                }
                state.bracket(false)
            }
            "/*" if state.next == Mode::Verilog => {
                state.next = Mode::VerilogComment;
                "comment"
            }
            _ if first == b'\'' && state.next == Mode::Verilog => "number",
            _ if first == b'"' || first == b'\'' => "string",
            _ if state.next != Mode::TypeScript
                && word.starts_with("///")
                && !word.starts_with("////")
                && line[..m.start()].trim().is_empty() =>
            {
                "comment.doc"
            }
            _ if word.starts_with("//") || first == b';' => "comment",
            _ if state.next == Mode::Toml => {
                if first == b'#' {
                    "comment"
                } else if let Some(key) = word.strip_suffix('=') {
                    emit(m.start()..m.start() + key.trim_end().len(), "keyword");
                    continue;
                } else if matches!(word, "true" | "false") {
                    "keyword"
                } else {
                    "number"
                }
            }
            _ if first.is_ascii_digit() => "number",
            _ if state.next == Mode::Verilog => match word {
                "module" | "endmodule" | "interface" | "endinterface" | "package"
                | "endpackage" | "import" | "begin" | "end" | "assign" | "always"
                | "always_comb" | "always_ff" | "always_latch" | "posedge" | "negedge"
                | "initial" | "if" | "else" | "case" | "casex" | "casez" | "endcase"
                | "default" | "unique" | "for" | "while" | "generate" | "endgenerate"
                | "function" | "endfunction" | "task" | "endtask" | "return" | "input"
                | "output" | "inout" | "parameter" | "localparam" | "typedef" | "automatic"
                | "assert" | "property" | "endproperty" => "keyword",
                "logic" | "wire" | "reg" | "bit" | "int" | "integer" | "signed" | "unsigned"
                | "struct" | "enum" | "packed" | "genvar" => "type",
                _ if first == b'`' => "preproc",
                _ if first == b'$' => "function",
                _ if !first.is_ascii_alphabetic() && first != b'_' => "operator",
                _ if after.trim_start().starts_with('(') => "function",
                _ => "variable",
            },
            _ if state.next == Mode::TypeScript => match word {
                "definePeripheral" | "clock" | "irqLine" | "ramPort" | "rw32" | "ro32" | "wo32"
                | "w1c32" => "type",
                _ => "keyword",
            },
            _ if matches!(state.next, Mode::Assembly | Mode::InlineAsm) => {
                let match_asm = state.next == Mode::Assembly
                    || !word.bytes().any(|b| b.is_ascii_lowercase())
                    || !word.bytes().any(|b| b.is_ascii_uppercase());
                if matches!(first, b'@' | b'%') {
                    "preproc"
                } else if matches!(first, b'+' | b'-' | b'#') {
                    "operator"
                } else if after.starts_with(':') {
                    "label"
                } else if match_asm && ember_asm::code(word).is_some() {
                    "embedded"
                } else if match_asm && ember_asm::REGS.iter().any(|r| r.eq_ignore_ascii_case(word))
                {
                    "variable.special"
                } else {
                    "variable"
                }
            }
            "asm" => {
                state.next = Mode::AsmHeader;
                "keyword"
            }
            _ if word.starts_with("@!") || word.starts_with("!@") => "preproc",
            _ if first.is_ascii_uppercase() => "type",
            _ if !first.is_ascii_alphabetic() && first != b'_' => "operator",
            "switch" | "self" => "keyword",
            _ if ember_compiler::KEYWORDS
                .split_ascii_whitespace()
                .any(|k| k == word) =>
            {
                "keyword"
            }
            _ if call_follows(after) => "function",
            _ => "variable",
        };
        emit(m.range(), name);
    }
    state
}

struct Syntax {
    root: Mode,
    text: Rope,
    lines: Vec<Line>,
}

impl Syntax {
    fn entry(&self, row: usize) -> (Mode, u16) {
        if row == 0 {
            (self.root, 0)
        } else {
            let prev = self.lines[row - 1];
            (prev.next, prev.depth)
        }
    }

    fn refresh(&mut self, edit: Option<InputEdit>, text: &Rope) {
        self.text = text.clone();
        let rows = text.lines_len();
        let mut changed = 0..rows;
        if let Some(edit) = edit {
            let start = edit.start_position.row;
            let old = edit.old_end_position.row;
            let new = edit.new_end_position.row;
            if start <= old
                && start <= new
                && old < self.lines.len()
                && new < rows
                && self.lines.len() - old == rows - new
            {
                changed = start..new + 1;
                if old != new {
                    self.lines.splice(
                        start..old,
                        std::iter::repeat_n(Line::new(self.root, 0), new - start),
                    );
                }
            }
        }
        self.lines.resize(rows, Line::new(self.root, 0));
        // Stop as soon as the mode and nesting on entry to the next unchanged line
        // matches the cached value. Ordinary edits only rescan one line.
        for row in changed.start..rows {
            let (mode, depth) = self.entry(row);
            let old = self.entry(row + 1);
            let line = text.slice_line(row).to_string();
            self.lines[row] = if !line.contains(['{', '}', '[', ']', '(', ')'])
                && (mode != Mode::Ember || !line.contains("asm"))
                && (self.root != Mode::Verilog || !line.contains('/'))
            {
                Line::new(mode, depth)
            } else {
                scan(mode, depth, &line, |_, _| {})
            };
            if row + 1 >= changed.end && old == self.entry(row + 1) {
                break;
            }
        }
    }
}

impl InputHighlighter for Syntax {
    fn language(&self) -> SharedString {
        match self.root {
            Mode::TypeScript => "typescript",
            Mode::Verilog => "verilog",
            Mode::Toml => "toml",
            Mode::Assembly => "emberasm",
            _ => "ember",
        }
        .into()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.refresh(edit, text);
    }

    fn styles(
        &self,
        r: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        if r.is_empty() {
            return Vec::new();
        }
        if r.end > self.text.len() {
            return vec![(r.clone(), HighlightStyle::default())];
        }
        let first = self.text.offset_to_point(r.start).row;
        let last = self.text.offset_to_point(r.end - 1).row;
        let mut offset = self.text.line_start_offset(first);
        let mut cursor = r.start;
        let mut spans = Vec::new();
        for (i, line) in self
            .text
            .slice_lines(first..last + 1)
            .to_string()
            .split('\n')
            .enumerate()
        {
            let (mode, depth) = self.entry(first + i);
            scan(mode, depth, line, |token, name| {
                let start = r.start.max(offset + token.start);
                let end = r.end.min(offset + token.end);
                if end <= start {
                    return;
                }
                if cursor < start {
                    spans.push((cursor..start, HighlightStyle::default()));
                }
                spans.push((start..end, resolver.style(name).unwrap_or_default()));
                cursor = end;
            });
            offset += line.len() + 1;
        }
        if cursor < r.end {
            spans.push((cursor..r.end, HighlightStyle::default()));
        }
        spans
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut section = None;
        for (row, line) in self.lines.iter().enumerate() {
            if line.section {
                if let Some(start) = section.replace(row)
                    && row > start + 1
                {
                    out.push(FoldRange::new(start, row - 1));
                }
            }
            for _ in 0..line.closes {
                if let Some(start) = stack.pop() {
                    out.push(FoldRange::new(start, row));
                }
            }
            stack.extend(std::iter::repeat_n(row, usize::from(line.opens)));
        }
        if let Some(start) = section
            && self.lines.len() > start + 1
        {
            out.push(FoldRange::new(start, self.lines.len() - 1));
        }
        out.sort_by_key(|r| r.start_line);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(mode: Mode, source: &str) -> Vec<(&str, &'static str)> {
        let mut tokens = vec![];
        scan(mode, 0, source, |r, style| tokens.push((&source[r], style)));
        tokens
    }

    #[test]
    fn verilog_literals_directives_and_multiline_comments() {
        assert_eq!(
            tokens(Mode::Verilog, "`define MASK 8'hff // header"),
            [
                ("`define", "preproc"),
                ("MASK", "variable"),
                ("8'hff", "number"),
                ("// header", "comment"),
            ]
        );
        let mut syntax = Syntax {
            root: Mode::Verilog,
            text: Rope::new(),
            lines: vec![],
        };
        syntax.refresh(None, &Rope::from("/* start\n[ (\n*/\nalways_ff"));
        assert_eq!(syntax.entry(2), (Mode::VerilogComment, 0));
        assert_eq!(syntax.entry(3), (Mode::Verilog, 0));
        assert_eq!(
            tokens(Mode::Verilog, "always_ff @(posedge clk) q <= '0;"),
            [
                ("always_ff", "keyword"),
                ("@", "operator"),
                ("(", BRACKETS[0]),
                ("posedge", "keyword"),
                ("clk", "variable"),
                (")", BRACKETS[0]),
                ("q", "variable"),
                ("<=", "operator"),
                ("'0", "number"),
            ]
        );
    }

    #[test]
    fn monaco_ember_precedence_and_call_lookahead() {
        assert_eq!(
            tokens(Mode::Ember, "fn foo<T>(self) = Foo(bar(0Xaf, 0b10))"),
            [
                ("fn", "keyword"),
                ("foo", "function"),
                ("<", "operator"),
                ("T", "type"),
                (">", "operator"),
                ("(", BRACKETS[0]),
                ("self", "keyword"),
                (")", BRACKETS[0]),
                ("=", "operator"),
                ("Foo", "type"),
                ("(", BRACKETS[0]),
                ("bar", "function"),
                ("(", BRACKETS[1]),
                ("0Xaf", "number"),
                ("0b10", "number"),
                (")", BRACKETS[1]),
                (")", BRACKETS[0]),
            ]
        );
        assert_eq!(
            tokens(Mode::Ember, "  /// API"),
            [("/// API", "comment.doc")]
        );
        assert_eq!(
            tokens(Mode::Ember, "//// comment"),
            [("//// comment", "comment")]
        );
        assert_eq!(
            tokens(Mode::Ember, "@!memory 1024 /// inline"),
            [
                ("@!memory", "preproc"),
                ("1024", "number"),
                ("/// inline", "comment"),
            ]
        );
        assert_eq!(
            tokens(Mode::Ember, "switch if (true) Uint"),
            [
                ("switch", "keyword"),
                ("if", "keyword"),
                ("(", BRACKETS[0]),
                ("true", "keyword"),
                (")", BRACKETS[0]),
                ("Uint", "type")
            ]
        );
    }

    #[test]
    fn assembly_directives_and_embedded_state() {
        assert_eq!(
            tokens(Mode::Assembly, "loop: mOv SP, @asm:data + %ptr ; note"),
            [
                ("loop", "label"),
                ("mOv", "embedded"),
                ("SP", "variable.special"),
                ("@asm:data", "preproc"),
                ("+", "operator"),
                ("%ptr", "preproc"),
                ("; note", "comment")
            ]
        );
        assert_eq!(
            tokens(Mode::Ember, "asm { mov a, '}' } let x"),
            [
                ("asm", "keyword"),
                ("{", BRACKETS[0]),
                ("mov", "embedded"),
                ("a", "variable.special"),
                ("'}'", "string"),
                ("}", BRACKETS[0]),
                ("let", "keyword"),
                ("x", "variable")
            ]
        );
        assert_eq!(
            scan(Mode::Ember, 0, r#""asm {" // asm {"#, |_, _| {}).next,
            Mode::Ember
        );
    }

    #[test]
    fn config_and_peripheral_match_web_rules() {
        assert_eq!(
            tokens(Mode::Toml, "[[device]]"),
            [
                ("[", BRACKETS[0]),
                ("[", BRACKETS[1]),
                ("device", "type"),
                ("]", BRACKETS[1]),
                ("]", BRACKETS[0])
            ]
        );
        assert_eq!(
            tokens(Mode::Toml, "clock-hz = 0x1_000 # comment"),
            [
                ("clock-hz", "keyword"),
                ("0x1_000", "number"),
                ("# comment", "comment")
            ]
        );
        assert_eq!(
            tokens(
                Mode::TypeScript,
                "export default definePeripheral({port: rw32(4)})"
            ),
            [
                ("export", "keyword"),
                ("default", "keyword"),
                ("definePeripheral", "type"),
                ("(", BRACKETS[0]),
                ("{", BRACKETS[1]),
                ("rw32", "type"),
                ("(", BRACKETS[2]),
                ("4", "number"),
                (")", BRACKETS[2]),
                ("}", BRACKETS[1]),
                (")", BRACKETS[0])
            ]
        );
    }

    #[test]
    fn brackets_cycle_and_ignore_literals_and_comments() {
        for (mode, comment) in [
            (Mode::Ember, "//"),
            (Mode::TypeScript, "//"),
            (Mode::Assembly, ";"),
            (Mode::InlineAsm, ";"),
            (Mode::Toml, "#"),
        ] {
            let mut colors = vec![];
            let source = format!(r#"([["]"(']')]]) {comment} ([{{"#);
            let end = scan(mode, 0, &source, |_, name| {
                if name.starts_with("punctuation.") {
                    colors.push(name);
                }
            });
            assert_eq!(end.depth, 0);
            assert_eq!(
                colors,
                [
                    "punctuation.bracket",
                    "punctuation.special",
                    "punctuation.delimiter",
                    "punctuation.bracket",
                    "punctuation.bracket",
                    "punctuation.delimiter",
                    "punctuation.special",
                    "punctuation.bracket",
                ]
            );
        }
    }

    #[test]
    fn edits_propagate_depth_into_visible_inline_assembly() {
        struct Palette;
        impl HighlightStyleResolver for Palette {
            fn style(&self, name: &str) -> Option<HighlightStyle> {
                let color = match name {
                    "punctuation.special" => 0x1144ff,
                    "punctuation.delimiter" => 0x11ffaa,
                    _ => return None,
                };
                Some(HighlightStyle {
                    color: Some(gpui::rgb(color).into()),
                    ..Default::default()
                })
            }
        }
        let mut syntax = Syntax {
            root: Mode::Ember,
            text: Rope::new(),
            lines: vec![],
        };
        let source = "{\nasm {\n; ignored ]}\nmov a, [sp]\n}\n}";
        syntax.refresh(None, &Rope::from(source));
        let at = source.find("[sp]").unwrap();
        let bracket_color =
            |syntax: &Syntax, pos: usize| syntax.styles(&(pos..pos + 1), &Palette)[0].1.color;
        for pos in [at, at + 3] {
            assert_eq!(
                bracket_color(&syntax, pos),
                Some(gpui::rgb(0x11ffaa).into())
            );
        }
        syntax.refresh(
            Some(InputEdit {
                start_byte: 0,
                old_end_byte: 2,
                new_end_byte: 0,
                start_position: Point::new(0, 0),
                old_end_position: Point::new(1, 0),
                new_end_position: Point::new(0, 0),
            }),
            &Rope::from(&source[2..]),
        );
        for pos in [at - 2, at + 1] {
            assert_eq!(
                bracket_color(&syntax, pos),
                Some(gpui::rgb(0x1144ff).into())
            );
        }
    }

    #[test]
    fn viewport_after_inline_asm_edit_and_palette_switch() {
        struct Palette(u32);
        impl HighlightStyleResolver for Palette {
            fn style(&self, name: &str) -> Option<HighlightStyle> {
                (name == "embedded").then(|| HighlightStyle {
                    color: Some(gpui::rgb(self.0).into()),
                    ..Default::default()
                })
            }
        }
        let mut syntax = Syntax {
            root: Mode::Ember,
            text: Rope::new(),
            lines: vec![],
        };
        let source = "asm fn run()\n{\n; 界 }\nmov A, 2\n}\nfn next() {}";
        let text = Rope::from(source);
        syntax.refresh(None, &text);
        assert_eq!(syntax.fold_ranges(&text), [FoldRange::new(1, 4)]);
        let at = source.find("mov").unwrap();
        let visible = at + 1..at + 4;
        for color in [0x88c7ff, 0xffaa22] {
            let runs = syntax.styles(&visible, &Palette(color));
            assert_eq!(runs[0].0, at + 1..at + 3);
            assert_eq!(runs[0].1.color, Some(gpui::rgb(color).into()));
            assert_eq!(runs.last().unwrap().0.end, visible.end);
        }
        let new = Rope::from(&source[4..]);
        syntax.refresh(
            Some(InputEdit {
                start_byte: 0,
                old_end_byte: 4,
                new_end_byte: 0,
                start_position: Point::new(0, 0),
                old_end_position: Point::new(0, 4),
                new_end_position: Point::new(0, 0),
            }),
            &new,
        );
        // Outside asm the semicolon no longer hides the closing brace.
        assert_eq!(syntax.entry(3), (Mode::Ember, 0));
    }
}
