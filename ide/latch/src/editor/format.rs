//! Two-space SV indentation shared by Return and Format Document. Preserve
//! source lines (breakpoints), literal tokens, macros and comment contents.
use super::*;

#[derive(Default)]
struct Scanner {
    block_comment: bool,
    continuation: bool,
}
#[derive(Default)]
struct Nesting {
    frames: Vec<Frame>,
    pending: usize,
}
struct Frame {
    close: &'static str,
    header: bool,
}

impl Scanner {
    fn tokens<'s>(&mut self, line: &'s str) -> Vec<&'s str> {
        let mut result = vec![];
        let mut rest = line;
        let macro_line =
            self.continuation || (!self.block_comment && line.trim_start().starts_with('`'));
        self.continuation = macro_line && line.trim_end().ends_with('\\');
        if macro_line {
            return result;
        }
        while !rest.is_empty() {
            if self.block_comment {
                let Some(end) = rest.find("*/") else { break };
                self.block_comment = false;
                rest = &rest[end + 2..];
                continue;
            }
            rest = rest.trim_start();
            if rest.is_empty() || rest.starts_with("//") {
                break;
            }
            if let Some(tail) = rest.strip_prefix("/*") {
                self.block_comment = true;
                rest = tail;
                continue;
            }
            let first = rest.chars().next().unwrap();
            let len = if first == '"' {
                let mut escaped = false;
                let mut len = rest.len();
                for (i, c) in rest.char_indices().skip(1) {
                    if !escaped && c == '"' {
                        len = i + 1;
                        break;
                    }
                    escaped = !escaped && c == '\\';
                }
                len
            } else if first == '\\' {
                rest.find(char::is_whitespace).unwrap_or(rest.len())
            } else if sv_word(first) || first == '\'' {
                rest.find(|c| !sv_word(c) && c != '\'')
                    .unwrap_or(rest.len())
            } else {
                // Keep multi-character operators intact. Whitespace inside
                // similarly shaped but separate operators must not disappear.
                const OPS: &[&str] = &[
                    "<<<=", ">>>=", ">>=", "<<=", "%=", "=>", "*>", "===", "!==", "==?", "!=?",
                    "<<<", ">>>", "|->", "|=>", "<->", "->>", "->", "++", "--", "**", "<=", ">=",
                    "==", "!=", "&&", "||", "<<", ">>", "~&", "~|", "~^", "^~", "+:", "-:", "::",
                    "+=", "-=", "*=", "/=", "&=", "|=", "^=", "##", ".*", "(*", "*)",
                ];
                OPS.iter()
                    .find(|op| rest.starts_with(**op))
                    .map_or(first.len_utf8(), |op| op.len())
            };
            result.push(&rest[..len]);
            rest = &rest[len..];
        }
        result
    }
}
fn opening(token: &str) -> Option<Frame> {
    let close = match token {
        "module" | "macromodule" => "endmodule",
        "interface" => "endinterface",
        "package" => "endpackage",
        "function" => "endfunction",
        "task" => "endtask",
        "class" => "endclass",
        "program" => "endprogram",
        "property" => "endproperty",
        "sequence" => "endsequence",
        "clocking" => "endclocking",
        "begin" => "end",
        "fork" => "join",
        "case" | "casex" | "casez" => "endcase",
        "generate" => "endgenerate",
        "(" => ")",
        "[" => "]",
        "{" => "}",
        _ => return None,
    };
    Some(Frame {
        close,
        header: matches!(
            token,
            "module"
                | "macromodule"
                | "interface"
                | "function"
                | "task"
                | "package"
                | "class"
                | "program"
                | "property"
                | "sequence"
                | "clocking"
        ),
    })
}
fn closer(token: &str) -> &str {
    match token {
        "join_none" | "join_any" => "join",
        _ => token,
    }
}
impl Nesting {
    fn depth(&self) -> usize {
        self.frames.iter().filter(|f| !f.header).count().min(96)
    }
    fn next(&self) -> usize {
        (self.depth() + self.pending + usize::from(self.frames.last().is_some_and(|f| f.header)))
            .min(96)
    }
    fn line(&mut self, tokens: &[&str]) -> usize {
        let Some(&first) = tokens.first() else {
            return self.next();
        };
        let closes = self.frames.last().is_some_and(|f| f.close == closer(first));
        let indent = if closes {
            self.depth().saturating_sub(1)
        } else if first == "begin" {
            self.depth()
        } else {
            self.next()
        };
        let mut pending = 0;
        for (i, &token) in tokens.iter().enumerate() {
            if token == ";" {
                if let Some(f) = self.frames.last_mut() {
                    f.header = false;
                }
            } else if self.frames.last().is_some_and(|f| f.close == closer(token)) {
                self.frames.pop();
            } else if let Some(f) = opening(token) {
                if matches!(token, "function" | "task")
                    && tokens[..i]
                        .iter()
                        .any(|t| matches!(*t, "extern" | "pure" | "import" | "export"))
                {
                    continue;
                }
                if token == "property" && i > 0 {
                    continue;
                }
                self.frames.push(f);
            }
        }
        let last = *tokens.last().unwrap();
        if (matches!(
            first,
            "if" | "for"
                | "while"
                | "repeat"
                | "foreach"
                | "always"
                | "always_ff"
                | "always_comb"
                | "always_latch"
                | "initial"
                | "else"
        ) && matches!(
            last,
            ")" | "else" | "initial" | "always_comb" | "always_latch" | "always"
        )) || (last == ":" && self.frames.last().is_some_and(|f| f.close == "endcase"))
        {
            pending = (self.pending + 1).min(16)
        }
        self.pending = pending;
        indent
    }
}

fn binary(t: &str) -> bool {
    matches!(
        t,
        "=" | "<="
            | ">="
            | "<"
            | ">"
            | "=="
            | "!="
            | "==="
            | "!=="
            | "==?"
            | "!=?"
            | "&&"
            | "||"
            | "+"
            | "-"
            | "*"
            | "/"
            | "%"
            | "&"
            | "|"
            | "^"
            | "<<"
            | ">>"
            | "<<<"
            | ">>>"
            | "?"
            | "*="
            | "%="
            | "<<="
            | ">>="
            | "<<<="
            | ">>>="
            | "+="
            | "-="
            | "|="
            | "&="
            | "^="
            | "/="
            | "+:"
            | "-:"
    )
}

fn spaced(line: &str, tokens: &[&str]) -> String {
    let trimmed = line.trim_start_matches([' ', '\t']);
    if tokens.is_empty()
        || trimmed.contains(['`', '\\'])
        || trimmed.contains("/*")
        || trimmed.contains("*/")
        || trimmed.contains("(*")
        || trimmed.contains("*)")
        || trimmed.contains("&&&")
        // A question mark in a based number is a wildcard digit, not a ternary.
        || (trimmed.contains('?') && trimmed.contains(char::from(39)))
        || trimmed.as_bytes().windows(3).any(|s| {
            s[0].is_ascii_digit() && matches!(s[1], b'e' | b'E') && matches!(s[2], b'+' | b'-')
        })
    {
        return trimmed.to_string();
    }
    let mut out = String::new();
    let mut end = 0;
    let mut unary = false;
    let mut ternary = 0usize;
    let mut after_colon = false;
    let mut brackets = 0usize;
    for (i, &token) in tokens.iter().enumerate() {
        let pos = token.as_ptr() as usize - line.as_ptr() as usize;
        let prev = if i == 0 { "" } else { tokens[i - 1] };
        if token == "[" {
            brackets += 1;
        }
        if token == "]" {
            brackets = brackets.saturating_sub(1);
        }
        if token == "?" && brackets == 0 {
            ternary += 1;
        }
        let colon = brackets == 0 && token == ":";
        let is_unary = matches!(token, "+" | "-" | "&" | "|" | "^" | "*")
            && (binary(prev)
                || matches!(
                    prev,
                    "" | "(" | "[" | "{" | ":" | "," | "!" | "~" | "return"
                ));
        if i > 0 {
            let space = if matches!(token, "," | ";" | ")" | "]" | "}")
                || matches!(prev, "(" | "[" | "{")
            {
                false
            } else if after_colon
                || (colon && ternary > 0)
                || matches!(
                    prev,
                    "," | ";"
                        | "if"
                        | "while"
                        | "for"
                        | "case"
                        | "casez"
                        | "casex"
                        | "repeat"
                        | "foreach"
                        | "return"
                )
                || (prev == ")" && token == "begin")
                || binary(prev) && !unary
                || binary(token) && !is_unary
            {
                true
            } else {
                end != pos
            };
            if space {
                out.push(' ');
            }
        }
        out.push_str(token);
        if colon {
            ternary = ternary.saturating_sub(1);
        }
        after_colon = colon;
        unary = is_unary;
        end = pos + token.len();
    }
    if let Some(comment) = line[end..].trim_start().strip_prefix("//") {
        out.push_str("  //");
        out.push_str(comment);
    }
    out
}

pub(super) fn formatted(text: &str) -> String {
    let mut scanner = Scanner::default();
    let mut nesting = Nesting::default();
    let mut result = String::with_capacity(text.len());
    for row in text.split_inclusive('\n') {
        let line = row.trim_end_matches(['\r', '\n']);
        let preserve =
            scanner.block_comment || scanner.continuation || line.trim_start().starts_with('`');
        let tokens = scanner.tokens(line);
        let level = nesting.line(&tokens);
        if preserve {
            result.push_str(line)
        } else if !line.trim().is_empty() {
            result.push_str(&"  ".repeat(level));
            result.push_str(&spaced(line, &tokens));
        }
        result.push_str(&row[line.len()..]);
    }
    result
}

fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

impl Buffer {
    pub(super) fn newline(&mut self) {
        let mut r = self.caret.range();
        let mut scanner = Scanner::default();
        let mut nesting = Nesting::default();
        let prefix = &self.text[..r.start];
        let current = prefix.rsplit('\n').next().unwrap();
        let mut current_level = 0;
        let mut dedent = false;
        for line in prefix.split('\n') {
            let tokens = scanner.tokens(line);
            dedent = nesting
                .frames
                .last()
                .is_some_and(|f| tokens.first().is_some_and(|t| f.close == closer(t)));
            current_level = nesting.line(&tokens);
        }
        let after = self.text[r.end..].split('\n').next().unwrap();
        let target = after.trim_start_matches([' ', '\t']);
        let close = nesting.frames.last().is_some_and(|f| {
            target
                .strip_prefix(f.close)
                .is_some_and(|s| f.close.len() == 1 || !s.starts_with(sv_word))
        });
        let leading = &current[..current.len() - current.trim_start_matches([' ', '\t']).len()];
        let desired = nesting.next();
        let newline = eol(&self.text);
        let indent =
            if !dedent && !leading.is_empty() && (scanner.block_comment || scanner.continuation) {
                leading.to_owned()
            } else if !dedent
                && !leading.is_empty()
                && desired >= current_level
                && leading.len() >= current_level * 2
            {
                format!("{leading}{}", "  ".repeat(desired - current_level))
            } else {
                "  ".repeat(desired)
            };
        let inside = format!("{newline}{indent}");
        let mut insert = inside.clone();
        if close {
            r.end += after.len() - target.len();
            let closing = format!(
                "{newline}{}",
                "  ".repeat(nesting.depth().saturating_sub(1))
            );
            if current.trim().is_empty() {
                insert = closing
            } else {
                insert.push_str(&closing)
            }
        }
        let mut caret = r.start + insert.len().min(inside.len());
        if dedent && leading.len() > current_level * 2 {
            r.start -= current.len();
            insert.insert_str(
                0,
                &format!(
                    "{}{}",
                    "  ".repeat(current_level),
                    &current[leading.len()..]
                ),
            );
            caret -= leading.len() - current_level * 2;
        }
        self.edit(r, &insert, Caret::at(caret));
    }
    pub(super) fn reformat(&mut self) -> bool {
        let output = formatted(&self.text);
        if output == self.text {
            return false;
        }
        // Preserve caret and selection on the same source tokens even after
        // alignment and indentation have changed.
        let remap = |offset: usize| {
            let count = self.text[..offset]
                .chars()
                .filter(|c| !c.is_whitespace())
                .count();
            let next = self.text[offset..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace());
            if next {
                output
                    .char_indices()
                    .filter(|(_, c)| !c.is_whitespace())
                    .nth(count)
                    .map_or(output.len(), |(n, _)| n)
            } else if count == 0 {
                0
            } else {
                output
                    .char_indices()
                    .filter(|(_, c)| !c.is_whitespace())
                    .nth(count - 1)
                    .map_or(output.len(), |(n, c)| n + c.len_utf8())
            }
        };
        let after = Caret {
            head: remap(self.caret.head),
            anchor: remap(self.caret.anchor),
        };
        self.edit(0..self.text.len(), &output, after);
        true
    }
}

impl Editor {
    pub fn format(&mut self, cx: &mut Context<Self>) {
        if self.buf.reformat() {
            self.changed(cx);
        }
    }
}
