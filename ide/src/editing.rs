//! Editing gestures shared by the native and browser source panes.
use super::*;

/// Apply a line toggle as one text change. Remap both ends of each
/// selection through the edits, including reversed and secondary cursors.
fn toggle_comments(
    state: &mut EditorState,
    marker: &str,
    window: &mut Window,
    cx: &mut Context<EditorState>,
) {
    let mut selections = state.selections();
    let text = state.text();
    let mut rows = BTreeSet::new();
    for (range, _) in &selections {
        let first = text.offset_to_point(range.start).row;
        let end = text.offset_to_point(range.end);
        // Selecting to column zero doesn't include that next line.
        let last = if end.row > first && end.column == 0 {
            end.row - 1
        } else {
            end.row
        };
        rows.extend(first..=last);
    }
    let mut edits = Vec::new();
    for &row in &rows {
        let line = text.slice_line(row).to_string();
        let code = line.trim_start_matches([' ', '\t']);
        if rows.len() > 1 && code.trim().is_empty() {
            continue;
        }
        let at = text.line_start_offset(row) + line.len() - code.len();
        let width = code
            .strip_prefix(marker)
            .map_or(0, |tail| marker.len() + usize::from(tail.starts_with(' ')));
        edits.push((at, width));
    }
    let Some(&(start, _)) = edits.first() else {
        return;
    };
    // Mixed selections gain one prefix everywhere, so toggling again
    // restores any lines that already contained comments.
    let remove = edits.iter().all(|&(_, width)| width != 0);
    let mut from = start;
    let mut replacement = String::new();
    let mut offsets = Vec::with_capacity(edits.len());
    for (at, width) in edits {
        replacement.push_str(&text.slice(from..at).to_string());
        from = at;
        if remove {
            from += width;
        } else {
            replacement.push_str(marker);
            replacement.push(' ');
        }
        offsets.push((at, from, start + replacement.len()));
    }
    let remap = |offset: usize| {
        let count = offsets.partition_point(|&(at, _, _)| at <= offset);
        if count == 0 {
            return offset;
        }
        let (_, old_end, new_end) = offsets[count - 1];
        new_end + offset.saturating_sub(old_end)
    };
    for (range, _) in &mut selections {
        *range = remap(range.start)..remap(range.end);
    }
    state.begin_undo_group();
    state.set_selected_range(start..from, cx);
    state.replace(replacement, window, cx);
    state.set_selections(selections, cx);
    state.end_undo_group();
}

pub(super) fn source_key(
    editor: Entity<EditorState>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        let comment = key.key == "/"
            && (mods.platform ^ mods.control)
            && !mods.shift
            && !mods.alt
            && !mods.function;
        // Use the character produced by the layout, including Shift and AltGr.
        if !comment && (mods.platform || (mods.control && !mods.alt) || mods.function) {
            return;
        }
        let state = editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || !state.is_editable()
            || state.is_composing()
        {
            return;
        }
        if comment {
            let marker = match state.language_name().as_ref() {
                "ember" | "typescript" => "//",
                "emberasm" => ";",
                "toml" => "#",
                _ => return,
            };
            editor.update(cx, |state, cx| toggle_comments(state, marker, window, cx));
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // Leave empty pairs, skipping closers, deletion and IME to GPUI.
        let (open, close) = match key.key_char.as_deref() {
            Some("[") => ('[', ']'),
            Some("(") => ('(', ')'),
            Some("{") => ('{', '}'),
            Some("\"") => ('"', '"'),
            Some("'") => ('\'', '\''),
            Some("`") => ('`', '`'),
            _ => return,
        };
        let mut selections = state.selections();
        if selections.iter().all(|(range, _)| range.is_empty()) {
            return;
        }
        editor.update(cx, |state, cx| {
            // Selection zero is active, wherever it lands in document order.
            // Work backwards so each replacement uses its original byte range.
            let mut order: Vec<_> = (0..selections.len()).collect();
            order.sort_unstable_by_key(|&i| selections[i].0.start);
            state.begin_undo_group();
            for (rank, i) in order.into_iter().enumerate().rev() {
                let (range, _) = &mut selections[i];
                let wrapped = format!("{open}{}{close}", state.text().slice(range.clone()));
                state.set_selected_range(range.clone(), cx);
                state.replace(wrapped, window, cx);
                // Keep the content selected and preserve anchor direction.
                let shift = rank * (open.len_utf8() + close.len_utf8()) + open.len_utf8();
                range.start += shift;
                range.end += shift;
            }
            state.set_selections(selections, cx);
            state.end_undo_group();
        });
        window.prevent_default();
        cx.stop_propagation();
    }
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn comment_toggle_tracks_indents_blank_lines_and_selection_end(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let source = "  α\n\n\t// β\ngamma";
    let end = source.find("gamma").unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut project = Project::from_files(
            "Comments",
            Files::from([
                ("main.mbr".into(), source.into()),
                ("code.asm".into(), "  HALT".into()),
            ]),
        );
        project.guest = true;
        Ide::with_project(project, "Ready".into(), w, cx)
    });
    let editor = cx.read(|cx| ide.read(cx).current().unwrap().clone());
    cx.update(|w, cx| {
        editor.update(cx, |state, cx| {
            state.focus(w, cx);
            state.set_selected_range_with_direction(2..end, true, cx);
        })
    });
    let toggle = if cfg!(target_os = "macos") {
        "cmd-/"
    } else {
        "ctrl-/"
    };
    cx.simulate_keystrokes(toggle);
    cx.read(|cx| {
        assert_eq!(editor.read(cx).value(), "  // α\n\n\t// // β\ngamma");
        assert_eq!(editor.read(cx).selections(), [(5..end + 6, true)]);
    });
    cx.simulate_keystrokes(toggle);
    cx.read(|cx| {
        assert_eq!(editor.read(cx).value(), source);
        assert_eq!(editor.read(cx).selections(), [(2..end, true)]);
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.open("code.asm", None, w, cx);
            s.current()
                .unwrap()
                .update(cx, |ed, cx| ed.set_selected_range(4..4, cx));
        })
    });
    cx.simulate_keystrokes(toggle);
    cx.read(|cx| {
        let ed = ide.read(cx).current().unwrap().read(cx);
        assert_eq!(ed.value(), "  ; HALT");
        assert_eq!(ed.selected_range(), 6..6);
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.read(|cx| assert_eq!(ide.read(cx).project.files["code.asm"], "  HALT"));
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn wrapping_preserves_direction_unicode_and_other_cursors(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let source = "α\nβ + value";
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut project =
            Project::from_files("Wrap", Files::from([("main.mbr".into(), source.into())]));
        project.guest = true;
        Ide::with_project(project, "Ready".into(), w, cx)
    });
    let editor = cx.read(|cx| ide.read(cx).current().unwrap().clone());
    let selected = vec![(8..13, true), (0..5, false)];
    cx.update(|w, cx| {
        editor.update(cx, |state, cx| {
            state.focus(w, cx);
            state.set_selections(selected.clone(), cx);
        });
    });
    cx.simulate_keystrokes("[");
    let wrapped = vec![(11..16, true), (1..6, false)];
    cx.read(|cx| {
        assert_eq!(ide.read(cx).project.files["main.mbr"], "[α\nβ] + [value]");
        assert_eq!(editor.read(cx).selections(), wrapped);
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    cx.read(|cx| {
        assert_eq!(editor.read(cx).value(), source);
        assert_eq!(editor.read(cx).selections(), selected);
    });
    cx.simulate_keystrokes("( \"");
    cx.read(|cx| assert_eq!(editor.read(cx).value(), "(\"α\nβ\") + (\"value\")"));
}
