pub(crate) fn changed_span(old: &str, next: &str) -> (usize, usize, usize) {
    let prefix: usize = old
        .chars()
        .zip(next.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(next[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    (prefix, old.len() - suffix, suffix)
}

// GPUI selections are byte ranges. Keep both ends anchored to unaffected text
// when another peer inserts or deletes content above the visible selection.
pub(crate) fn map_selection(
    old: &str,
    next: &str,
    range: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let (start, end, suffix) = changed_span(old, next);
    let map = |offset: usize| {
        if offset <= start {
            offset
        } else if offset >= end {
            next.len().saturating_sub(old.len().saturating_sub(offset))
        } else {
            next.len() - suffix
        }
    };
    map(range.start)..map(range.end)
}

#[cfg(test)]
mod tests {
    use super::map_selection;
    #[test]
    fn remote_edit_keeps_multibyte_selection() {
        assert_eq!(map_selection("hi 😀", "abc hi 😀", 3..7), 7..11);
        assert_eq!(map_selection("abc hi 😀", "hi 😀", 7..11), 3..7);
    }
}
