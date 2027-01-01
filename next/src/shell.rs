//! Browser window chrome for the shared GPUI workbench.
use super::*;

const COMPACT_WIDTH: f32 = 640.;

impl Ide {
    // Run and Step request a dock by default. On a phone only an explicit
    // toggle should cover the editor, including when a program is paused.
    pub(crate) fn toggle_inspector(&mut self, w: &mut Window, cx: &mut Cx) {
        let chat = self.chat_open;
        if chat {
            self.close_chat(w, cx);
        }
        self.panel_expanded = false;
        if content_size(w).0 <= COMPACT_WIDTH {
            self.dragging = None;
            self.inspector_expanded = !self.inspector_expanded;
            if self.inspector_expanded {
                self.focus.focus(w, cx);
            } else {
                self.dismiss(w, cx);
            }
        } else {
            self.inspector = chat || !self.inspector;
        }
    }

    pub(crate) fn edit_history(&mut self, redo: bool, w: &mut Window, cx: &mut Cx) {
        use gpui_component::input::{Redo, Undo};
        if self.history.visible() {
            return;
        }
        // A shared file uses the local participant's Yjs undo stack. GPUI
        // still owns undo for ordinary files and focused fields like Search.
        if self.prompt.is_none()
            && self
                .current()
                .is_some_and(|ed| ed.focus_handle(cx).is_focused(w))
            && host(if redo { "redo" } else { "undo" }, &self.project.active) == "yes"
        {
            return;
        }
        if redo {
            w.dispatch_action(Box::new(Redo), cx);
        } else {
            w.dispatch_action(Box::new(Undo), cx);
        }
    }
    fn edit_buttons(&self, cx: &mut Cx) -> Div {
        let mut buttons = row().flex_none().gap_1();
        for (id, label, redo) in [("undo", "Undo", false), ("redo", "Redo", true)] {
            buttons = buttons.child(
                tool(id, id, label, cx, move |s, w, cx| {
                    if let Some(editor) = s.current() {
                        editor.focus_handle(cx).focus(w, cx);
                        s.edit_history(redo, w, cx);
                    }
                })
                .size(px(40.)),
            );
        }
        buttons
    }
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.history.visible() {
            self.history_key(event, w, cx);
            return;
        }
        let key = &event.keystroke;
        if self.capturing_keyboard(w) && self.prompt.is_none() {
            self.device_key(key, false, event.is_held, cx);
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        let cmd = key.modifiers.control || key.modifiers.platform;
        let shift = key.modifiers.shift;
        if self.explorer_expanded && self.prompt.is_none() && key.key == "escape" {
            self.toggle_explorer(w, cx);
        } else if self.inspector_expanded && self.prompt.is_none() && key.key == "escape" {
            self.toggle_inspector(w, cx);
        } else if self.panel_expanded && self.prompt.is_none() && key.key == "escape" {
            self.toggle_panel_size(w, cx);
        } else if self.prompt.is_some() {
            match key.key.as_str() {
                "escape" => self.dismiss(w, cx),
                "up" => self.select_choice(self.choice.saturating_sub(1)),
                "down" => self
                    .select_choice((self.choice + 1).min(self.choices(cx).len().saturating_sub(1))),
                "enter" => self.submit(w, cx),
                _ => return,
            }
        } else {
            use Action::*;
            let a = match key.key.as_str() {
                "z" | "y" if cmd => {
                    self.edit_history(shift || key.key == "y", w, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                "i" if cmd => Chat,
                "f1" => Ask(Prompt::Commands),
                "f5" if shift => Stop,
                "f5" => Run,
                "f9" => {
                    if !self.project.active.is_empty() {
                        self.toggle(self.project.active.clone(), self.source_line, cx)
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                "f10" => StepOver,
                "f11" if shift => StepOut,
                "f11" => StepInto,
                "f12" => Definition,
                "p" if cmd && shift => Ask(Prompt::Commands),
                "p" if cmd => Ask(Prompt::Open),
                "n" if cmd && shift => Ask(Prompt::NewFolder),
                "n" if cmd => Ask(Prompt::New),
                "o" if cmd => Folder,
                "g" if cmd => Ask(Prompt::Line),
                "s" if cmd => Save,
                "j" if cmd => Panel,
                "b" if cmd && shift => Build,
                "b" if cmd => Explorer,
                "f" if cmd && shift => Ask(Prompt::Search),
                "," if cmd => Ask(Prompt::Theme),
                _ => return,
            };
            self.act(a, w, cx);
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
    fn cpu_space(&self, w: &Window) -> f32 {
        if self.chat_open {
            return 0.;
        }
        if self.inspector && content_size(w).0 > COMPACT_WIDTH {
            self.cpu_width.min((content_size(w).0 * 0.38).max(252.))
        } else {
            0.
        }
    }
    fn right_space(&self, w: &Window) -> f32 {
        if self.chat_open {
            if content_size(w).0 < 730. {
                content_size(w).0
            } else {
                self.chat_width.min(content_size(w).0 * 0.5)
            }
        } else {
            self.cpu_space(w)
        }
    }
    fn files_budget(&self, w: &Window) -> f32 {
        // Keep the Explorer breakpoint stable. Hiding the rail should give the
        // editor more space, never bring back a collapsed file tree.
        content_size(w).0 - self.right_space(w) - RAIL - 386.
    }
    pub(crate) fn toggle_explorer(&mut self, w: &mut Window, cx: &mut Cx) {
        self.panel_expanded = false;
        if self.files_budget(w) >= 182. {
            self.explorer = !self.explorer;
        } else {
            self.explorer_expanded = !self.explorer_expanded;
            if self.explorer_expanded {
                self.dragging = None;
                self.focus.focus(w, cx);
            } else {
                self.dismiss(w, cx);
            }
        }
        cx.notify();
    }
    fn available_files(&self, w: &Window) -> f32 {
        let budget = self.files_budget(w);
        if self.explorer && budget >= 182. {
            self.explorer_width.min(budget)
        } else {
            0.
        }
    }
    pub(crate) fn center_width(&self, w: &Window) -> f32 {
        (content_size(w).0 - self.available_files(w) - self.right_space(w) - self.rail_width() - 6.)
            .max(0.)
    }
    fn header(&self, w: &Window, cx: &mut Cx) -> Div {
        let width = content_size(w).0;
        let running = matches!(self.job, Some("run" | "continue"));
        let compact = width <= COMPACT_WIDTH;
        let touch_target = |b: Stateful<Div>| b.when(compact, |b| b.size(px(40.)).justify_center());
        let bar = row()
            .h(px(if compact { 48. } else { 46. }))
            .w_full()
            .flex_none()
            .border_b_1()
            .border_color(rgb(EDGE));
        let strip = row()
            .id("header-scroll")
            .overflow_x_scroll()
            .h_full()
            .flex_1()
            .min_w_0()
            .pr_3()
            .gap_2();
        let inspector = shortcut(
            "toggle-cpu",
            "layout-sidebar-right",
            "Toggle CPU inspector",
            Action::Inspector,
            cx,
        )
        .when(self.inspector_expanded || self.cpu_space(w) > 0., |b| {
            b.bg(rgb(ACTIVE))
        });
        let navigation = row()
            .flex_none()
            .gap_2()
            .child(touch_target(shortcut(
                "more",
                "list-selection",
                "Command palette  ·  F1",
                Action::Ask(Prompt::Commands),
                cx,
            )))
            .child(touch_target(shortcut(
                "toggle-panel",
                "layout-panel",
                "Toggle panel",
                Action::Panel,
                cx,
            )));
        let mut tools = row().flex_none().gap_1();
        for (id, label, key, a) in [
            ("build", "Build", "Build  ·  Ctrl Shift B", Action::Build),
            ("test", "Test", "Run tests", Action::Tests),
            ("debug", "Debug", "Debug from entry", Action::Debug),
            ("step", "Step", "Step over  ·  F10", Action::StepOver),
        ] {
            if (self.paused && id == "step")
                || (self.inspector_expanded && matches!(a, Action::Build | Action::Tests))
            {
                continue;
            }
            let icon = a.icon();
            tools = tools.child(
                touch_target(
                    hit(id, cx, move |s, w, cx| s.act(a.clone(), w, cx))
                        .gap(px(6.))
                        .h(px(28.))
                        .px_2(),
                )
                .rounded(px(4.))
                .hover(|b| b.bg(rgb(HOVER)))
                .tooltip(tip(key))
                .child(glyph(icon, 15., 0xb9c6dc))
                .when(width > 1050. || (width > 750. && id == "build"), |b| {
                    b.child(label)
                }),
            );
        }
        if self.paused {
            for (id, tip, a) in [
                ("over", "Step over  ·  F10", Action::StepOver),
                ("into", "Step into  ·  F11", Action::StepInto),
                ("out", "Step out  ·  Shift F11", Action::StepOut),
                ("instruction", "Step one instruction", Action::Step),
            ] {
                tools = tools.child(touch_target(shortcut(id, a.icon(), tip, a, cx)));
            }
        }
        let playback = row()
            .flex_none()
            .gap_2()
            .when(
                self.paused || self.job.is_some_and(|job| job != "check"),
                |b| {
                    b.child(touch_target(shortcut(
                        "stop",
                        "debug-stop",
                        "Stop  ·  Shift F5",
                        Action::Stop,
                        cx,
                    )))
                },
            )
            .child(
                hit("run", cx, |s, w, cx| s.act(Action::Run, w, cx))
                    .h(px(if compact { 38. } else { 29. }))
                    .rounded(px(5.))
                    .px_3()
                    .gap(px(6.))
                    .bg(rgb(0x20433d))
                    .text_color(rgb(GREEN))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|b| b.bg(rgb(0x28564c)))
                    .tooltip(tip(if running {
                        "Pause  ·  F5"
                    } else {
                        "Run or continue  ·  F5"
                    }))
                    .child(glyph(
                        if running {
                            "debug-pause"
                        } else if self.paused {
                            "debug-continue"
                        } else {
                            "play"
                        },
                        14.,
                        GREEN,
                    ))
                    .child(if running {
                        "Pause"
                    } else if self.paused {
                        "Continue"
                    } else if project::valid_rtl(&self.project.active) {
                        "Run CPU"
                    } else {
                        "Run"
                    }),
            );
        // Keep playback in reach on phones, even when stepping adds more buttons.
        if compact {
            // Keep both sidebar toggles stationary even when stepping adds buttons.
            return bar
                .child(self.activity_button(cx).size(px(44.)))
                .child(
                    strip
                        .child(playback)
                        .when(!self.inspector_expanded, |b| b.child(self.edit_buttons(cx)))
                        .child(tools)
                        .child(rule())
                        .child(navigation),
                )
                .child(inspector.size(px(44.)));
        }
        bar.child(
            strip
                .pl_3()
                .child(logo(26.))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(17.))
                        .font_weight(FontWeight::BOLD)
                        .child("Ember"),
                )
                .child(rule())
                .child(self.activity_button(cx))
                .child(navigation.child(inspector))
                .when(host("touch", "") == "yes", |b| {
                    b.child(self.edit_buttons(cx))
                })
                .child(div().flex_1())
                .when(width > 970., |b| {
                    b.child(
                        hit("quick", cx, |s, w, cx| s.ask(Prompt::Open, "", w, cx))
                            .h(px(28.))
                            .w(px((width * 0.29).min(440.)))
                            .gap_2()
                            .px_2()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(0x353d51))
                            .bg(rgb(BASE))
                            .text_color(rgb(MUTED))
                            .hover(|b| b.border_color(rgb(FAINT)))
                            .child(glyph("search", 14., MUTED))
                            .child(div().flex_1().child("Go to file"))
                            .child(keycap("Ctrl P")),
                    )
                })
                .child(div().flex_1())
                .child(tools)
                .child(rule())
                .child(playback),
        )
    }
    fn rail(&self, files_visible: bool, cx: &mut Cx) -> Div {
        let mut rail = col()
            .items_center()
            .w(px(RAIL))
            .flex_none()
            .h_full()
            .bg(rgb(BAR))
            .py_1()
            .border_r_1()
            .border_color(rgb(EDGE));
        for (id, tip_text, action) in [
            ("files", "Explorer", Action::Explorer),
            ("sparkle", "Ember assistant  ·  Ctrl I", Action::Chat),
            ("search", "Search workspace", Action::Ask(Prompt::Search)),
            (
                "symbol-method",
                "Go to symbol",
                Action::Ask(Prompt::Symbols),
            ),
            ("beaker", "Run tests", Action::Tests),
            ("split-horizontal", "Live assembly", Action::Split),
            ("file-zip", "Download workspace ZIP", Action::Zip),
            ("circuit-board", "Configure hardware", Action::Hardware),
            ("link", "Share workspace", Action::Share),
            ("settings-gear", "Editor colors", Action::Ask(Prompt::Theme)),
        ] {
            if id == "link" {
                rail = rail.child(div().flex_1());
            }
            let on = (id == "sparkle" && self.chat_open)
                || (id == "files" && files_visible)
                || (id == "split-horizontal" && self.live);
            rail = rail.child(
                hit(id, cx, move |s, w, cx| s.act(action.clone(), w, cx))
                    .w_full()
                    .h(px(41.))
                    .justify_center()
                    .border_l_2()
                    .border_color(rgb(if on { ORANGE } else { BAR }))
                    .tooltip(tip(tip_text))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .child(glyph(id, 19., if on { TEXT } else { MUTED })),
            );
        }
        rail
    }
    pub(crate) fn toggle_panel_size(&mut self, w: &mut Window, cx: &mut Cx) {
        self.dragging = None;
        self.panel_expanded = !self.panel_expanded;
        if self.panel_expanded {
            if self.chat_open {
                self.close_chat(w, cx);
            }
            self.focus.focus(w, cx);
        } else {
            self.dismiss(w, cx);
        }
        cx.notify();
    }

    fn output_panel(&self, w: &Window, cx: &mut Cx) -> Div {
        let expanded = self.panel_expanded;
        let width = content_size(w).0;
        let compact = width <= 640. || host("touch", "") == "yes";
        let button_size = if compact { 42. } else { 28. };
        let mut tabs = row()
            .id("panel-tabs")
            .overflow_x_scroll()
            .h_full()
            .flex_1()
            .min_w_0()
            .when(!compact, |b| b.gap_2());
        let issues = if compact && self.errors.is_empty() {
            "Problems".into()
        } else {
            format!("Problems  {}", self.errors.len())
        };
        let board = self.board_active
            || matches!(self.panel, Panel::Board | Panel::Devices)
            || self.project.files.contains_key("board.toml")
            || self.project.files.contains_key("board.json");
        for (id, label, tab) in [
            ("devices", "Board".into(), Panel::Devices),
            ("output", "Output".into(), Panel::Output),
            ("problems", issues, Panel::Problems),
            ("memory", "Memory".into(), Panel::Memory),
            ("stack", "Stack".into(), Panel::Stack),
            ("setup", "Setup".into(), Panel::Board),
        ] {
            if matches!(tab, Panel::Board | Panel::Devices) && !board {
                continue;
            }
            tabs = tabs.child(
                hit(id, cx, move |s, w, cx| {
                    if tab == Panel::Board {
                        s.act(Action::Hardware, w, cx);
                    } else {
                        s.release_keyboard();
                        s.panel = tab;
                    }
                })
                .text_size(px(12.))
                .h_full()
                .px(px(if compact { 5. } else { 8. }))
                .text_color(rgb(if self.panel == tab { TEXT } else { MUTED }))
                .when(self.panel == tab, |b| {
                    b.border_b_2().border_color(rgb(ORANGE))
                })
                .child(label),
            );
        }
        // Keep both controls reachable even if the tab strip needs to scroll.
        let head = row()
            .h(px(if compact { 44. } else { 34. }))
            .px(px(if compact { 3. } else { 8. }))
            .flex_none()
            .child(tabs)
            .child(
                tool(
                    "expand-output",
                    if expanded {
                        "screen-normal"
                    } else {
                        "screen-full"
                    },
                    if expanded {
                        "Restore panel size"
                    } else {
                        "Expand panel"
                    },
                    cx,
                    |s, w, cx| s.toggle_panel_size(w, cx),
                )
                .size(px(button_size)),
            )
            .child(
                shortcut("hide-output", "close", "Hide panel", Action::Panel, cx)
                    .size(px(button_size)),
            );
        let mut body = col()
            .id("results")
            .px_3()
            .py_2()
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .gap_1()
            .text_size(px(13.))
            .font_family(MONO);
        let mut custom = None;
        if self.panel == Panel::Board {
            custom = Some(self.board(w, cx));
        } else if self.panel == Panel::Devices {
            custom = Some(self.devices(w, cx));
        } else if matches!(self.panel, Panel::Memory | Panel::Stack) {
            custom = Some(self.memory_panel(cx, width));
        } else if self.panel == Panel::Problems {
            if self.errors.is_empty() {
                body = body.child("No problems reported")
            }
            for (i, (at, msg)) in self.errors.iter().enumerate() {
                let at = at.clone();
                let label = format!("{}:{}:{}", at.path, at.line, at.col);
                body = body.child(
                    hit(format!("problem-{i}"), cx, move |s, w, cx| {
                        s.open(&at.path, Some(&at), w, cx)
                    })
                    .gap_2()
                    .min_h(px(24.))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .tooltip(tip(msg.clone()))
                    .child(glyph("error", 14., RED))
                    .when(expanded, |b| {
                        b.items_start()
                            .py_2()
                            .border_b_1()
                            .border_color(rgb(EDGE))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .gap_1()
                                    .child(div().text_color(rgb(MUTED)).child(label.clone()))
                                    .child(msg.clone()),
                            )
                    })
                    .when(!expanded, |b| {
                        b.child(div().text_color(rgb(MUTED)).child(label))
                            .child(div().flex_1().min_w_0().truncate().child(msg.clone()))
                    }),
                );
            }
        } else {
            body = body.child(output_text(0, self.output.clone(), &self.focus));
        }
        col()
            .when(expanded, |b| b.size_full())
            .when(!expanded, |b| {
                b.bg(rgb(SIDE))
                    .h(px(self.panel_height))
                    .max_h(gpui::relative(0.55))
            })
            .min_h_0()
            .flex_none()
            .child(head)
            .child(if let Some(custom) = custom {
                div().flex_1().min_h_0().child(custom).into_any_element()
            } else {
                body.into_any_element()
            })
    }
    fn footer(&self, cx: &mut Cx) -> Div {
        let storage_ok = self.storage_error.is_empty();
        row()
            .h(px(26.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_t_1()
            .border_color(rgb(EDGE))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(
                hit("issues", cx, |s, _, _| {
                    s.panel = Panel::Problems;
                })
                .gap_1()
                .child(glyph(
                    "error",
                    14.,
                    if self.errors.is_empty() { MUTED } else { RED },
                ))
                .child(self.errors.len().to_string()),
            )
            .child(rule())
            .child(div().size(px(6.)).rounded_full().bg(rgb(if !storage_ok {
                RED
            } else if self.job.is_some_and(|job| job != "check") {
                ORANGE
            } else {
                GREEN
            })))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(if storage_ok { TEXT } else { RED }))
                    .child(if !storage_ok {
                        self.storage_error.clone()
                    } else if self.has_session() && self.session_edited {
                        "Using earlier code · Stop and run to load edits".into()
                    } else {
                        self.status.clone()
                    }),
            )
            .child(
                button("share", self.share_label.clone(), cx, |s, w, cx| {
                    s.act(Action::Share, w, cx)
                })
                .text_color(rgb(ORANGE)),
            )
            .child(rule())
            .child(button(
                "cursor",
                format!("Ln {}, Col {}", self.source_line, self.source_col),
                cx,
                |s, w, cx| s.ask(Prompt::Line, "", w, cx),
            ))
            .child(rule())
            .child(glyph("save", 13., if storage_ok { GREEN } else { RED }))
            .child(if !storage_ok {
                "Unsaved"
            } else if self.guest {
                "Guest"
            } else {
                "Browser"
            })
    }
}
fn divider(which: Divider, cx: &mut Cx) -> Stateful<Div> {
    let vertical = which != Divider::Panel;
    div()
        .id(("resize", which as usize))
        .flex_none()
        .bg(rgb(EDGE))
        .hover(|b| b.bg(rgb(ORANGE)))
        .when(vertical, |b| {
            b.w(px(3.))
                .h_full()
                .cursor(gpui::CursorStyle::ResizeLeftRight)
        })
        .when(!vertical, |b| {
            b.h(px(3.)).w_full().cursor(gpui::CursorStyle::ResizeUpDown)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, w, cx| {
                s.dragging = Some(which);
                cx.stop_propagation();
                w.prevent_default();
            }),
        )
}
impl Render for Ide {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if content_size(w).0 > COMPACT_WIDTH {
            self.inspector_expanded = false;
        }
        if self.files_budget(w) >= 182. {
            self.explorer_expanded = false;
        }
        let files = self.available_files(w);
        let show = files > 0.;
        let cpu = self.cpu_space(w);
        // Paint the outer surface once. Toolbars, status bars and fullscreen
        // views inherit it so the canvas meets Safari at the same color on
        // both edges. Docked panels can still paint their own backgrounds.
        let root = col()
            .size_full()
            .bg(rgb(BAR))
            .text_color(rgb(TEXT))
            .font_family("DejaVu Sans")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .capture_key_up(cx.listener(|s, e: &gpui::KeyUpEvent, w, cx| {
                if s.capturing_keyboard(w) {
                    s.device_key(&e.keystroke, true, false, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                }
            }))
            .on_mouse_move(cx.listener(|s, e: &gpui::MouseMoveEvent, w, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    s.dragging = None
                }
                if let Some(which) = s.dragging {
                    if which == Divider::Chat {
                        let width = content_size(w).0;
                        s.chat_width = (width - f32::from(e.position.x))
                            .clamp(320., (width * 0.5).clamp(320., 720.));
                    } else if which == Divider::Cpu {
                        s.cpu_width =
                            (content_size(w).0 - f32::from(e.position.x)).clamp(252., 480.);
                    } else if which == Divider::Files {
                        s.explorer_width =
                            (f32::from(e.position.x) - s.rail_width()).clamp(182., 560.)
                    } else {
                        s.panel_height =
                            (content_size(w).1 - f32::from(e.position.y) - 27.).clamp(95., 660.)
                    }
                    cx.notify();
                }
            }));
        // Use the whole viewport. Keep the editor and debugger alive, without
        // drawing them behind the panel or changing the saved divider height.
        if self.chat_open && content_size(w).0 < 730. {
            return root
                .child(self.chat_screen(cx).size_full())
                .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)));
        }
        if self.explorer_expanded {
            return root
                .child(self.header(w, cx))
                .child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .when(self.activity_bar, |b| b.child(self.rail(true, cx)))
                        .child(self.explorer(cx).flex_1().min_w_0()),
                )
                .child(self.footer(cx))
                .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)));
        }
        if self.inspector_expanded {
            return root
                .pb(px(6.))
                .child(self.header(w, cx))
                .child(div().flex_1().min_h_0().child(self.cpu(cx).w_full()))
                .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)));
        }
        if self.panel_expanded {
            // Keep scrolling rows and hardware displays clear of the bottom edge.
            return root
                .pb(px(6.))
                .child(self.output_panel(w, cx))
                .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)))
                .when(self.history.visible(), |b| {
                    b.child(self.history_browser(w, cx))
                });
        }
        root.child(self.header(w, cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.activity_bar, |b| b.child(self.rail(show, cx)))
                    .when(show, |b| {
                        b.child(self.explorer(cx).w(px(files)))
                            .child(divider(Divider::Files, cx))
                    })
                    .child(
                        col()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .child(self.document(w, cx))
                            .when(self.panel != Panel::Hidden, |b| {
                                b.child(divider(Divider::Panel, cx))
                                    .child(self.output_panel(w, cx))
                            }),
                    )
                    .when(self.chat_open, |b| {
                        b.child(divider(Divider::Chat, cx)).child(
                            self.chat_panel(cx)
                                .w(px(self.right_space(w)))
                                .h_full()
                                .flex_none(),
                        )
                    })
                    .when(cpu > 0., |b| {
                        b.child(divider(Divider::Cpu, cx))
                            .child(self.cpu(cx).w(px(cpu)))
                    }),
            )
            .child(self.footer(cx))
            .children(self.peer_cursors(cx))
            .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)))
            .when(self.history.visible(), |b| {
                b.child(self.history_browser(w, cx))
            })
    }
}
