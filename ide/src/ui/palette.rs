use super::*;

#[cfg(not(target_family = "wasm"))]
fn mark(action: &Action) -> Div {
    use Action::*;
    let icon = match action {
        Open(p) | Entry(p) => return file_mark(p),
        Jump(l) => return file_mark(&l.path),
        Folder | Switch(_) | Ask(Prompt::Workspace) => "folder-opened",
        Import | Zip => "file-zip",
        Ask(Prompt::New) => "new-file",
        Ask(Prompt::NewFolder | Prompt::NewWorkspace) => "new-folder",
        RefreshFolder | ReloadFile => "refresh",
        Ask(Prompt::Fork) => "repo-forked",
        Ask(Prompt::Search | Prompt::Open) => "search",
        Ask(Prompt::Rename) => "edit",
        Save | CopyAssembly => "save",
        SaveAll => "save-all",
        Delete => "trash",
        Close => "close",
        Run => "play",
        Debug => "debug-alt",
        Build => "tools",
        Tests => "beaker",
        Help | Docs => "book",
        Value => "symbol-variable",
        Split => "split-horizontal",
        Stop => "debug-stop",
        Pause => "debug-pause",
        Breakpoint => "debug-breakpoint",
        Step(_) => "debug-step-over",
        Chat => "comment-discussion",
        Panel(super::Panel::Board) | Device(_) | Ask(Prompt::Device) => "circuit-board",
        Panel(super::Panel::Share) => "organization",
        Panel(_) => "layout-panel",
        UpdateDeps | CheckUpdate => "cloud-download",
        ToggleActivityBar => "layout-activitybar-left",
        ToggleExplorer => "files",
        ToggleInspector => "chip",
        Preferences => "settings-gear",
        Quit => "sign-out",
        _ => "chevron-right",
    };
    glyph(icon, 15., MUTED)
}

#[cfg(target_family = "wasm")]
fn mark(action: &Action) -> Div {
    match action {
        Action::Open(p) | Action::Entry(p) => file_mark(p),
        Action::Jump(at) => file_mark(&at.path),
        _ => glyph(action.icon(), 15., MUTED),
    }
}

impl Ide {
    pub(super) fn palette(&self, p: Prompt, cx: &mut Cx) -> Div {
        let choices = self.choices(cx);
        let mut popup = col()
            .w(px(570.))
            .bg(rgb(BASE))
            .border_1()
            .border_color(rgb(0x3c4659))
            .rounded_lg()
            .occlude()
            .shadow_lg()
            .p_2()
            .gap(px(2.))
            .on_mouse_down_out(cx.listener(|s, _, w, cx| s.dismiss(w, cx)))
            .child(
                row()
                    .px_1()
                    .gap_2()
                    .mb_1()
                    .h(px(25.))
                    .child(glyph(if p.list() { "search" } else { "edit" }, 15., ORANGE))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.title()),
                    )
                    .child(hit("cancel", cx, |s, w, cx| s.dismiss(w, cx)).child(keycap("Esc"))),
            )
            .child(div().mb_1().child(Input::new(&self.query)));
        if !p.list() {
            popup = popup.child(row().justify_end().mt_1().child(command(
                "submit",
                "check",
                "Confirm",
                cx,
                |s, w, cx| s.submit(w, cx),
            )));
        } else if choices.is_empty() {
            let empty = if p == Prompt::Search && self.query.read(cx).value().is_empty() {
                "Type to search project files"
            } else {
                "No matches"
            };
            popup = popup.child(row().px_2().py_3().text_color(rgb(MUTED)).child(empty));
        } else {
            let total = choices.len();
            let start = self.choice.saturating_sub(7).min(total.saturating_sub(10));
            for (i, (text, a)) in choices.into_iter().enumerate().skip(start).take(10) {
                let selected = i == self.choice;
                let icon = mark(&a);
                let (label, binding) = if matches!(p, Prompt::Commands | Prompt::Files) {
                    text.split_once("  ·  ")
                        .map(|(l, k)| (l, Some(k)))
                        .unwrap_or((&text, None))
                } else {
                    (text.as_str(), None)
                };
                let shortcut = if cfg!(target_os = "macos") {
                    binding.map(|s| s.replace("Ctrl", "⌘"))
                } else {
                    binding.map(str::to_owned)
                };
                popup = popup.child(
                    hit(format!("choice-{i}"), cx, move |s, w, cx| {
                        s.dismiss(w, cx);
                        s.act(a.clone(), w, cx);
                    })
                    .h(px(30.))
                    .px_2()
                    .gap(px(9.))
                    .rounded(px(4.))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .when(selected, |b| b.bg(rgb(ACTIVE)))
                    .child(icon)
                    .child(div().flex_1().truncate().child(label.to_owned()))
                    .when_some(shortcut, |b, k| b.child(keycap(k)))
                    .when(selected, |b| {
                        b.child(glyph("arrow-small-right", 16., ORANGE))
                    }),
                );
            }
            popup = popup.child(
                row()
                    .mt_1()
                    .pt_2()
                    .px_1()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(keycap("↑"))
                    .child(keycap("↓"))
                    .child("Navigate")
                    .child(rule())
                    .child(keycap("Enter"))
                    .child("Select")
                    .child(div().flex_1())
                    .child(format!("{} / {total}", self.choice + 1)),
            );
        }
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .pt(px(60.))
            .bg(rgba(0x05080d80))
            .child(popup)
    }
}
