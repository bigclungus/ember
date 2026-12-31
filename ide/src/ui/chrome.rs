use super::*;

fn command(
    name: &'static str,
    label: &'static str,
    help: &'static str,
    a: Action,
    cx: &mut Cx,
) -> Stateful<Div> {
    hit(label, cx, move |s, w, cx| s.act(a.clone(), w, cx))
        .gap(px(7.))
        .px(px(10.))
        .h(px(29.))
        .rounded(px(5.))
        .hover(|b| b.bg(rgb(ACTIVE)))
        .tooltip(tip(help))
        .child(glyph(name, 15., 0xcad3e4))
        .child(label)
}

impl Ide {
    pub(super) fn toolbar(&self, w: &Window, cx: &mut Cx) -> gpui_component::TitleBar {
        let reserved = if cfg!(target_os = "macos") {
            68.
        } else if cfg!(target_os = "windows")
            || matches!(w.window_decorations(), gpui::Decorations::Client { .. })
        {
            105.
        } else {
            0.
        };
        let width = content_size(w).0 - reserved;
        let running = self.frame.as_ref().is_some_and(|f| f.running);
        let debugging = self.frame.as_ref().is_some_and(|f| !f.finished);
        let compact = width < 1000.;
        let query_width = (width * 0.29).min(width - 660.).clamp(165., 410.);
        let (name, what, act) = if running {
            ("debug-pause", "Pause", Action::Pause)
        } else if debugging {
            ("debug-continue", "Continue", Action::Run)
        } else {
            ("play", "Run", Action::Run)
        };
        let layout =
            |name: &'static str, help: &'static str, active: bool, a: Action, cx: &mut Cx| {
                hit(name, cx, move |s, w, cx| s.act(a.clone(), w, cx))
                    .size(px(28.))
                    .justify_center()
                    .rounded(px(4.))
                    .tooltip(tip(help))
                    .child(glyph(name, 16., if active { 0xcad3e4 } else { FAINT }))
                    .hover(|b| b.bg(rgb(ACTIVE)))
            };
        let brand = row()
            .flex_1()
            .when(cfg!(target_os = "macos"), |b| b.pl(px(12.)))
            .gap_1()
            .child(
                row()
                    .gap(px(8.))
                    .child(logo(27.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::BOLD)
                            .child("Ember"),
                    )
                    .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("IDE")),
            )
            .child(div().h(px(19.)).w(px(1.)).mx(px(12.)).bg(rgb(EDGE)))
            .child(self.activity_button(cx).size(px(28.)))
            .child(layout(
                "layout-panel",
                "Toggle bottom panel",
                self.panel != Panel::Hidden,
                Action::Panel(if self.panel == Panel::Hidden {
                    self.previous_panel
                } else {
                    self.panel
                }),
                cx,
            ))
            .child(layout(
                "layout-sidebar-right",
                "Toggle CPU inspector",
                self.inspector && !self.chat_open,
                Action::ToggleInspector,
                cx,
            ));
        let quick = hit("quick", cx, |s, w, cx| s.ask(Prompt::Open, "", w, cx))
            .w(px(query_width))
            .h(px(29.))
            .px_2()
            .gap_2()
            .bg(rgb(0x1a1e27))
            .border_1()
            .border_color(rgb(0x343a46))
            .rounded(px(6.))
            .hover(|b| b.bg(rgb(HOVER)).border_color(rgb(0x535d72)))
            .child(glyph("search", 14., MUTED))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(rgb(0xb4bfd2))
                    .child("Go to file…"),
            )
            .when(query_width > 185., |b| {
                b.child(keycap(if cfg!(target_os = "macos") {
                    "⌘ P"
                } else {
                    "Ctrl P"
                }))
            });
        let mut actions = row().flex_1().justify_end().gap(px(3.));
        if debugging {
            if !running {
                for (id, name, help, step) in [
                    ("over", "debug-step-over", "Step over  ·  F10", Step::Over),
                    ("into", "debug-step-into", "Step into  ·  F11", Step::Into),
                    ("out", "debug-step-out", "Step out  ·  Shift F11", Step::Out),
                    (
                        "single",
                        "arrow-small-right",
                        "Step one instruction",
                        Step::Instruction,
                    ),
                ] {
                    actions = actions.child(shortcut(id, name, help, Action::Step(step), cx));
                }
            }
            actions = actions
                .child(shortcut(
                    "restart",
                    "debug-restart",
                    "Restart debugging",
                    Action::Debug,
                    cx,
                ))
                .child(
                    hit("stop", cx, |s, w, cx| s.act(Action::Stop, w, cx))
                        .size(px(27.))
                        .justify_center()
                        .rounded(px(4.))
                        .tooltip(tip("Stop  ·  Shift F5"))
                        .hover(|b| b.bg(rgb(0x41282f)))
                        .child(glyph("debug-stop", 17., RED)),
                )
                .child(rule());
        } else if compact {
            actions = actions
                .child(shortcut("build", "tools", "Build", Action::Build, cx))
                .child(shortcut(
                    "debug",
                    "debug-alt",
                    "Debug from entry",
                    Action::Debug,
                    cx,
                ));
        } else {
            actions = actions
                .child(command(
                    "tools",
                    "Build",
                    "Build project",
                    Action::Build,
                    cx,
                ))
                .child(command(
                    "debug-alt",
                    "Debug",
                    "Debug from entry",
                    Action::Debug,
                    cx,
                ));
        }
        let run = hit("run", cx, move |s, w, cx| s.act(act.clone(), w, cx))
            .gap(px(6.))
            .pl(px(11.))
            .pr(px(13.))
            .h(px(29.))
            .ml(px(5.))
            .rounded(px(5.))
            .bg(rgb(ORANGE))
            .text_color(rgb(0x22160f))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|b| b.bg(rgb(0xffab87)))
            .tooltip(tip(format!("{what}  ·  F5")))
            .child(glyph(name, 15., 0x22160f))
            .when(!debugging || width > 870., |b| b.child(what));
        gpui_component::TitleBar::new()
            .h(px(47.))
            .bg(rgb(BAR))
            .border_color(rgb(EDGE))
            .on_close_window(cx.listener(|s, _, w, cx| {
                if s.close_window(w, cx) {
                    w.remove_window();
                }
            }))
            .child(
                row()
                    .w_full()
                    .pr(px(12.))
                    .h_full()
                    .child(brand)
                    .child(quick)
                    .child(actions.child(run)),
            )
    }

    pub(super) fn rail(&self, cx: &mut Cx) -> Div {
        let mut rail = col()
            .flex_none()
            .h_full()
            .w(px(RAIL))
            .pt_1()
            .pb_1()
            .bg(rgb(BAR))
            .border_r_1()
            .border_color(rgb(EDGE));
        for (id, icon, help, active, a) in [
            (
                "files",
                "files",
                "Explorer",
                self.explorer,
                Action::ToggleExplorer,
            ),
            (
                "search",
                "search",
                "Search workspace",
                false,
                Action::Ask(Prompt::Search),
            ),
            ("tests", "beaker", "Run tests", false, Action::Tests),
            (
                "eval",
                "symbol-variable",
                "Evaluate expression",
                false,
                Action::Value,
            ),
            (
                "collab",
                "organization",
                "Share workspace",
                self.panel == Panel::Share,
                Action::Panel(Panel::Share),
            ),
            (
                "chat",
                "comment-discussion",
                if cfg!(target_os = "macos") {
                    "Chat  ·  ⌘ I"
                } else {
                    "Chat  ·  Ctrl I"
                },
                self.chat_open,
                Action::Chat,
            ),
            (
                "rtl",
                "chip",
                "RTL workbench · Verilog, FPGA and UART",
                false,
                Action::Rtl,
            ),
            (
                "help",
                "book",
                "Ember manual",
                self.project.active == MANUAL,
                Action::Help,
            ),
            (
                "commands",
                "terminal",
                "Command palette  ·  F1",
                false,
                Action::Ask(Prompt::Commands),
            ),
            (
                "preferences",
                "settings-gear",
                if cfg!(target_os = "macos") {
                    "Preferences  ·  ⌘ ,"
                } else {
                    "Preferences  ·  Ctrl ,"
                },
                self.prefs.visible,
                Action::Preferences,
            ),
        ] {
            if id == "help" {
                rail = rail.child(div().flex_1());
            }
            if id == "collab" {
                rail = rail.child(div().h(px(1.)).bg(rgb(EDGE)).mx_2().my_1());
            }
            let color = if active {
                ORANGE
            } else if id == "collab" && self.session.as_ref().is_some_and(share::Session::connected)
            {
                GREEN
            } else {
                0x919fb6
            };
            rail = rail.child(
                hit(id, cx, move |s, w, cx| s.act(a.clone(), w, cx))
                    .relative()
                    .w_full()
                    .h(px(42.))
                    .justify_center()
                    .tooltip(tip(help))
                    .when(active, |b| {
                        b.bg(rgb(0x231e20)).child(
                            div()
                                .absolute()
                                .left_0()
                                .w(px(2.))
                                .h(px(31.))
                                .bg(rgb(ORANGE)),
                        )
                    })
                    .hover(|b| b.bg(rgb(HOVER)))
                    .child(glyph(icon, 20., color)),
            );
        }
        rail
    }
}
