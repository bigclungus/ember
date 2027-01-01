use super::*;
use gpui_component::input::{Editor, GutterColumn, GutterStyle, Input, InputHitArea};

#[cfg(not(target_family = "wasm"))]
mod chrome;
#[path = "editing.rs"]
mod editing;
#[path = "ui/explorer.rs"]
mod explorer;
#[path = "ui/history_view.rs"]
pub(crate) mod history_view;
#[path = "ui/palette.rs"]
mod palette;
#[cfg(target_family = "wasm")]
#[path = "../../next/src/shell.rs"]
mod shell;
#[cfg(not(target_family = "wasm"))]
#[path = "testing.rs"]
pub(crate) mod testing;
pub(crate) use explorer::{FileTree, TreeAction};

pub const BG: u32 = 0x13161d;
pub const BASE: u32 = 0x171b24;
pub const EDGE: u32 = 0x2b303c;
pub const MUTED: u32 = 0x9aa6bb;
pub const TEXT: u32 = 0xdce2ee;
pub const ACTIVE: u32 = 0x2b3445;
pub const GREEN: u32 = 0x76ddba;
pub const ORANGE: u32 = 0xff9366;
pub const RED: u32 = 0xff8088;
// The web build derives the page background and Safari tint from this color.
const BAR: u32 = 0x101319;
const SIDE: u32 = 0x12151d;
const HOVER: u32 = 0x222936;
const FAINT: u32 = 0x79869e;
const RAIL: f32 = 43.;
#[cfg(not(target_family = "wasm"))]
const CHAT_MIN: f32 = 310.;
pub const MONO: &str = if cfg!(target_family = "wasm") {
    "DejaVu Sans Mono"
} else if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "linux") {
    "DejaVu Sans Mono"
} else {
    "Menlo"
};
fn output_text(id: usize, text: String, focus: &FocusHandle) -> Div {
    // Labels join window selection but don't take keyboard focus. Move
    // it off the editor so Copy reaches the window's selected text.
    let focus = focus.clone();
    div()
        .flex_none()
        .on_mouse_down(MouseButton::Left, move |_, w, cx| focus.focus(w, cx))
        .child(
            gpui_component::label::Label::new(text)
                .id(("log", id))
                .selectable(true)
                .font_family(MONO),
        )
}
// A translucent overlay must leave the web window background unchanged
// where the canvas meets the browser. Only the foreground should dim there.
fn backdrop(alpha: u8) -> gpui::Rgba {
    let color = if cfg!(target_family = "wasm") {
        BAR
    } else {
        0x05080d
    };
    rgba((color << 8) | u32::from(alpha))
}

pub fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn title(t: impl Into<SharedString>) -> Div {
    row()
        .flex_none()
        .h(px(30.))
        .px_3()
        .text_color(rgb(MUTED))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(t.into())
}
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    cx: &mut Cx,
    f: impl Fn(&mut Ide, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    row()
        .id(id.into())
        .flex_none()
        .rounded(px(4.))
        .h(px(26.))
        .px_2()
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|b| b.bg(rgb(ACTIVE)).text_color(rgb(0xffffff)))
        .on_click(cx.listener(move |s, _, w, cx| {
            f(s, w, cx);
            cx.notify();
        }))
        .child(label.into())
}
pub fn action(label: &'static str, a: Action, cx: &mut Cx) -> Stateful<Div> {
    button(label, label, cx, move |s, w, cx| s.act(a.clone(), w, cx))
}
pub(crate) fn command(
    id: impl Into<SharedString>,
    icon: &'static str,
    label: impl Into<SharedString>,
    cx: &mut Cx,
    action: impl Fn(&mut Ide, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    row()
        .id(id.into())
        .flex_none()
        .h(px(26.))
        .px_2()
        .gap_1()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(0x394356))
        .bg(rgb(0x202633))
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|b| b.bg(rgb(ACTIVE)).border_color(rgb(0x54647d)))
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify();
        }))
        .child(glyph(icon, 14., TEXT))
        .child(label.into())
}
pub fn glyph(name: &str, size: f32, color: u32) -> Div {
    row().size(px(size)).flex_none().justify_center().child(
        gpui::svg()
            .path(crate::icons::path(name))
            .size(px(size))
            .text_color(rgb(color)),
    )
}
fn logo(height: f32) -> gpui::Img {
    static MARK: std::sync::LazyLock<Arc<gpui::Image>> = std::sync::LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../assets/ember.png").to_vec(),
        ))
    });
    gpui::img(MARK.clone())
        .flex_none()
        .w(px(height * 5. / 6.))
        .h(px(height))
}
pub(crate) fn tip(
    label: impl Into<String>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let label = label.into();
    move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
}
fn hit(
    id: impl Into<SharedString>,
    cx: &mut Cx,
    f: impl Fn(&mut Ide, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    row()
        .id(id.into())
        .flex_none()
        .cursor_pointer()
        .whitespace_nowrap()
        .when(cfg!(target_os = "windows"), |b| b.occlude())
        .on_mouse_down(MouseButton::Left, |_, w, cx| {
            w.prevent_default();
            cx.stop_propagation();
        })
        .on_click(cx.listener(move |s, _, w, cx| {
            cx.stop_propagation();
            f(s, w, cx);
            cx.notify();
        }))
}
pub fn tool(
    id: impl Into<SharedString>,
    name: &'static str,
    help: &'static str,
    cx: &mut Cx,
    f: impl Fn(&mut Ide, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    hit(id, cx, f)
        .size(px(26.))
        .rounded(px(4.))
        .justify_center()
        .hover(|b| b.bg(rgb(ACTIVE)))
        .tooltip(tip(help))
        .child(glyph(name, 15., 0xb6c2d5))
}
pub(crate) fn shortcut(
    id: &'static str,
    name: &'static str,
    help: &'static str,
    a: Action,
    cx: &mut Cx,
) -> Stateful<Div> {
    tool(id, name, help, cx, move |s, w, cx| s.act(a.clone(), w, cx))
}
fn rule() -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .bg(rgb(EDGE))
        .mx(px(5.))
}
pub(crate) fn keycap(label: impl Into<SharedString>) -> Div {
    row()
        .justify_center()
        .flex_none()
        .text_size(px(11.))
        .px(px(5.))
        .h(px(19.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(0x394152))
        .text_color(rgb(MUTED))
        .child(label.into())
}
fn file_mark(p: &str) -> Div {
    let (name, c) = if ember(p) {
        return row()
            .size(px(16.))
            .justify_center()
            .flex_none()
            .child(logo(16.));
    } else if matches!(
        p.rsplit('.').next(),
        Some("sv" | "v" | "svh" | "vh" | "hex" | "mem" | "binmem")
    ) {
        ("chip", 0x78b7ff)
    } else if asm(p) {
        ("symbol-operator", GREEN)
    } else if p.ends_with(".ts") {
        return row()
            .size(px(16.))
            .flex_none()
            .justify_center()
            .text_size(px(10.))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(0x6fb7ff))
            .child("TS");
    } else if p.ends_with("board.toml") {
        ("circuit-board", 0xc5a3ff)
    } else if p.ends_with(".lock") {
        ("lock", MUTED)
    } else if p.starts_with("docs:") {
        ("book", 0x91bfff)
    } else {
        ("settings-gear", 0xe3c38c)
    };
    glyph(name, 16., c)
}
// Desktop and web use the same selector. On narrow screens it stays with
// the editor, outside the horizontally scrolling playback controls.
fn mode_switch(rtl: bool, cx: &mut Cx) -> Div {
    row()
        .flex_none()
        .bg(rgb(BG))
        .p(px(2.))
        .rounded(px(6.))
        .children(
            [("Software", false), ("RTL", true)].map(|(name, hardware)| {
                hit(name, cx, move |s, w, c| {
                    s.act(
                        if hardware {
                            Action::Rtl
                        } else {
                            Action::Software
                        },
                        w,
                        c,
                    )
                })
                .debug_selector(|| name.into())
                .h(px(25.))
                .w(px(if hardware { 45. } else { 80. }))
                .justify_center()
                .rounded(px(4.))
                .text_size(px(12.))
                .text_color(rgb(if hardware == rtl { TEXT } else { MUTED }))
                .font_weight(FontWeight::SEMIBOLD)
                .when(hardware == rtl, |b| b.bg(rgb(ACTIVE)))
                .when(hardware != rtl, |b| b.hover(|b| b.bg(rgb(HOVER))))
                .child(name)
                .tooltip(tip(match (hardware, cfg!(target_family = "wasm")) {
                    (true, true) => "Open RTL sources, headers and memory images",
                    (false, true) => "Ember, assembly and CPU debugger",
                    (true, false) => "Verilog, simulation and boards · Ctrl Tab",
                    (false, false) => "Ember, assembly and CPU debugger · Ctrl Tab",
                }))
            }),
        )
}

fn content_size(w: &Window) -> (f32, f32) {
    let p = gpui_component::window_paddings(w);
    let size = w.viewport_size();
    (
        f32::from(size.width - p.left - p.right),
        f32::from(size.height - p.top - p.bottom),
    )
}
impl Ide {
    fn rail_width(&self) -> f32 {
        if self.activity_bar { RAIL } else { 0. }
    }

    fn activity_button(&self, cx: &mut Cx) -> Stateful<Div> {
        let (icon, help) = if self.activity_bar {
            ("layout-activitybar-left", "Hide left activity bar")
        } else {
            ("layout-sidebar-left-off", "Show left activity bar")
        };
        shortcut(
            "toggle-activity-bar",
            icon,
            help,
            Action::ToggleActivityBar,
            cx,
        )
    }

    #[cfg(not(target_family = "wasm"))]
    fn pane_widths(&self, w: &Window) -> (f32, f32) {
        let mut files = if self.explorer {
            self.explorer_width
        } else {
            0.
        };
        // Chat and the inspector share a column, with independent saved widths.
        let (mut right, min_right) = if self.chat_open {
            (self.chat_width, CHAT_MIN)
        } else if self.inspector {
            (self.cpu_width, 240.)
        } else {
            (0., 0.)
        };
        let budget = (content_size(w).0 - self.rail_width() - 6. - 410.).max(0.);
        if files + right > budget {
            if self.explorer {
                files = files.min((budget - right).max(182.));
            }
            right = right.min((budget - files).max(min_right));
        }
        (files, right)
    }
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn center_width(&self, w: &Window) -> f32 {
        let (files, right) = self.pane_widths(w);
        let mut width = content_size(w).0 - self.rail_width();
        if self.explorer {
            width -= files + 3.;
        }
        if right > 0. {
            width -= right + 3.;
        }
        width.max(0.)
    }
    #[cfg(not(target_family = "wasm"))]
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.history.visible() {
            self.history_key(event, w, cx);
            return;
        }
        let key = &event.keystroke;
        let cmd = key.modifiers.platform || key.modifiers.control;
        let shift = key.modifiers.shift;
        if self.prefs.visible {
            if cmd && key.key == "q" {
                self.act(Action::Quit, w, cx);
            } else {
                self.preference_key(&key.key, w, cx);
            }
        } else if !self.rtl_active && self.capturing_keyboard(w) {
            self.device_key(key, false, event.is_held, cx);
        } else if self.prompt.is_some() {
            match key.key.as_str() {
                "escape" => self.dismiss(w, cx),
                "up" => self.select_choice(self.choice.saturating_sub(1)),
                "down" => self
                    .select_choice((self.choice + 1).min(self.choices(cx).len().saturating_sub(1))),
                "enter" => self.submit(w, cx),
                _ => return,
            }
        } else if self.rtl_active && self.rtl.as_ref().is_some_and(|v| v.read(cx).modal_open()) {
            return;
        } else if cmd
            && matches!(key.key.as_str(), "z" | "y")
            && self.shared_history(shift || key.key == "y", w, cx)
        {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        } else if cmd && key.key == "1" {
            self.act(Action::ToggleExplorer, w, cx)
        } else if key.key == "tab" && key.modifiers.control {
            self.act(
                if self.rtl_active {
                    Action::Software
                } else {
                    Action::Rtl
                },
                w,
                cx,
            )
        } else if self.rtl_active {
            let a = match key.key.as_str() {
                "f1" => Action::Ask(Prompt::Commands),
                "i" if cmd && !shift => Action::Chat,
                "f" if cmd && shift => Action::Ask(Prompt::Search),
                "k" if cmd => Action::Ask(Prompt::Commands),
                "p" if cmd && shift => Action::Ask(Prompt::Commands),
                "p" if cmd => Action::Ask(Prompt::Open),
                "q" if cmd => Action::Quit,
                "," if cmd => Action::Preferences,
                "o" if cmd => Action::Folder,
                "s" if cmd && (shift || key.modifiers.alt) => Action::SaveAll,
                "w" if cmd => Action::Close,
                "f5" if shift => Action::Stop,
                "f5" => Action::Run,
                _ => return,
            };
            self.act(a, w, cx)
        } else {
            let a = match key.key.as_str() {
                "f1" => Action::Ask(Prompt::Commands),
                "f5" if shift => Action::Stop,
                "f5" if self.frame.as_ref().is_some_and(|f| f.running) => Action::Pause,
                "f5" => Action::Run,
                "f9" => Action::Breakpoint,
                "f10" => Action::Step(Step::Over),
                "f11" if shift => Action::Step(Step::Out),
                "f11" => Action::Step(Step::Into),
                "f12" => Action::Definition,
                "s" if cmd && shift => Action::SaveAll,
                "s" if cmd => Action::Save,
                "p" if cmd && shift => Action::Ask(Prompt::Commands),
                "p" if cmd => Action::Ask(Prompt::Open),
                "f" if cmd && shift => Action::Ask(Prompt::Search),
                "g" if cmd => Action::Ask(Prompt::Line),
                "i" if cmd => Action::Chat,
                "," if cmd => Action::Preferences,
                "o" if cmd => Action::Folder,
                "n" if cmd && shift => Action::Ask(Prompt::NewFolder),
                "n" if cmd => Action::Ask(Prompt::New),
                "w" if cmd => Action::Close,
                "q" if cmd => Action::Quit,
                "b" if cmd && shift => Action::Build,
                "b" if cmd => Action::ToggleExplorer,
                "j" if cmd => Action::Panel(if self.panel == Panel::Hidden {
                    self.previous_panel
                } else {
                    self.panel
                }),
                _ => return,
            };
            self.act(a, w, cx);
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }
    fn source(&self, path: &str, ed: &Entity<EditorState>, cx: &mut Cx) -> Div {
        let view = ed.clone();
        let name = path.to_owned();
        let palette = &Theme::global(cx).highlight_theme.style;
        let gutter = GutterStyle::default()
            .with_line_number_color(
                palette
                    .editor_line_number
                    .unwrap_or_else(|| rgb(MUTED).into()),
            )
            .with_active_line_number_color(
                palette
                    .editor_active_line_number
                    .unwrap_or_else(|| rgb(TEXT).into()),
            );
        col()
            .bg(palette.editor_background.unwrap_or_else(|| rgb(BG).into()))
            .size_full()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, w, cx| {
                    if let Some(hit) = view.read(cx).hit_test(event.position) {
                        match hit.area {
                            InputHitArea::Gutter { column, .. }
                                if !matches!(column, Some(GutterColumn::FoldIcons)) =>
                            {
                                if let Some(row) = hit.row {
                                    s.toggle(name.clone(), row + 1, cx);
                                }
                            }
                            InputHitArea::Text { offset, .. }
                                if event.modifiers.control || event.modifiers.platform =>
                            {
                                view.update(cx, |ed, cx| {
                                    ed.set_cursor_position(
                                        ed.text().offset_to_position(offset),
                                        w,
                                        cx,
                                    )
                                });
                                s.act(Action::Definition, w, cx);
                            }
                            _ => {}
                        }
                    }
                }),
            )
            .when(self.project.files.contains_key(path), |source| {
                source.capture_key_down(editing::source_key(ed.clone()))
            })
            .child(
                Editor::new(ed)
                    .gutter_style(gutter)
                    .aria_label(path.to_owned())
                    .readonly(!self.project.files.contains_key(path))
                    .appearance(false)
                    .bordered(false)
                    .font_family(MONO)
                    .text_size(px(14.))
                    .size_full(),
            )
    }
    fn document_tab(
        p: &str,
        active: bool,
        dirty: bool,
        conflict: bool,
        tab: Stateful<Div>,
        close: Stateful<Div>,
    ) -> Stateful<Div> {
        let name = p.rsplit('/').next().unwrap_or(p).to_owned();
        tab.debug_selector(|| format!("tab-{p}"))
            .relative()
            .gap(px(8.))
            .h_full()
            .pl(px(13.))
            .pr(px(8.))
            .border_r_1()
            .border_color(rgb(EDGE))
            .tooltip(tip(if conflict {
                format!("{p} changed on disk. Export your edits before reloading.")
            } else {
                p.to_owned()
            }))
            .text_color(rgb(if active { TEXT } else { MUTED }))
            .when(active, |b| {
                b.bg(rgb(BG)).child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top_0()
                        .h(px(2.))
                        .bg(rgb(ORANGE)),
                )
            })
            .when(!active, |b| {
                b.hover(|b| b.bg(rgb(HOVER)).text_color(rgb(TEXT)))
            })
            .child(file_mark(p))
            .child(div().max_w(px(200.)).truncate().child(name))
            .when(conflict, |b| b.child(glyph("warning", 15., ORANGE)))
            .when(dirty && !conflict, |b| {
                b.child(div().size(px(6.)).rounded_full().bg(rgb(ORANGE)))
            })
            .child(
                close
                    .size(px(19.))
                    .justify_center()
                    .rounded(px(4.))
                    .hover(|b| b.bg(rgb(ACTIVE)))
                    .tooltip(tip("Close tab"))
                    .child(glyph("close", 13., if active { TEXT } else { FAINT })),
            )
    }

    fn document_tabs(&self, w: &Window, cx: &mut Cx) -> Div {
        let mut tabs = row()
            .id("tabs")
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .h(px(36.))
            .flex_1()
            .min_w_0()
            .bg(rgb(SIDE))
            .border_b_1()
            .border_color(rgb(EDGE));
        #[cfg(not(target_family = "wasm"))]
        let rtl = self.rtl_active;
        #[cfg(target_family = "wasm")]
        let rtl = false;
        for p in &self.project.tabs {
            let path = p.clone();
            let tab = hit(format!("tab-{p}"), cx, move |s, w, cx| {
                s.open(&path, None, w, cx)
            });
            let path = p.clone();
            let close = hit(format!("close-{p}"), cx, move |s, w, cx| {
                s.close_tab(&path, w, cx)
            });
            tabs = tabs.child(Self::document_tab(
                p,
                !rtl && p == &self.project.active,
                self.project.dirty(p),
                self.folders.conflicts.contains(p),
                tab,
                close,
            ));
        }
        #[cfg(not(target_family = "wasm"))]
        if let Some(view) = &self.rtl {
            for t in view.read(cx).tabs().collect::<Vec<_>>() {
                let index = t.index;
                let tab = hit(format!("rtl-{index}"), cx, move |s, w, c| {
                    s.act(Action::RtlOp(ember_latch::Op::Tab(index)), w, c)
                });
                let close = hit(format!("rtl-close-{index}"), cx, move |s, w, c| {
                    s.close_hdl(index, w, c)
                });
                tabs = tabs.child(Self::document_tab(
                    &t.path,
                    rtl && t.active,
                    t.dirty,
                    false,
                    tab,
                    close,
                ));
            }
        }
        let compact = self.center_width(w) < 530.;
        let tabs = row()
            .w_full()
            .h(px(36.))
            .flex_none()
            .bg(rgb(SIDE))
            .child(tabs);
        #[cfg(not(target_family = "wasm"))]
        if rtl {
            // Align the scrollable tab strip with the HDL editor. The tools
            // occupy the header above the inspector when it is visible.
            let right = self
                .rtl
                .as_ref()
                .map_or(0., |v| v.read(cx).inspector_width());
            let tools = row()
                .flex_none()
                .h_full()
                .min_w(px(right))
                .border_l_1()
                .border_b_1()
                .border_color(rgb(EDGE))
                .justify_end()
                .child(shortcut(
                    "rtl-palette",
                    "terminal",
                    "RTL commands",
                    Action::Ask(Prompt::Commands),
                    cx,
                ))
                .child(shortcut(
                    "rtl-new",
                    "new-file",
                    "New RTL file",
                    Action::RtlOp(ember_latch::Op::NewFile),
                    cx,
                ))
                .child(shortcut(
                    "rtl-setup",
                    "circuit-board",
                    "Pins, clock and hardware",
                    Action::RtlOp(ember_latch::Op::Hw(ember_latch::HardwareAction::Show)),
                    cx,
                ))
                .child(shortcut(
                    "rtl-lab",
                    "plug",
                    "Board Lab and live UART",
                    Action::Lab,
                    cx,
                ));
            return tabs.child(tools);
        }
        tabs.child(
            hit("local-history", cx, |s, w, cx| {
                s.act(Action::History, w, cx)
            })
            .h_full()
            .px_3()
            .gap_1()
            .border_l_1()
            .border_b_1()
            .border_color(rgb(EDGE))
            .hover(|b| b.bg(rgb(HOVER)))
            .tooltip(tip("Local history"))
            .child(glyph("history", 17., TEXT))
            .when(!compact, |b| b.child("History")),
        )
    }
    fn document(&self, w: &Window, cx: &mut Cx) -> Div {
        let compact = self.center_width(w) < 530.;
        let tabs = self.document_tabs(w, cx);
        let web_compact = cfg!(target_family = "wasm") && compact;
        let rtl = cfg!(target_family = "wasm") && project::valid_rtl(&self.project.active);
        let live = self.live && !rtl;
        let bar = row()
            .gap_1()
            .flex_none()
            .px_2()
            .h(px(31.))
            .text_size(px(12.))
            .text_color(rgb(MUTED));
        #[cfg(target_family = "wasm")]
        let bar = bar.child(mode_switch(rtl, cx));
        let bar = bar.when(!rtl, |bar| {
            bar.child(
                hit("entry", cx, |s, w, cx| s.ask(Prompt::Entry, "", w, cx))
                    .gap(px(7.))
                    .px(px(6.))
                    .h(px(24.))
                    .rounded(px(4.))
                    .tooltip(tip("Choose build entry"))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .child(glyph("play-circle", 14., GREEN))
                    .when(web_compact, |b| b.flex_1().min_w_0())
                    .when(!web_compact, |b| b.child("Entry"))
                    .child(
                        div()
                            .when(web_compact, |b| b.flex_1().min_w_0())
                            .when(!web_compact, |b| {
                                b.max_w(px(if compact { 100. } else { 215. }))
                            })
                            .truncate()
                            .text_color(rgb(TEXT))
                            .child(self.project.entry.clone()),
                    )
                    .child(glyph("chevron-down", 12., MUTED)),
            )
            .when(!web_compact, |b| b.child(div().flex_1()))
            .when(!web_compact || self.center_width(w) > 320., |b| {
                b.child(shortcut(
                    "docs",
                    "book",
                    "Look up documentation",
                    Action::Docs,
                    cx,
                ))
            })
            .when(!web_compact, |b| b.child(rule()))
            .child(
                hit("live", cx, |s, w, cx| s.act(Action::Split, w, cx))
                    .h(px(24.))
                    .px(px(7.))
                    .gap(px(7.))
                    .rounded(px(4.))
                    .tooltip(tip("Toggle live assembly"))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .when(self.live, |b| b.bg(rgb(ACTIVE)).text_color(rgb(TEXT)))
                    .child(glyph(
                        "split-horizontal",
                        14.,
                        if self.live { GREEN } else { MUTED },
                    ))
                    .when(!web_compact, |b| b.child("Live ASM")),
            )
            .when(self.live, |b| {
                b.child(shortcut(
                    "edit-copy",
                    "copy",
                    "Edit a copy of generated assembly",
                    Action::CopyAssembly,
                    cx,
                ))
            })
        });
        #[cfg(target_family = "wasm")]
        let bar = bar.when(rtl, |b| {
            b.child(
                hit("rtl-files", cx, |s, w, c| s.ask(Prompt::RtlFiles, "", w, c))
                    .h_full()
                    .px_1()
                    .gap_1()
                    .rounded(px(4.))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .child("RTL files")
                    .child(glyph("chevron-down", 12., MUTED)),
            )
            .child(div().flex_1())
            .child(shortcut("rtl-new", "new-file", "New RTL file", Action::NewRtl, cx).w(px(32.)))
        });
        if let Some(ed) = self.current() {
            col().flex_1().min_h_0().child(tabs).child(bar).child(
                row()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.source(&self.project.active, ed, cx))
                    .when(live, |b| {
                        b.child(
                            self.source(LISTING, &self.listing, cx)
                                .border_l_1()
                                .border_color(rgb(EDGE)),
                        )
                    }),
            )
        } else {
            let blank = self.project.files.is_empty();
            let mut start = col().w(px(260.)).gap(px(3.)).child(
                row().gap(px(10.)).mb_3().pl_2().child(logo(32.)).child(
                    div()
                        .text_size(px(22.))
                        .font_weight(FontWeight::BOLD)
                        .child("Ember"),
                ),
            );
            for (id, icon, label, key, action) in [
                (
                    "welcome-new",
                    "new-file",
                    "New file",
                    if cfg!(target_os = "macos") {
                        "⌘ N"
                    } else {
                        "Ctrl N"
                    },
                    Action::Ask(Prompt::New),
                ),
                #[cfg(target_family = "wasm")]
                ("welcome-rtl", "chip", "Open RTL files", "", Action::Rtl),
                (
                    "welcome-folder",
                    "folder-opened",
                    "Open folder",
                    if cfg!(target_os = "macos") {
                        "⌘ O"
                    } else {
                        "Ctrl O"
                    },
                    Action::Folder,
                ),
                (
                    "welcome-workspace",
                    "files",
                    "Open workspace",
                    "",
                    Action::Ask(Prompt::Workspace),
                ),
                (
                    "welcome-history",
                    "history",
                    "Local history",
                    "",
                    Action::History,
                ),
                (
                    "welcome-find",
                    "search",
                    "Quick open",
                    if cfg!(target_os = "macos") {
                        "⌘ P"
                    } else {
                        "Ctrl P"
                    },
                    Action::Ask(Prompt::Open),
                ),
            ] {
                if blank && id == "welcome-find" {
                    continue;
                }
                start = start.child(
                    hit(id, cx, move |s, w, cx| s.act(action.clone(), w, cx))
                        .w_full()
                        .h(px(34.))
                        .px_2()
                        .gap(px(10.))
                        .rounded(px(5.))
                        .hover(|b| b.bg(rgb(HOVER)))
                        .child(glyph(icon, 16., MUTED))
                        .child(div().flex_1().child(label))
                        .when(!key.is_empty(), |b| b.child(keycap(key))),
                );
            }
            let body = col()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .child(start);
            #[cfg(not(target_family = "wasm"))]
            if self.rtl.is_some() {
                return col().flex_1().min_h_0().child(tabs).child(body);
            }
            body
        }
    }
    #[cfg(not(target_family = "wasm"))]
    fn output_panel(&self, cx: &mut Cx) -> Div {
        let mut body = col().gap(px(5.)).px_3().py_2().text_size(px(12.));
        if let Some(o) = &self.output {
            let failed = o.build.error.is_some();
            let mut line = row()
                .gap_2()
                .h(px(24.))
                .child(glyph(
                    if failed { "error" } else { "check" },
                    15.,
                    if failed { RED } else { GREEN },
                ))
                .child(
                    div()
                        .flex_none()
                        .child(if failed { "Build failed" } else { "Built" }),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(o.entry.clone()),
                );
            if let Some(program) = &o.build.program {
                line = line.child(rule()).child(
                    div()
                        .flex_none()
                        .font_family(MONO)
                        .text_color(rgb(MUTED))
                        .child(format!("{} bytes", program.words.len() * 4)),
                );
            }
            body = body.child(line.child(div().flex_1()).child(if failed {
                shortcut(
                    "see-problems",
                    "warning",
                    "Show problems",
                    Action::Panel(Panel::Problems),
                    cx,
                )
            } else {
                shortcut(
                    "see-stages",
                    "layers",
                    "Inspect compiler stages",
                    Action::Panel(Panel::Build),
                    cx,
                )
            }));
        } else if self.logs.is_empty() {
            body = body.child(
                row()
                    .gap_2()
                    .text_color(rgb(MUTED))
                    .child(glyph("output", 15., MUTED))
                    .child("Waiting for build output"),
            );
        }
        if self.package_command.is_some() {
            body = body.child(row().pl(px(23.)).child(command(
                "copy-output-command",
                "copy",
                "Copy install command",
                cx,
                |s, _, cx| s.copy_install_command(cx),
            )));
        }
        body.children(self.logs.iter().enumerate().map(|(i, l)| {
            div()
                .pl(px(23.))
                .child(output_text(i, l.clone(), &self.focus))
        }))
    }
    #[cfg(not(target_family = "wasm"))]
    fn bottom(&self, w: &Window, cx: &mut Cx) -> Div {
        let width = self.center_width(w);
        let wide = width > 890.;
        let compact = width
            < if self.panel == Panel::Tests {
                770.
            } else {
                630.
            };
        let mut tabs = row()
            .id("panel-tabs")
            .overflow_x_scroll()
            .h(px(34.))
            .flex_none()
            .px_1()
            .bg(rgb(SIDE))
            .text_size(px(12.))
            .border_b_1()
            .border_color(rgb(EDGE))
            .when(self.panel == Panel::Hidden, |b| b.border_t_1());
        let n = self.output.as_ref().map_or(0, |o| o.diagnostics.len());
        if self.panel == Panel::Share {
            tabs = tabs
                .child(shortcut(
                    "back-to-output",
                    "arrow-left",
                    if self.rtl_active {
                        "Back to RTL panels"
                    } else {
                        "Back to output"
                    },
                    Action::Panel(Panel::Output),
                    cx,
                ))
                .child(rule())
                .child(
                    row()
                        .pl_1()
                        .gap_2()
                        .child(glyph("organization", 15., ORANGE))
                        .child("Share workspace"),
                );
        } else {
            for (label, icon, p) in [
                ("Output", "output", Panel::Output),
                ("Problems", "warning", Panel::Problems),
                ("Tests", "beaker", Panel::Tests),
                ("Memory", "server", Panel::Memory),
                ("Stack", "debug-stackframe", Panel::Stack),
                ("Devices", "pulse", Panel::Devices),
                ("Board", "circuit-board", Panel::Board),
                ("Stages", "layers", Panel::Build),
            ] {
                let active = self.panel == p;
                let warn = p == Panel::Problems && n > 0;
                let color = if warn {
                    RED
                } else if active {
                    TEXT
                } else {
                    MUTED
                };
                let tab = hit(format!("panel-{label}"), cx, move |s, w, cx| {
                    s.act(Action::Panel(p), w, cx)
                })
                .relative()
                .h_full()
                .px(px(if compact { 8. } else { 10. }))
                .gap(px(6.))
                .text_color(rgb(color))
                .hover(|b| b.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                .tooltip(tip(label))
                .when(active, |b| {
                    b.child(
                        div()
                            .absolute()
                            .left(px(5.))
                            .right(px(5.))
                            .bottom_0()
                            .h(px(2.))
                            .bg(rgb(ORANGE)),
                    )
                })
                .when(wide || compact, |b| {
                    b.child(glyph(icon, 15., if active { ORANGE } else { color }))
                })
                .when(!compact || active, |b| b.child(label))
                .when(p == Panel::Tests, |b| {
                    b.when_some(self.test_indicator(), |b, color| {
                        b.child(div().size(px(7.)).rounded_full().bg(rgb(color)))
                    })
                })
                .when(warn && width > 460., |b| {
                    b.child(
                        div()
                            .px_1()
                            .rounded(px(3.))
                            .bg(rgb(0x46292f))
                            .child(n.to_string()),
                    )
                });
                tabs = tabs.child(tab);
            }
        }
        tabs = tabs
            .child(div().flex_1())
            .when(self.panel == Panel::Tests, |b| {
                b.child(self.test_controls(cx))
            })
            .when(self.panel == Panel::Output && !self.logs.is_empty(), |b| {
                b.child(tool("clear", "clear-all", "Clear log", cx, |s, _, _| {
                    s.logs.clear()
                }))
            })
            .when(self.panel != Panel::Hidden, |b| {
                b.child(shortcut(
                    "close-panel",
                    "close",
                    "Close panel",
                    Action::Panel(self.panel),
                    cx,
                ))
            });
        let mut panel = col()
            .bg(rgb(BASE))
            .flex_none()
            .when(self.panel != Panel::Hidden, |d| {
                d.child(divider(Divider::Panel, cx))
            })
            .child(tabs);
        if self.panel != Panel::Hidden {
            let body = match self.panel {
                Panel::Share => self.share_panel(cx),
                Panel::Devices => self.devices(w, cx),
                Panel::Board => self.board(w, cx),
                Panel::Memory | Panel::Stack => self.memory_panel(cx),
                Panel::Build => self.stages(cx),
                Panel::Problems => self.problems(cx),
                Panel::Tests => self.test_body(cx),
                _ => self.output_panel(cx),
            };
            let frac = match self.panel {
                Panel::Devices | Panel::Board => 0.43,
                Panel::Output | Panel::Problems => 0.16,
                _ => 0.32,
            };
            let height = content_size(w).1;
            let panel_h = self
                .panel_height
                .unwrap_or(height * frac)
                .clamp(88., (height - 265.).max(88.));
            panel = panel.child(
                div()
                    .id(format!("body-{}", self.panel as u8))
                    .h(px(panel_h))
                    .overflow_scroll()
                    .child(body),
            );
        }
        panel
    }
}
#[cfg(not(target_family = "wasm"))]
impl Ide {
    fn software_status(&self, cx: &mut Cx) -> Div {
        let errors = self.output.as_ref().map_or(0, |o| o.diagnostics.len());
        let status_color = if errors > 0 {
            RED
        } else if self.busy() {
            ORANGE
        } else {
            GREEN
        };
        let path = &self.project.active;
        let kind = if ember(path) {
            "Ember"
        } else if asm(path) {
            "EmberASM"
        } else if path.ends_with(".ts") {
            "TypeScript"
        } else if path.ends_with(".toml") {
            "TOML"
        } else if path.starts_with("docs:") {
            "Markdown"
        } else {
            "Text"
        };
        row()
            .w_full()
            .h(px(25.))
            .gap(px(6.))
            .px_2()
            .bg(rgb(BAR))
            .flex_none()
            .border_t_1()
            .border_color(rgb(EDGE))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(
                hit("diagnostics", cx, |s, w, cx| {
                    s.act(Action::Panel(Panel::Problems), w, cx)
                })
                .tooltip(tip("Problems"))
                .h_full()
                .px_1()
                .gap_1()
                .hover(|b| b.bg(rgb(ACTIVE)))
                .child(glyph("error", 13., if errors > 0 { RED } else { MUTED }))
                .child(errors.to_string()),
            )
            .child(rule())
            .child(div().size(px(6.)).rounded_full().bg(rgb(status_color)))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(0xb6c2d4))
                    .child(self.status.clone()),
            )
            .when(!path.is_empty(), |b| {
                b.child(div().max_w(px(275.)).truncate().child(path.clone()))
                    .child(rule())
                    .child(
                        button(
                            "line",
                            format!(
                                "Ln {}, Col {}",
                                self.source_line.max(1),
                                self.source_col.max(1)
                            ),
                            cx,
                            |s, w, cx| s.ask(Prompt::Line, "", w, cx),
                        )
                        .h_full()
                        .tooltip(tip("Go to line")),
                    )
                    .child(rule())
                    .child(row().gap_1().px_1().child(file_mark(path)).child(kind))
            })
    }
}
#[cfg(not(target_family = "wasm"))]
fn hardware_progress_bar(progress: ember_latch::HardwareProgress, compact: bool) -> Stateful<Div> {
    use gpui::{Animation, AnimationExt};
    let mut bar = row()
        .flex_none()
        .gap(px(2.))
        .w(px(if compact { 48. } else { 88. }))
        .h(px(5.));
    for step in 1..=progress.total {
        let segment = div().flex_1().h_full().rounded(px(2.));
        bar = if step == progress.step {
            bar.child(segment.bg(rgb(ORANGE)).with_animation(
                "hardware-stage",
                Animation::new(Duration::from_millis(1500)).repeat(),
                |segment, phase| segment.opacity(0.5 + (phase - 0.5).abs()),
            ))
        } else {
            bar.child(segment.bg(rgb(if step < progress.step { GREEN } else { ACTIVE })))
        };
    }
    let label = format!("{}/{} · {}", progress.step, progress.total, progress.label);
    row()
        .id("hardware-progress")
        .debug_selector(|| "hardware-progress".into())
        .h_full()
        .flex_none()
        .border_t_1()
        .border_color(rgb(EDGE))
        .gap_2()
        .px_2()
        .whitespace_nowrap()
        .tooltip(tip(label.clone()))
        .child(bar)
        .child(label)
}

#[cfg(not(target_family = "wasm"))]
impl Render for Ide {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if self.panel != Panel::Hidden {
            self.previous_panel = self.panel;
        }
        // Preserve the requested split sizes across resizes. Leave enough space
        // for the editor and the compact panel controls at minimum window width.
        let (explorer_width, right_width) = self.pane_widths(w);
        let status = if self.rtl_active
            && let Some(rtl) = &self.rtl
        {
            rtl.update(cx, |view, c| view.footer(content_size(w).0, c))
                .into_any_element()
        } else {
            self.software_status(cx).into_any_element()
        };
        // The active editor supplies its own status. Update controls belong to the
        // application and stay pinned outside either editor’s scrollable content.
        let foot = row()
            .flex_none()
            .h(px(25.))
            .bg(rgb(BAR))
            .text_size(px(12.))
            .text_color(rgb(ORANGE))
            .child(div().flex_1().min_w_0().overflow_hidden().child(status))
            .when_some(self.hardware_progress(cx), |b, progress| {
                b.child(hardware_progress_bar(progress, content_size(w).0 < 900.))
            })
            .when(self.package_command.is_some(), |b| {
                b.child(
                    button("package-command", "Copy install command", cx, |s, _, cx| {
                        s.copy_install_command(cx)
                    })
                    .h_full(),
                )
            })
            .when_some(self.update.as_ref(), |b, u| {
                b.child(
                    button("install", u.label(), cx, |s, w, cx| s.install_update(w, cx))
                        .h_full()
                        .debug_selector(|| "install".into()),
                )
            })
            .when(self.installing, |b| {
                b.child(div().px_2().child("Updating Ember…"))
            });
        menus::handlers(col(), self.prefs.visible, cx)
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|s, e: &gpui::MouseMoveEvent, w, cx| {
                if e.pressed_button != Some(MouseButton::Left) {
                    s.dragging = None;
                    return;
                }
                let (width, height) = content_size(w);
                let pad = gpui_component::window_paddings(w);
                let x = f32::from(e.position.x - pad.left);
                let y = f32::from(e.position.y - pad.top);
                match s.dragging {
                    Some(Divider::Files) => {
                        s.explorer_width =
                            (x - s.rail_width()).clamp(182., (width * 0.34).max(182.).min(450.))
                    }
                    Some(Divider::Cpu) => {
                        s.cpu_width = (width - x).clamp(240., (width * 0.38).max(240.).min(480.))
                    }
                    Some(Divider::Chat) => {
                        s.chat_width =
                            (width - x).clamp(CHAT_MIN, (width * 0.5).clamp(CHAT_MIN, 720.))
                    }
                    Some(Divider::Panel) => s.panel_height = Some(height - y - 62.),
                    None => return,
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.dragging = None),
            )
            .capture_key_down(cx.listener(Self::key))
            .capture_key_up(cx.listener(|s, e: &KeyUpEvent, w, cx| {
                if !s.rtl_active && s.capturing_keyboard(w) {
                    s.device_key(&e.keystroke, true, false, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                }
            }))
            .child(self.toolbar(w, cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.activity_bar, |b| b.child(self.rail(cx)))
                    .when(self.explorer, |b| {
                        let mut explorer = col()
                            .w(px(explorer_width))
                            .h_full()
                            .flex_none()
                            .overflow_hidden()
                            .bg(rgb(SIDE))
                            .child(self.explorer(cx));
                        if self.rtl_active
                            && let Some(view) = &self.rtl
                        {
                            explorer = explorer.child(view.update(cx, |r, c| r.design_panel(c)));
                        }
                        b.child(explorer).child(divider(Divider::Files, cx))
                    })
                    .child({
                        let main = col().h_full().flex_1().min_w_0().overflow_hidden();
                        if self.rtl_active
                            && let Some(view) = self.rtl.clone()
                        {
                            view.update(cx, |r, c| r.set_share_open(self.panel == Panel::Share, c));
                            main.child(self.document_tabs(w, cx))
                                .when_some(self.rtl_message.clone(), |b, msg| {
                                    b.child(
                                        row()
                                            .h(px(27.))
                                            .bg(rgb(ACTIVE))
                                            .px_2()
                                            .flex_none()
                                            .child(div().flex_1().truncate().child(msg.clone()))
                                            .child(tool(
                                                "rtl-dismiss",
                                                "close",
                                                "Dismiss message",
                                                cx,
                                                |s, _, _| s.rtl_message = None,
                                            ))
                                            .id("rtl-notice")
                                            .tooltip(tip(msg)),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .relative()
                                        .min_h_0()
                                        .overflow_hidden()
                                        .child(view),
                                )
                                .when(self.panel == Panel::Share, |b| b.child(self.bottom(w, cx)))
                        } else {
                            main.child(self.document(w, cx)).child(self.bottom(w, cx))
                        }
                    })
                    .when(self.chat_open, |b| {
                        b.child(divider(Divider::Chat, cx))
                            .child(self.chat_panel(cx).w(px(right_width)).h_full().flex_none())
                    })
                    .when(!self.rtl_active && self.inspector && !self.chat_open, |b| {
                        b.child(divider(Divider::Cpu, cx))
                            .child(self.cpu(cx).w(px(right_width)))
                    }),
            )
            .child(foot)
            .when_some(self.prompt, |b, p| b.child(self.palette(p, w, cx)))
            .when(self.prefs.visible, |b| b.child(self.preferences(cx)))
            .when(self.history.visible(), |b| {
                b.child(self.history_browser(w, cx))
            })
    }
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy)]
pub enum Divider {
    Files,
    Cpu,
    Chat,
    Panel,
}
#[cfg(not(target_family = "wasm"))]
fn divider(which: Divider, cx: &mut Cx) -> Stateful<Div> {
    div()
        .id(("divider", which as usize))
        .flex_none()
        .relative()
        .child(
            div()
                .absolute()
                .bg(rgb(EDGE))
                .when(matches!(which, Divider::Panel), |b| {
                    b.top(px(1.)).w_full().h(px(1.))
                })
                .when(!matches!(which, Divider::Panel), |b| {
                    b.left(px(1.)).h_full().w(px(1.))
                }),
        )
        .when(matches!(which, Divider::Panel), |b| {
            b.w_full().h(px(3.)).cursor(gpui::CursorStyle::ResizeUpDown)
        })
        .when(!matches!(which, Divider::Panel), |b| {
            b.h_full()
                .w(px(3.))
                .cursor(gpui::CursorStyle::ResizeLeftRight)
        })
        .hover(|d| d.bg(rgb(ORANGE)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, _, cx| {
                s.dragging = Some(which);
                cx.stop_propagation();
            }),
        )
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn activity_bar_reclaims_its_width_with_or_without_explorer(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let files = Files::from([("main.mbr".into(), "fn main() {}".into())]);
        let mut p = Project::from_files("Layout", files);
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    cx.simulate_resize(size(px(1410.), px(900.)));
    let tabs = cx.read(|cx| ide.read(cx).tab_scroll.clone());
    for explorer in [true, false] {
        let draw = |cx: &mut gpui::VisualTestContext, visible| {
            let width = cx.update(|w, cx| {
                let width = ide.update(cx, |s, _| {
                    s.explorer = explorer;
                    s.activity_bar = visible;
                    s.center_width(w)
                });
                w.refresh();
                w.draw(cx).clear(cx);
                width
            });
            (width, tabs.bounds())
        };
        let (width, shown) = draw(cx, true);
        let (expanded, hidden) = draw(cx, false);
        assert_eq!(expanded, width + RAIL);
        assert_eq!(hidden.left(), shown.left() - px(RAIL));
        assert_eq!(hidden.right(), shown.right());
        assert_eq!(draw(cx, true), (width, shown));
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn chat_resizes_independently_of_cpu_and_bottom_panel(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, point};
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let files = Files::from([("main.mbr".into(), "fn main() {}".into())]);
        let mut p = Project::from_files("Chat", files);
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    let large = size(px(1410.), px(900.));
    cx.simulate_resize(large);
    let tabs = cx.read(|cx| ide.read(cx).tab_scroll.clone());
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            w.refresh();
            w.draw(cx).clear(cx);
        });
        tabs.bounds()
    };
    let cpu = draw(cx);
    cx.simulate_keystrokes("ctrl-i");
    let chat = draw(cx);
    assert!(chat.right() < cpu.right());
    cx.read(|cx| assert!(ide.read(cx).chat_open && ide.read(cx).panel == Panel::Output));

    // Drag the actual divider to widen chat. The previous CPU width must survive.
    // The fixed History button now sits between the scrollable tabs and divider.
    let right = cx.read(|cx| ide.read(cx).chat_width);
    let from = point(large.width - px(right + 1.), chat.center().y);
    let to = point(from.x - px(50.), from.y);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    let wide_chat = draw(cx);
    assert!(wide_chat.right() < chat.right());
    cx.simulate_resize(size(px(950.), px(590.)));
    assert!(draw(cx).size.width > px(360.));
    cx.simulate_resize(large);
    assert_eq!(draw(cx), wide_chat);
    cx.simulate_keystrokes("ctrl-j ctrl-i");
    assert_eq!(draw(cx), cpu);
    cx.read(|cx| assert!(!ide.read(cx).chat_open && ide.read(cx).panel == Panel::Hidden));

    // Closing chat with CPU previously hidden leaves the entire editor visible.
    let toggle_cpu = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| ide.update(cx, |s, cx| s.act(Action::ToggleInspector, w, cx)));
    };
    toggle_cpu(cx);
    let full = draw(cx);
    assert!(full.right() > cpu.right());
    cx.simulate_keystrokes("ctrl-i ctrl-i");
    assert_eq!(draw(cx), full);
    cx.simulate_keystrokes("ctrl-i");
    assert_eq!(draw(cx), wide_chat);
    toggle_cpu(cx);
    assert_eq!(draw(cx), cpu);
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn output_allows_selecting_a_command(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, point};
    struct Log(FocusHandle);
    impl Render for Log {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            col()
                .track_focus(&self.0)
                .size_full()
                .child(
                    div()
                        .h(px(32.))
                        .child(output_text(0, "Verified".into(), &self.0)),
                )
                .child(div().h(px(32.)).child(output_text(
                    1,
                    "sudo pacman -U 'a b'".into(),
                    &self.0,
                )))
        }
    }
    cx.update(gpui_kit::init);
    let (_, cx) = cx.add_window_view(|w, cx| {
        let view = cx.new(|cx| Log(cx.focus_handle()));
        gpui_component::Root::new(view, w, cx)
    });
    cx.run_until_parked();
    cx.update(|w, cx| w.draw(cx).clear(cx));
    let end = point(px(480.), px(40.));
    cx.simulate_mouse_down(point(px(1.), px(40.)), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(
        cx.update(|w, cx| gpui_kit::base::TextSelection::selected_text(w, cx)),
        "sudo pacman -U 'a b'"
    );

    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some("sudo pacman -U 'a b'".to_string())
    );
}
