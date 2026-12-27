use super::*;
use gpui_component::input::{Editor, GutterColumn, Input, InputHitArea};

pub const BG: u32 = 0x11161f;
pub const BASE: u32 = 0x171e29;
pub const EDGE: u32 = 0x303947;
pub const MUTED: u32 = 0x96a7ba;
pub const TEXT: u32 = 0xdde5ef;
pub const ACTIVE: u32 = 0x2a3949;
pub const GREEN: u32 = 0x79ddc9;
pub const ORANGE: u32 = 0xffaa71;
pub const RED: u32 = 0xff8482;
pub const MONO: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "linux") {
    "DejaVu Sans Mono"
} else {
    "Menlo"
};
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
        .rounded_md()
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
pub fn link(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    a: Action,
    cx: &mut Cx,
) -> Stateful<Div> {
    button(id, label, cx, move |s, w, cx| s.act(a.clone(), w, cx))
        .w_full()
        .truncate()
}
fn icon(name: &str, c: u32) -> gpui::Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(15.))
        .text_color(rgb(c))
        .flex_none()
}
impl Ide {
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let key = &event.keystroke;
        let cmd = key.modifiers.platform || key.modifiers.control;
        let shift = key.modifiers.shift;
        if self.keyboard.is_some() {
            self.device_key(key, false, event.is_held, cx);
        } else if self.prompt.is_some() {
            match key.key.as_str() {
                "escape" => self.dismiss(w, cx),
                "up" => self.choice = self.choice.saturating_sub(1),
                "down" => {
                    self.choice = (self.choice + 1).min(self.choices(cx).len().saturating_sub(1))
                }
                "enter" => self.submit(w, cx),
                _ => return,
            }
        } else {
            if cmd
                && matches!(key.key.as_str(), "z" | "y")
                && self.shared_history(shift || key.key == "y", w, cx)
            {
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
                return;
            }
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
                "o" if cmd => Action::Folder,
                "n" if cmd => Action::Ask(Prompt::New),
                "w" if cmd => Action::Close,
                "q" if cmd => Action::Quit,
                "b" if cmd && shift => Action::Build,
                "b" if cmd => Action::ToggleExplorer,
                "j" if cmd => Action::Panel(if self.panel == Panel::Hidden {
                    Panel::Output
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
    fn toolbar(&self, cx: &mut Cx) -> Stateful<Div> {
        let running = self.frame.as_ref().is_some_and(|f| f.running);
        let mut bar = row()
            .id("toolbar")
            .flex_none()
            .h(px(45.))
            .bg(rgb(BASE))
            .border_b_1()
            .border_color(rgb(EDGE))
            .px_2()
            .gap_1()
            .overflow_x_scroll()
            .child(
                row()
                    .px_2()
                    .gap_2()
                    .child(icon("flame", ORANGE))
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child("Ember"),
            )
            .child(action("Files", Action::ToggleExplorer, cx))
            .child(
                action("Commands   F1", Action::Ask(Prompt::Commands), cx)
                    .bg(rgb(BG))
                    .text_color(rgb(MUTED)),
            )
            .child(action("Build", Action::Build, cx))
            .child(action("Test", Action::Tests, cx))
            .child(if running {
                action("Pause", Action::Pause, cx).bg(rgb(0x70532a))
            } else {
                action("Run   F5", Action::Run, cx)
                    .bg(rgb(0x185c50))
                    .text_color(rgb(0xd6fff3))
            })
            .child(action("Debug", Action::Debug, cx));
        if self.frame.is_some() {
            bar = bar
                .child(action("Over", Action::Step(Step::Over), cx))
                .child(action("Into", Action::Step(Step::Into), cx))
                .child(action("Out", Action::Step(Step::Out), cx))
                .child(action("1 op", Action::Step(Step::Instruction), cx))
                .child(action("Stop", Action::Stop, cx).text_color(rgb(RED)));
        }
        bar.child(div().flex_1())
            .child(action("Value", Action::Value, cx))
            .child(action("Hardware", Action::Panel(Panel::Board), cx))
            .child(action("CPU", Action::ToggleInspector, cx))
            .child(
                action("Share", Action::Panel(Panel::Share), cx)
                    .when(self.session.is_some(), |b| b.text_color(rgb(GREEN))),
            )
            .child(action("Ask", Action::Chat, cx).text_color(rgb(GREEN)))
    }
    fn explorer(&self, cx: &mut Cx) -> Div {
        let mut tree = col()
            .id("tree")
            .size_full()
            .overflow_y_scroll()
            .px_1()
            .py_1();
        let mut dirs = BTreeSet::new();
        for p in self
            .project
            .files
            .keys()
            .chain(self.references.keys().filter(|p| !p.starts_with("docs:")))
        {
            let mut prefix = String::new();
            let mut parts = p.split('/').filter(|s| !s.is_empty()).peekable();
            let mut depth = 0.;
            while let Some(part) = parts.next() {
                let folder = parts.peek().is_some();
                prefix.push_str(part);
                prefix.push('/');
                let id = prefix.clone();
                let closed = self.collapsed.contains(&id);
                if folder && dirs.insert(id.clone()) {
                    let name = if part == "std:" {
                        format!("ember-std  ·  {}", project::REV.get(..8).unwrap_or(""))
                    } else {
                        part.to_owned()
                    };
                    tree = tree.child(
                        row()
                            .id(format!("dir-{id}"))
                            .gap_1()
                            .pl(px(7. + depth))
                            .h(px(25.))
                            .flex_none()
                            .cursor_pointer()
                            .child(icon(
                                if closed {
                                    "chevron-right"
                                } else {
                                    "chevron-down"
                                },
                                MUTED,
                            ))
                            .child(name)
                            .hover(|b| b.bg(rgb(ACTIVE)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !s.collapsed.remove(&id) {
                                    s.collapsed.insert(id.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
                if closed {
                    break;
                }
                if !folder {
                    let c = if ember(p) {
                        ORANGE
                    } else if asm(p) {
                        GREEN
                    } else if p.ends_with(".ts") {
                        0x87bfff
                    } else {
                        MUTED
                    };
                    let path = p.clone();
                    tree = tree.child(
                        row()
                            .id(format!("file-{p}"))
                            .gap_2()
                            .pl(px(9. + depth))
                            .pr_2()
                            .h(px(26.))
                            .flex_none()
                            .cursor_pointer()
                            .rounded_md()
                            .when(self.project.active == *p, |b| b.bg(rgb(ACTIVE)))
                            .child(icon(
                                if ember(p) {
                                    "flame"
                                } else if asm(p) {
                                    "braces"
                                } else if p.ends_with(".ts") {
                                    "file-code"
                                } else {
                                    "settings"
                                },
                                c,
                            ))
                            .child(div().flex_1().truncate().child(part.to_owned()))
                            .when(self.project.dirty(p), |b| {
                                b.child(div().text_color(rgb(ORANGE)).child("●"))
                            })
                            .hover(|b| b.bg(rgb(0x263443)))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.act(Action::Open(path.clone()), w, cx)
                            })),
                    );
                }
                depth += 13.;
            }
        }
        col()
            .w(px(self.explorer_width))
            .h_full()
            .bg(rgb(BASE))
            .flex_none()
            .border_r_1()
            .border_color(rgb(EDGE))
            .child(
                row()
                    .px_1()
                    .py_1()
                    .child(title("EXPLORER"))
                    .child(div().flex_1())
                    .child(action("+", Action::Ask(Prompt::New), cx))
                    .child(action("Find", Action::Ask(Prompt::Search), cx)),
            )
            .child(
                button("project", self.project.name.clone(), cx, |s, w, cx| {
                    s.ask(Prompt::Workspace, "", w, cx)
                })
                .mx_1()
                .bg(rgb(BG))
                .text_color(rgb(GREEN))
                .truncate(),
            )
            .child(
                row()
                    .px_1()
                    .py_1()
                    .child(action("Folder", Action::Folder, cx))
                    .child(action("Import", Action::Import, cx))
                    .child(action("ZIP", Action::Zip, cx))
                    .child(action("Save", Action::Save, cx)),
            )
            .child(div().flex_1().min_h_0().child(tree))
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .h(px(35.))
                    .flex_none()
                    .child(action("Rename", Action::Ask(Prompt::Rename), cx))
                    .child(action("Delete", Action::Delete, cx))
                    .child(action("Export", Action::Export, cx)),
            )
    }
    fn source(&self, path: &str, ed: &Entity<EditorState>, cx: &mut Cx) -> Div {
        let view = ed.clone();
        let name = path.to_owned();
        col()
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
            .child(
                Editor::new(ed)
                    .aria_label(path.to_owned())
                    .readonly(!self.project.files.contains_key(path))
                    .appearance(false)
                    .bordered(false)
                    .font_family(MONO)
                    .text_size(px(14.))
                    .size_full(),
            )
    }
    fn document(&self, cx: &mut Cx) -> Div {
        let mut tabs = row()
            .id("tabs")
            .overflow_x_scroll()
            .h(px(34.))
            .flex_none()
            .bg(rgb(BASE))
            .border_b_1()
            .border_color(rgb(EDGE));
        for p in &self.project.tabs {
            let path = p.clone();
            let title = format!(
                "{}{}",
                p.rsplit('/').next().unwrap_or(p),
                if self.project.dirty(p) { "  •" } else { "" }
            );
            tabs = tabs.child(
                row()
                    .flex_none()
                    .h_full()
                    .pr_1()
                    .border_r_1()
                    .border_color(rgb(EDGE))
                    .when(*p == self.project.active, |b| {
                        b.bg(rgb(BG)).border_t_2().border_color(rgb(ORANGE))
                    })
                    .child(button(format!("tab-{p}"), title, cx, move |s, w, cx| {
                        s.open(&path, None, w, cx)
                    }))
                    .child(
                        button(format!("close-{p}"), "×", cx, {
                            let path = p.clone();
                            move |s, w, cx| s.close_tab(&path, w, cx)
                        })
                        .text_color(rgb(MUTED)),
                    ),
            );
        }
        let bar = row()
            .id("entry-bar")
            .overflow_x_scroll()
            .gap_1()
            .flex_none()
            .px_2()
            .h(px(33.))
            .text_color(rgb(MUTED))
            .child(
                button(
                    "entry",
                    format!("Entry   {}", self.project.entry),
                    cx,
                    |s, w, cx| s.ask(Prompt::Entry, "", w, cx),
                )
                .text_color(rgb(TEXT))
                .max_w(px(245.))
                .truncate(),
            )
            .child(div().flex_1())
            .child(action("Docs", Action::Docs, cx))
            .child(
                action("Live ASM", Action::Split, cx)
                    .when(self.live, |b| b.text_color(rgb(GREEN)).bg(rgb(ACTIVE))),
            )
            .when(self.live, |b| {
                b.child(action("Edit copy", Action::CopyAssembly, cx))
            });
        let content = if let Some(ed) = self.current() {
            self.source(&self.project.active, ed, cx)
        } else {
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(div().text_size(px(24.)).child("Ember"))
                .child(action("Open folder", Action::Folder, cx))
                .child(action("New file", Action::Ask(Prompt::New), cx))
                .child(action("Quick open", Action::Ask(Prompt::Open), cx))
        };
        col().flex_1().min_h_0().child(tabs).child(bar).child(
            row()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .child(content)
                .when(self.live, |b| {
                    b.child(
                        self.source(LISTING, &self.listing, cx)
                            .border_l_1()
                            .border_color(rgb(EDGE)),
                    )
                }),
        )
    }
    fn bottom(&self, w: &Window, cx: &mut Cx) -> Div {
        let mut tabs = row()
            .id("panel-tabs")
            .overflow_x_scroll()
            .h(px(33.))
            .flex_none()
            .gap_1()
            .px_1()
            .text_size(px(12.))
            .border_t_1()
            .border_color(rgb(EDGE));
        for (label, p) in [
            ("Output", Panel::Output),
            ("Problems", Panel::Problems),
            ("Memory", Panel::Memory),
            ("Stack", Panel::Stack),
            ("Devices", Panel::Devices),
            ("Board", Panel::Board),
            ("Stages", Panel::Build),
            ("Share", Panel::Share),
            ("Chat", Panel::Chat),
        ] {
            let n = self.output.as_ref().map_or(0, |o| o.diagnostics.len());
            let text = if p == Panel::Problems && n > 0 {
                format!("{label}  {n}")
            } else {
                label.into()
            };
            tabs = tabs.child(
                button(format!("panel-{label}"), text, cx, move |s, w, cx| {
                    s.act(Action::Panel(p), w, cx)
                })
                .text_color(rgb(if p == Panel::Problems && n > 0 {
                    RED
                } else if self.panel == p {
                    GREEN
                } else {
                    MUTED
                }))
                .when(self.panel == p, |b| b.bg(rgb(ACTIVE))),
            );
        }
        let mut panel = col()
            .bg(rgb(BASE))
            .flex_none()
            .when(self.panel != Panel::Hidden, |d| {
                d.child(divider(Divider::Panel, cx))
            })
            .child(tabs);
        if self.panel != Panel::Hidden {
            let body=match self.panel{
                Panel::Share=>self.share_panel(cx),Panel::Chat=>self.chat_panel(cx),
                Panel::Devices=>self.devices(cx),Panel::Board=>self.board(cx),
                Panel::Memory|Panel::Stack=>self.memory_panel(cx),Panel::Build=>self.stages(cx),
                Panel::Problems=>self.problems(cx),
                _=>col().gap_2().px_3().py_2().font_family(MONO).text_size(px(12.))
                    .when(self.logs.is_empty(),|b|b.child(div().text_color(rgb(MUTED)).child("F5  Run      F9  Breakpoint      F10  Step over      F11  Step into      F12  Definition      F1  Commands")))
                    .children(self.logs.iter().map(|l|div().child(l.clone()))),
            };
            let frac = match self.panel {
                Panel::Chat | Panel::Devices | Panel::Board => 0.43,
                Panel::Output | Panel::Problems => 0.18,
                _ => 0.32,
            };
            let height = f32::from(w.viewport_size().height);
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
    fn palette(&self, p: Prompt, cx: &mut Cx) -> Div {
        let choices = self.choices(cx);
        let mut popup = col()
            .w(px(570.))
            .bg(rgb(BASE))
            .border_1()
            .border_color(rgb(EDGE))
            .rounded_lg()
            .shadow_lg()
            .p_2()
            .gap_1()
            .child(
                row()
                    .justify_between()
                    .child(title(p.title()))
                    .child(button("cancel", "Esc", cx, |s, w, cx| s.dismiss(w, cx))),
            )
            .child(Input::new(&self.query));
        if !p.list() {
            popup = popup.child(
                button("submit", "Confirm", cx, |s, w, cx| s.submit(w, cx)).text_color(rgb(GREEN)),
            );
        } else {
            let start = self.choice.saturating_sub(7);
            for (i, (text, a)) in choices.into_iter().enumerate().skip(start).take(10) {
                popup = popup.child(
                    button(format!("choice-{i}"), text, cx, move |s, w, cx| {
                        s.dismiss(w, cx);
                        s.act(a.clone(), w, cx);
                    })
                    .truncate()
                    .when(i == self.choice, |b| {
                        b.bg(rgb(ACTIVE)).text_color(rgb(GREEN))
                    }),
                );
            }
        }
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .pt(px(65.))
            .bg(rgba(0x00000066))
            .child(popup)
    }
}
impl Render for Ide {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let foot = row()
            .h(px(26.))
            .gap_2()
            .px_2()
            .flex_none()
            .border_t_1()
            .border_color(rgb(EDGE))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(GREEN))
                    .child(self.status.clone()),
            )
            .when(self.pacman_command.is_some(), |b| {
                b.child(
                    button("pacman-command", "Copy pacman command", cx, |s, _, cx| {
                        if let Some(command) = &s.pacman_command {
                            cx.write_to_clipboard(ClipboardItem::new_string(command.clone()));
                            s.status =
                                "Copied. Review the command in your terminal before running it."
                                    .into();
                        }
                    })
                    .text_color(rgb(ORANGE)),
                )
            })
            .when_some(self.update.as_ref(), |b, u| {
                b.child(
                    button("install", u.label(), cx, |s, _, cx| s.install_update(cx))
                        .text_color(rgb(ORANGE)),
                )
            })
            .child(
                div()
                    .max_w(px(320.))
                    .truncate()
                    .child(self.project.active.clone()),
            )
            .child(button(
                "line",
                format!("Ln {}", self.source_line),
                cx,
                |s, w, cx| s.ask(Prompt::Line, "", w, cx),
            ))
            .child(action("Manual", Action::Help, cx));
        menus::handlers(col(), cx)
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
                let width = f32::from(w.viewport_size().width);
                let height = f32::from(w.viewport_size().height);
                match s.dragging {
                    Some(Divider::Files) => {
                        s.explorer_width =
                            f32::from(e.position.x).clamp(182., (width * 0.34).max(182.).min(450.))
                    }
                    Some(Divider::Cpu) => {
                        s.cpu_width = (width - f32::from(e.position.x))
                            .clamp(268., (width * 0.38).max(268.).min(480.))
                    }
                    Some(Divider::Panel) => {
                        s.panel_height = Some(height - f32::from(e.position.y) - 63.)
                    }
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
                if s.keyboard.is_some() {
                    s.device_key(&e.keystroke, true, false, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                }
            }))
            .child(self.toolbar(cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.explorer, |b| {
                        b.child(self.explorer(cx))
                            .child(divider(Divider::Files, cx))
                    })
                    .child(
                        col()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .child(self.document(cx))
                            .child(self.bottom(w, cx)),
                    )
                    .when(self.inspector, |b| {
                        b.child(divider(Divider::Cpu, cx)).child(self.cpu(cx))
                    }),
            )
            .child(foot)
            .when_some(self.prompt, |b, p| b.child(self.palette(p, cx)))
    }
}

#[derive(Clone, Copy)]
pub enum Divider {
    Files,
    Cpu,
    Panel,
}
fn divider(which: Divider, cx: &mut Cx) -> Stateful<Div> {
    div()
        .id(("divider", which as usize))
        .flex_none()
        .bg(rgb(EDGE))
        .when(matches!(which, Divider::Panel), |b| {
            b.w_full().h(px(4.)).cursor(gpui::CursorStyle::ResizeUpDown)
        })
        .when(!matches!(which, Divider::Panel), |b| {
            b.h_full()
                .w(px(4.))
                .cursor(gpui::CursorStyle::ResizeLeftRight)
        })
        .hover(|d| d.bg(rgb(GREEN)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, _, cx| {
                s.dragging = Some(which);
                cx.stop_propagation();
            }),
        )
}
