use super::*;

fn matching(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' => '"',
        _ => return None,
    })
}
impl Buffer {
    fn literal_context(&self, pos: usize) -> bool {
        if pos == 0 {
            return false;
        }
        let Some(mut node) = self.leaf(pos - 1) else {
            return false;
        };
        loop {
            match node.kind() {
                "one_line_comment" => return true,
                "block_comment" => {
                    return node.end_byte() > pos || !self.text[..pos].ends_with("*/");
                }
                "quoted_string" | "string_literal" => return node.end_byte() > pos,
                _ => {}
            }
            let Some(parent) = node.parent() else {
                return false;
            };
            node = parent;
        }
    }
    /// Returns Some(true) for a paired edit, Some(false) for overtyping a
    /// closer, None for ordinary text. A single quote is part of SV values.
    pub(super) fn pair(&mut self, r: Range<usize>, ch: char) -> Option<bool> {
        let before = &self.text[..r.start];
        let next = self.text[r.end..].chars().next();
        let escaped =
            ch == '"' && before.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
        if escaped {
            return None;
        }
        if r.is_empty()
            && !self.literal_context(r.start)
            && next == Some(ch)
            && matches!(ch, ')' | ']' | '}')
        {
            self.caret = Caret::at(r.start + 1);
            return Some(false);
        }
        let close = matching(ch)?;
        if r.is_empty() && ch == '"' && next == Some(ch) && self.literal_context(r.start) {
            self.caret = Caret::at(r.start + 1);
            return Some(false);
        }
        if r.is_empty() && (self.literal_context(r.start) || next.is_some_and(sv_word)) {
            return None;
        }
        let mut value = String::new();
        value.push(ch);
        value.push_str(&self.text[r.clone()]);
        value.push(close);
        let caret = if r.is_empty() {
            Caret::at(r.start + 1)
        } else if self.caret.head < self.caret.anchor {
            Caret {
                anchor: r.end + 1,
                head: r.start + 1,
            }
        } else {
            Caret {
                anchor: r.start + 1,
                head: r.end + 1,
            }
        };
        self.edit(r, &value, caret);
        Some(true)
    }
    pub(super) fn smart_backspace(&self, pos: usize) -> Option<Range<usize>> {
        let line = &self.text[self.starts[self.row(pos)]..pos];
        if let Some(left) = line.chars().next_back()
            && let Some(close) = matching(left)
            && self.text[pos..].starts_with(close)
            && (left == '"' || !self.literal_context(pos))
        {
            return Some(pos - 1..pos + 1);
        }
        if line.ends_with("  ") && line.trim().is_empty() && line.len().is_multiple_of(2) {
            return Some(pos - 2..pos);
        }
        None
    }
    /// Match only syntax delimiters. Parentheses inside comments or strings
    /// are not part of the surrounding expression.
    pub(super) fn matching_brackets(&self) -> Option<[usize; 2]> {
        let pos = self.caret.head;
        if !self.caret.range().is_empty() {
            return None;
        }
        let bytes = self.text.as_bytes();
        let i = [Some(pos), pos.checked_sub(1)]
            .into_iter()
            .flatten()
            .find(|&i| {
                bytes.get(i).is_some_and(|b| b"()[]{}".contains(b)) && !self.in_literal(i)
            })?;
        let c = bytes[i];
        let j = b"()[]{}".iter().position(|&x| x == c)?;
        let other = b"()[]{}"[j ^ 1];
        let forward = j % 2 == 0;
        let mut depth = 0;
        for step in 1..=65536 {
            let offset = if forward {
                i + step
            } else {
                i.checked_sub(step)?
            };
            let ch = *bytes.get(offset)?;
            if (ch == c || ch == other) && !self.in_literal(offset) {
                if ch == c {
                    depth += 1
                } else if depth == 0 {
                    return Some([i, offset]);
                } else {
                    depth -= 1
                }
            }
        }
        None
    }
}
