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
        History => "history",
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
        ToggleInspector | Rtl | Lab | Firmware | UartFirmware => "chip",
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
    pub(crate) fn select_choice(&mut self, index: usize) {
        self.choice = index;
        self.palette_scroll.scroll_to_item(index);
    }

    pub(super) fn palette(&self, p: Prompt, w: &Window, cx: &mut Cx) -> Div {
        let (width, height) = content_size(w);
        let compact = width < 590.;
        let top = if compact || height < 500. { 8. } else { 60. };
        let choices = self.choices(cx);
        let mut popup = col()
            .w(px((width - 20.).clamp(0., 570.)))
            .max_h(px((height - top - 8.).max(0.)))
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
                    .flex_none()
                    .min_h(px(if compact { 34. } else { 25. }))
                    .child(glyph(if p.list() { "search" } else { "edit" }, 15., ORANGE))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(p.title()),
                    )
                    .child(
                        hit("cancel", cx, |s, w, cx| s.dismiss(w, cx))
                            .when(compact, |b| {
                                b.size(px(34.))
                                    .justify_center()
                                    .child(glyph("close", 17., TEXT))
                            })
                            .when(!compact, |b| b.child(keycap("Esc"))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .mb_1()
                    .child(Input::new(&self.query)),
            );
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
            // Keep all matches reachable by touch. Only move the viewport on a
            // keyboard selection or query change, never while the user pans.
            let row_height = if compact { 38. } else { 30. };
            let mut results = col()
                .id("palette-results")
                .track_scroll(&self.palette_scroll)
                .max_h(px(10. * row_height + 9. * 2.))
                .min_h_0()
                .overflow_y_scroll()
                .gap(px(2.));
            for (i, (text, a)) in choices.into_iter().enumerate() {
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
                results = results.child(
                    hit(format!("choice-{i}"), cx, move |s, w, cx| {
                        s.dismiss(w, cx);
                        s.act(a.clone(), w, cx);
                    })
                    .w_full()
                    .min_w_0()
                    .h(px(row_height))
                    .px_2()
                    .gap(px(9.))
                    .rounded(px(4.))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .when(selected, |b| b.bg(rgb(ACTIVE)))
                    .child(icon)
                    .child(div().flex_1().min_w_0().truncate().child(label.to_owned()))
                    .when_some(shortcut.filter(|_| !compact), |b, k| b.child(keycap(k)))
                    .when(selected, |b| {
                        b.child(glyph("arrow-small-right", 16., ORANGE))
                    }),
                );
            }
            popup = popup.child(results).child(
                row()
                    .flex_none()
                    .mt_1()
                    .pt_2()
                    .px_1()
                    .gap_1()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .when(!compact, |b| {
                        b.child(keycap("↑"))
                            .child(keycap("↓"))
                            .child("Navigate")
                            .child(rule())
                            .child(keycap("Enter"))
                            .child("Select")
                    })
                    .child(div().flex_1())
                    .child(format!("{} / {total}", self.choice + 1)),
            );
        }
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .pt(px(top))
            .bg(backdrop(0x80))
            .child(popup)
    }
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn palette_fits_a_phone_and_scrolls_to_later_matches(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let files = Files::from([("main.mbr".into(), "fn main() {}".into())]);
        let mut p = Project::from_files("Palette", files);
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    cx.simulate_resize(size(px(320.), px(400.)));
    cx.update(|w, cx| ide.update(cx, |s, cx| s.ask(Prompt::Commands, "", w, cx)));
    let results = cx.read(|cx| ide.read(cx).palette_scroll.clone());
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
    };
    draw(cx);
    let bounds = results.bounds();
    assert!(bounds.left() >= px(10.) && bounds.right() <= px(310.));
    assert!(bounds.bottom() < px(400.) && bounds.size.height > px(0.));
    assert_eq!(results.max_offset().x, px(0.));
    assert!(results.max_offset().y > px(0.));
    cx.update(|_, cx| ide.update(cx, |s, _| s.select_choice(12)));
    draw(cx);
    assert!(results.offset().y < px(0.));
    cx.update(|w, cx| ide.update(cx, |s, cx| s.ask(Prompt::Commands, "", w, cx)));
    draw(cx);
    assert_eq!(results.offset().y, px(0.));
}
