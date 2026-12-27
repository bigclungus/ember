//! Editing gestures shared by the native and browser source panes.
use super::*;

/// GPUI already handles empty pairs, skipping closers, deletion and IME
/// composition. Only intercept a typed opener with actual text selected.
pub(super) fn wrap_selection(
    editor: Entity<EditorState>,
) -> impl Fn(&KeyDownEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        // Use the character produced by the layout, including Shift and AltGr.
        if mods.platform || (mods.control && !mods.alt) || mods.function {
            return;
        }
        let (open, close) = match key.key_char.as_deref() {
            Some("[") => ('[', ']'),
            Some("(") => ('(', ')'),
            Some("{") => ('{', '}'),
            Some("\"") => ('"', '"'),
            Some("'") => ('\'', '\''),
            Some("`") => ('`', '`'),
            _ => return,
        };
        let state = editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || !state.is_editable()
            || state.is_composing()
        {
            return;
        }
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
