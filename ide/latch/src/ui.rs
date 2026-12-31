use super::*;
use gpui_component::{TitleBar, input::Input, tooltip::Tooltip};

pub(super) fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub(super) fn col() -> Div {
    div().flex().flex_col().min_h_0()
}
pub(super) fn space() -> Div {
    div().flex_1()
}
pub(super) fn bar(t: Palette) -> Div {
    div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(t.rule)
}
pub(super) fn rule(t: Palette) -> Div {
    div().h(px(1.)).w_full().flex_none().bg(t.rule)
}
pub(super) fn dot(c: Hsla, size: f32) -> Div {
    div().size(px(size)).rounded_full().flex_none().bg(c)
}
pub(super) fn glyph(path: &'static str, n: f32, color: Hsla) -> Svg {
    let name = if let Some(key) = path.strip_prefix('@') {
        format!("icons/{key}.svg")
    } else {
        path.to_owned()
    };
    svg().path(name).size(px(n)).flex_none().text_color(color)
}
pub(super) fn btn(id: impl Into<ElementId>, op: Op, c: &Context<Latch>) -> Stateful<Div> {
    let t = theme(c);
    let hover = if matches!(op, Op::Run | Op::Hw(fpga::Action::Build(_))) {
        rgb(0x234fd5).into()
    } else {
        t.soft
    };
    row()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(6.))
        .gap(px(6.))
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.74))
        .on_mouse_down(MouseButton::Left, |_, w, c| {
            w.prevent_default();
            c.stop_propagation()
        })
        .on_click(c.listener(move |s, _, w, c| {
            c.stop_propagation();
            s.perform(op.clone(), w, c)
        }))
}
pub(super) fn icon(
    id: impl Into<ElementId>,
    path: &'static str,
    title: &'static str,
    op: Op,
    c: &Context<Latch>,
) -> Stateful<Div> {
    btn(id, op, c)
        .justify_center()
        .size(px(29.))
        .child(glyph(path, 16., theme(c).sub))
        .tooltip(move |w, c| Tooltip::new(title).build(w, c))
}
pub(super) fn heading(text: &'static str, t: Palette) -> Div {
    row()
        .flex_none()
        .h(px(36.))
        .px(px(13.))
        .text_size(px(10.8))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.sub)
        .child(text)
}
pub(super) fn mono(text: impl Into<SharedString>) -> Div {
    div()
        .font_family("Menlo")
        .text_size(px(12.))
        .truncate()
        .child(text.into())
}
pub(super) fn file_icon(path: &Path, t: Palette) -> Div {
    let ext = path
        .extension()
        .and_then(|a| a.to_str())
        .unwrap_or_default();
    let (txt, color) = match ext {
        "v" | "vh" => ("V", t.accent),
        "sv" | "svh" => ("SV", t.violet),
        _ => ("01", t.green),
    };
    row()
        .w(px(17.))
        .justify_center()
        .text_size(px(if txt == "V" { 13.5 } else { 10.8 }))
        .font_weight(FontWeight::BOLD)
        .text_color(color)
        .child(txt)
}
pub(super) fn signal_label(v: &sim::Signal) -> String {
    if v.width > 1 {
        format!("{}[{}:0]", v.name, v.width - 1)
    } else {
        v.name.clone()
    }
}
pub(super) fn hex(bits: &str) -> String {
    if bits.len() == 1 {
        return bits.into();
    }
    if bits.len() > 64 {
        return format!("…{}", hex(&bits[bits.len() - 32..]));
    }
    u64::from_str_radix(bits, 2)
        .map(|n| format!("0x{n:0w$X}", w = bits.len().div_ceil(4)))
        .unwrap_or("X".into())
}
fn disclosure(
    id: (&'static str, usize),
    key: String,
    open: bool,
    c: &Context<Latch>,
) -> Stateful<Div> {
    btn(id, Op::Folder(key), c)
        .w(px(18.))
        .h(px(23.))
        .px(px(0.))
        .justify_center()
        .child(glyph(
            if open {
                "@chevron-down"
            } else {
                "@chevron-right"
            },
            13.,
            theme(c).sub,
        ))
}
impl Latch {
    fn panel_sizes(&self, width: f32) -> (f32, f32) {
        let show_right = self.right && !self.zoomed;
        let room = width - 345.;
        let max_left = if show_right { room - 230. } else { room };
        let left = if self.explorer && !self.zoomed {
            self.left_width.clamp(160., max_left.clamp(160., 500.))
        } else {
            0.
        };
        let right = if show_right {
            self.right_width
                .clamp(230., (room - left).clamp(230., 540.))
        } else {
            0.
        };
        (left, right)
    }
    fn title(&self, w: &Window, c: &Context<Self>) -> impl IntoElement + use<> {
        let t = theme(c);
        let tight = w.viewport_size().width < px(1160.);
        let status = if self.busy {
            "Building…"
        } else if self.failed {
            "Error"
        } else if self.stale {
            "Build required"
        } else if self.playing {
            "Running"
        } else if self.paused_at.is_some() {
            "Breakpoint"
        } else if self.now >= self.trace.duration_ns {
            "Finished"
        } else {
            "Paused"
        };
        let state = if self.failed {
            t.red
        } else if self.busy || self.stale {
            t.faint
        } else if self.playing {
            t.green
        } else {
            rgb(0xed982f).into()
        };
        let styles = ["System", "Light", "Dark"];
        let appearance = format!("{} appearance · Click to cycle", styles[self.appearance]);
        let target = if self.top.is_empty() {
            "Select top".to_owned()
        } else {
            self.top.clone()
        };
        let run = if self.playing { "Pause" } else { "Run" };
        TitleBar::new()
            .h(px(50.))
            .pl(px(if w.is_fullscreen() || !cfg!(target_os = "macos") {
                4.
            } else {
                85.
            }))
            .pr(px(10.))
            .bg(t.dim)
            .border_color(t.rule)
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        row()
                            .size(px(25.))
                            .justify_center()
                            .bg(rgb(0x365fe9))
                            .rounded(px(7.))
                            .child(glyph("latch", 22., white())),
                    )
                    .when(!tight, |d| {
                        d.child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::BOLD)
                                .child("Ember RTL"),
                        )
                    })
                    .child(bar(t))
                    .child(icon(
                        "explorer",
                        "@panel-left",
                        "Toggle explorer   ⌘1",
                        Op::Nav,
                        c,
                    ))
                    .child(
                        btn("project", Op::Modal(Popup::Project), c)
                            .pl(px(0.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                div()
                                    .max_w(px(if tight { 90. } else { 153. }))
                                    .truncate()
                                    .child(label(&self.source)),
                            )
                            .child(glyph("@chevron-down", 13., t.sub)),
                    ),
            )
            .child(
                row()
                    .gap(px(2.))
                    .child(icon("build", "hammer", "Save and build   ⌘B", Op::Build, c).mr(px(3.)))
                    .child(
                        btn("play", Op::Run, c)
                            .h(px(30.))
                            .w(px(81.))
                            .justify_center()
                            .rounded(px(7.))
                            .bg(rgb(0x335de7))
                            .text_color(white())
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(self.busy, |d| d.opacity(0.55))
                            .child(glyph(
                                if self.playing { "pause" } else { "play" },
                                15.,
                                white(),
                            ))
                            .child(run)
                            .mr(px(5.))
                            .tooltip(|w, c| Tooltip::new("Run / pause   ⌘R").build(w, c)),
                    )
                    .child(icon("back", "prev", "Previous edge   ⇧F10", Op::Back, c))
                    .child(icon("step", "next", "Step one edge   F10", Op::Step, c))
                    .child(icon(
                        "restart",
                        "reset",
                        "Restart with current inputs   ⇧⌘R",
                        Op::Restart,
                        c,
                    ))
                    .child(
                        btn("loop", Op::Loop, c)
                            .size(px(29.))
                            .justify_center()
                            .when(self.looped, |d| d.bg(t.select))
                            .child(glyph(
                                "loop",
                                17.,
                                if self.looped { t.accent } else { t.sub },
                            ))
                            .tooltip(|w, c| {
                                Tooltip::new("Loop playback · Hold inputs on restart   ⌥⌘R")
                                    .build(w, c)
                            }),
                    )
                    .child(bar(t))
                    .child(
                        btn("time", Op::Modal(Popup::Time), c)
                            .gap(px(8.))
                            .w(px(152.))
                            .text_color(t.sub)
                            .child(dot(state, 7.))
                            .child(status)
                            .when(!self.busy && !self.stale, |d| {
                                d.child(mono(format!("{} ns", self.now)).text_color(t.ink))
                            }),
                    ),
            )
            .child(
                row()
                    .gap(px(5.))
                    .child(
                        btn("target", Op::Modal(Popup::Targets), c)
                            .bg(t.bg)
                            .border_1()
                            .border_color(t.rule)
                            .text_color(t.sub)
                            .child(glyph("chip", 15., t.sub))
                            .child(
                                div()
                                    .truncate()
                                    .max_w(px(if tight { 80. } else { 150. }))
                                    .child(target),
                            )
                            .child(glyph("@chevron-down", 12., t.sub))
                            .tooltip(|w, c| Tooltip::new("Simulation top module").build(w, c)),
                    )
                    .child(
                        btn("commands", Op::Modal(Popup::Commands), c)
                            .text_color(t.sub)
                            .child(glyph("@square-terminal", 16., t.sub))
                            .when(!tight, |d| d.child("⌘ K"))
                            .tooltip(|w, c| Tooltip::new("Command palette   ⌘K").build(w, c)),
                    )
                    .when(!tight, |d| {
                        d.child(
                            btn("theme", Op::Appearance, c)
                                .child(glyph(
                                    if c.theme().is_dark() { "@moon" } else { "@sun" },
                                    16.,
                                    t.sub,
                                ))
                                .tooltip(move |w, c| Tooltip::new(appearance.clone()).build(w, c)),
                        )
                    })
                    .child(icon(
                        "right",
                        "@panel-right",
                        "Toggle inspector   ⌘2",
                        Op::Right,
                        c,
                    )),
            )
    }

    fn explorer(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let mut tree = col().id("files").flex_1().min_h_0().overflow_y_scroll();
        let mut groups = BTreeMap::<String, Vec<usize>>::new();
        for (i, d) in self.docs.iter().enumerate() {
            let folder = d
                .path
                .parent()
                .and_then(|p| p.strip_prefix(&self.root).ok())
                .unwrap_or(Path::new(""));
            groups
                .entry(folder.display().to_string())
                .or_default()
                .push(i);
        }
        let mut number = 0usize;
        let mut file_area = col().flex_none().px(px(7.)).pb(px(12.));
        for (idx, (folder, children)) in groups.into_iter().enumerate() {
            let indent = !folder.is_empty();
            if indent {
                let open = !self.collapsed.contains(&folder);
                file_area = file_area.child(
                    btn(("dir", idx), Op::Folder(folder.clone()), c)
                        .child(glyph(
                            if open {
                                "@chevron-down"
                            } else {
                                "@chevron-right"
                            },
                            13.,
                            t.sub,
                        ))
                        .child(glyph(
                            if open { "@folder-open" } else { "@folder" },
                            15.,
                            t.sub,
                        ))
                        .child(div().truncate().child(folder)),
                );
                if !open {
                    continue;
                }
            }
            for i in children {
                let d = &self.docs[i];
                let path = d.path.display().to_string();
                let key = format!("file:{i}");
                let open = !self.collapsed.contains(&key);
                let pad = if indent { 17. } else { 0. };
                file_area = file_area.child(
                    row()
                        .flex_none()
                        .pl(px(pad))
                        .when(!d.lines.is_empty(), |b| {
                            b.child(disclosure(("file-toggle", i), key, open, c))
                        })
                        .when(d.lines.is_empty(), |b| b.child(div().w(px(18.))))
                        .child(
                            btn(("file", i), Op::Tab(i), c)
                                .flex_1()
                                .min_w_0()
                                .when(i == self.active, |b| {
                                    b.bg(t.select)
                                        .text_color(t.accent)
                                        .font_weight(FontWeight::MEDIUM)
                                })
                                .child(file_icon(&d.path, t))
                                .child(div().truncate().child(label(&d.path)))
                                .when(d.dirty, |b| b.child(space()).child(dot(t.accent, 6.)))
                                .tooltip(move |w, c| Tooltip::new(path.clone()).build(w, c)),
                        ),
                );
                if !open {
                    continue;
                }
                for (name, line) in &d.lines {
                    let id = number;
                    number += 1;
                    let top = !self.imported && *name == self.top;
                    let bench = self
                        .tests
                        .benches
                        .iter()
                        .any(|b| b.top == *name && b.path == d.path);
                    let hint = format!("Go to {name} · Line {line}");
                    file_area = file_area.child(
                        row()
                            .flex_none()
                            .pl(px(pad + 30.))
                            .child(
                                btn(("module", id), Op::Line(i, *line), c)
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(24.))
                                    .text_size(px(12.))
                                    .text_color(if top { t.accent } else { t.sub })
                                    .child(glyph(
                                        "box",
                                        14.,
                                        if bench { t.green } else { t.violet },
                                    ))
                                    .child(div().truncate().child(name.clone()))
                                    .tooltip(move |w, c| Tooltip::new(hint.clone()).build(w, c)),
                            )
                            .when(bench, |b| {
                                b.child(
                                    btn(("bench", id), Op::ChooseBench(Some(name.clone())), c)
                                        .size(px(22.))
                                        .px(px(2.))
                                        .justify_center()
                                        .child(glyph("test", 14., t.green))
                                        .tooltip(|w, c| {
                                            Tooltip::new("Select in Tests").build(w, c)
                                        }),
                                )
                            })
                            .child(
                                btn(("simulate", id), Op::Target(i, name.clone()), c)
                                    .size(px(22.))
                                    .px(px(2.))
                                    .justify_center()
                                    .when(top, |d| d.bg(t.select))
                                    .child(glyph(
                                        "target",
                                        15.,
                                        if top { t.accent } else { t.faint },
                                    ))
                                    .tooltip(|w, c| {
                                        Tooltip::new("Set as simulation top and build").build(w, c)
                                    }),
                            ),
                    );
                }
            }
        }
        tree = tree
            .child(file_area)
            .child(rule(t))
            .child(heading("HIERARCHY", t));
        let mut nodes = col().flex_none().px(px(7.)).pb(px(8.));
        let fallback = [(self.top.clone(), false)];
        let scopes = if (self.stale || self.scopes.is_empty()) && !self.top.is_empty() {
            &fallback[..]
        } else {
            &self.scopes[..]
        };
        for (i, (scope, has_children)) in scopes.iter().enumerate() {
            if scope
                .match_indices('.')
                .any(|(n, _)| self.collapsed.contains(&format!("scope:{}", &scope[..n])))
            {
                continue;
            }
            let level = scope.matches('.').count();
            let title = scope.rsplit('.').next().unwrap_or(scope).to_owned();
            let full = scope.to_owned();
            let op = if level == 0 && !self.imported {
                self.docs
                    .iter()
                    .enumerate()
                    .find_map(|(i, d)| {
                        d.lines
                            .iter()
                            .find(|(m, _)| m == &title)
                            .map(|p| Op::Line(i, p.1))
                    })
                    .unwrap_or(Op::Scope(full.clone()))
            } else {
                Op::Scope(full.clone())
            };
            let key = format!("scope:{scope}");
            let expanded = !self.collapsed.contains(&key);
            nodes = nodes.child(
                row()
                    .flex_none()
                    .pl(px(level.min(5) as f32 * 14.))
                    .when(*has_children, |b| {
                        b.child(disclosure(("tree", i), key, expanded, c))
                    })
                    .when(!*has_children, |b| b.child(div().w(px(18.))))
                    .child(
                        btn(("scope", i), op, c)
                            .flex_1()
                            .min_w_0()
                            .child(glyph(
                                "box",
                                15.,
                                if level == 0 { t.violet } else { t.accent },
                            ))
                            .child(div().truncate().child(title))
                            .when(level == 0, |b| {
                                b.child(space()).child(
                                    div().text_size(px(10.)).text_color(t.faint).child("TOP"),
                                )
                            })
                            .tooltip(move |w, c| Tooltip::new(full.clone()).build(w, c)),
                    ),
            );
        }
        tree = tree.child(nodes);
        let mut points = col()
            .id("breaks")
            .overflow_y_scroll()
            .max_h(px(100.))
            .flex_shrink_0()
            .px(px(7.))
            .pb(px(9.));
        let mut n = 0usize;
        for (i, d) in self.docs.iter().enumerate() {
            for &line in &d.breaks {
                let covered = self.trace.hits.contains_key(&(d.path.clone(), line));
                let detail = if self.stale {
                    "Build to resolve breakpoint".to_owned()
                } else if covered {
                    format!(
                        "{} hits · Click to go to line",
                        self.trace.hits_at(&d.path, line).len()
                    )
                } else {
                    "No coverage for this line in the current trace".into()
                };
                points = points.child(
                    row()
                        .flex_none()
                        .child(
                            btn(("remove", n), Op::Break(i, line), c)
                                .child(dot(t.red, 9.))
                                .tooltip(|w, c| Tooltip::new("Remove breakpoint").build(w, c)),
                        )
                        .child(
                            btn(("line", n), Op::Line(i, line), c)
                                .flex_1()
                                .child(div().truncate().child(label(&d.path)))
                                .child(space())
                                .child(mono(line.to_string()).text_color(t.sub))
                                .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c)),
                        ),
                );
                n += 1;
            }
        }
        col()
            .w(px(width))
            .flex_none()
            .bg(t.dim)
            .border_r_1()
            .border_color(t.rule)
            .child(
                heading("EXPLORER", t)
                    .pr(px(6.))
                    .child(space())
                    .child(icon("new", "@plus", "New file   ⌘N", Op::NewFile, c))
                    .child(icon(
                        "open",
                        "@folder-open",
                        "Open file or folder   ⌘O",
                        Op::Open,
                        c,
                    )),
            )
            .child(tree)
            .child(rule(t))
            .child(
                heading("BREAKPOINTS", t)
                    .child(space())
                    .child(n.to_string()),
            )
            .child(points)
    }
    fn center(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let mut area = col().min_w_0().flex_1().bg(t.bg).overflow_hidden();
        let Some(doc) = self.docs.get(self.active) else {
            return area
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child("No source files open")
                .child(
                    btn("first", Op::NewFile, c)
                        .bg(t.select)
                        .text_color(t.accent)
                        .child("New Verilog file…"),
                );
        };
        let mut tabs = row()
            .id("tabs")
            .track_scroll(&self.tab_scroll)
            .flex_1()
            .h_full()
            .overflow_x_scroll();
        for &i in &self.tabs {
            let d = &self.docs[i];
            tabs = tabs.child(
                btn(("tab", i), Op::Tab(i), c)
                    .h_full()
                    .px(px(13.))
                    .rounded_none()
                    .border_r_1()
                    .border_color(t.rule)
                    .text_color(t.sub)
                    .when(i == self.active, |b| {
                        b.bg(t.bg)
                            .border_t_2()
                            .border_color(t.accent)
                            .border_r_0()
                            .text_color(t.ink)
                    })
                    .child(file_icon(&d.path, t))
                    .child(label(&d.path))
                    .when(d.dirty, |b| b.child(dot(t.accent, 6.)))
                    .when(self.tabs.len() > 1 && i == self.active, |b| {
                        b.child(
                            btn("tab-close", Op::CloseTab, c)
                                .size(px(17.))
                                .px_0()
                                .justify_center()
                                .child(glyph("@close", 13., t.faint)),
                        )
                    }),
            );
        }
        let a = doc
            .path
            .parent()
            .and_then(|p| p.strip_prefix(&self.root).ok())
            .map(|p| p.display().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| label(&self.root));
        area = area
            .child(
                row()
                    .h(px(39.))
                    .flex_none()
                    .bg(t.dim)
                    .border_b_1()
                    .border_color(t.rule)
                    .child(tabs)
                    .child(
                        icon(
                            "maximize",
                            if self.zoomed {
                                "@minimize"
                            } else {
                                "@maximize"
                            },
                            "Focus editor   ⇧⌘F",
                            Op::Focus,
                            c,
                        )
                        .mx(px(5.)),
                    ),
            )
            .child(
                row()
                    .flex_none()
                    .h(px(30.))
                    .gap(px(8.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(t.rule)
                    .text_size(px(11.5))
                    .text_color(t.sub)
                    .child(div().truncate().child(a))
                    .child(glyph("@chevron-right", 12., t.faint))
                    .child(div().truncate().child(label(&doc.path)))
                    .when_some(
                        doc.lines
                            .iter()
                            .rev()
                            .find(|(_, line)| *line <= doc.editor.read(c).position(c).0)
                            .or(doc.lines.first()),
                        |b, (m, _)| {
                            b.child(glyph("@chevron-right", 12., t.faint))
                                .child(glyph("box", 14., t.violet))
                                .child(m.clone())
                        },
                    ),
            );
        area.child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(doc.editor.clone()),
        )
    }

    fn sidebar(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let mut tabs = row()
            .h(px(39.))
            .flex_none()
            .border_b_1()
            .border_color(t.rule)
            .bg(t.dim);
        for (i, (text, ico)) in [("Live I/O", "board"), ("Inspect", "@inspector")]
            .iter()
            .enumerate()
        {
            tabs = tabs.child(
                btn(("io", i), Op::Inspect(i == 1), c)
                    .h_full()
                    .flex_1()
                    .justify_center()
                    .rounded_none()
                    .text_color(t.sub)
                    .font_weight(FontWeight::MEDIUM)
                    .when((i == 1) == self.inspect, |d| {
                        d.bg(t.bg)
                            .border_t_2()
                            .border_color(t.accent)
                            .text_color(t.ink)
                    })
                    .child(glyph(ico, 16., t.sub))
                    .child(*text),
            )
        }
        let panel = col()
            .w(px(width))
            .border_l_1()
            .border_color(t.rule)
            .flex_none()
            .child(tabs);
        if self.trace.signals.is_empty() {
            return panel.child(
                col()
                    .flex_1()
                    .p(px(15.))
                    .gap(px(12.))
                    .text_color(t.sub)
                    .child(if self.busy {
                        "Compiling simulation…"
                    } else {
                        "Build to view signals and drive inputs."
                    })
                    .when(!self.busy, |b| {
                        b.child(
                            btn("runmodel", Op::Build, c)
                                .justify_center()
                                .bg(t.select)
                                .text_color(t.accent)
                                .child("Build simulation   ⌘B"),
                        )
                    }),
            );
        }
        if self.inspect {
            return panel.child(self.signal_browser(c));
        }
        let mut live = col().id("live").flex_1().overflow_y_scroll();
        let board = self.board.and_then(|i| self.trace.signals.get(i));
        if let Some(sig) = board {
            let bits = sig.value_at(self.now);
            let value = if bits.len() > 8 {
                hex(bits)
            } else {
                format!("{}'b{}", sig.width, bits)
            };
            live = live.child(
                col()
                    .flex_none()
                    .p(px(14.))
                    .pb(px(9.))
                    .gap(px(6.))
                    .child(
                        img(board::display(bits))
                            .w(px((width - 30.).min(320.)))
                            .h(px((width - 30.).min(320.) * 122. / 236.))
                            .rounded(px(8.)),
                    )
                    .child(
                        btn("assign", Op::Modal(Popup::Board), c)
                            .px(px(1.))
                            .min_w_0()
                            .child(mono(signal_label(sig)))
                            .child(glyph("@chevron-down", 12., t.faint))
                            .child(space())
                            .child(mono(value).text_color(t.green))
                            .tooltip(|w, c| {
                                Tooltip::new(
                                    "Select a signal · LEDs and HEX show the low four bits",
                                )
                                .build(w, c)
                            }),
                    ),
            );
        }
        let inputs = &self.trace.inputs;
        if inputs.iter().any(|p| !sim::clock(&p.name)) {
            live =
                live.child(rule(t))
                    .child(heading("INPUTS", t).child(space()).when(
                        !self.drives.is_empty(),
                        |b| {
                            b.child(
                                btn("release", Op::Release, c)
                                    .text_color(t.accent)
                                    .child("Release"),
                            )
                        },
                    ));
            let mut ins = col().flex_none().px(px(9.)).pb(px(10.));
            for (i, port) in inputs
                .iter()
                .enumerate()
                .filter(|(_, p)| !sim::clock(&p.name))
            {
                let name = port.name.clone();
                let v = self
                    .trace
                    .signals
                    .iter()
                    .find(|s| s.name == name)
                    .and_then(|s| u64::from_str_radix(s.value_at(self.now), 2).ok())
                    .unwrap_or_else(|| sim::default_value(&name, self.now));
                let forced = self
                    .drives
                    .iter()
                    .any(|d| d.signal == name && d.at_ns <= self.now);
                let action = if port.width == 1 {
                    Op::Drive(name.clone(), 1 - v)
                } else {
                    Op::Modal(Popup::Value(name.clone(), port.width))
                };
                let on = v != 0;
                ins = ins.child(
                    btn(("port", i), action, c)
                        .h(px(34.))
                        .gap(px(10.))
                        .when(self.busy || self.stale, |b| b.opacity(0.55))
                        .child(mono(name))
                        .child(space())
                        .when(forced, |d| {
                            d.child(div().text_color(t.amber).text_size(px(11.)).child("forced"))
                        })
                        .child(mono(if port.width == 1 {
                            v.to_string()
                        } else {
                            format!("0x{v:X}")
                        }))
                        .when(port.width == 1, |b| {
                            b.child(
                                row()
                                    .w(px(31.))
                                    .h(px(18.))
                                    .rounded_full()
                                    .p(px(3.))
                                    .bg(if on { rgb(0x335de7).into() } else { t.faint })
                                    .when(on, |s| s.justify_end())
                                    .child(dot(white(), 12.)),
                            )
                        })
                        .when(port.width > 1, |b| {
                            b.child(glyph("@chevron-right", 13., t.sub))
                        }),
                );
            }
            live = live.child(ins);
        }
        let mut outs = col().flex_none().px(px(8.)).pb(px(10.));
        for (i, sig) in self
            .trace
            .signals
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.path.matches('.').count() <= 1 && !inputs.iter().any(|v| v.name == s.name)
            })
            .take(32)
        {
            outs = outs.child(
                btn(("watch", i), Op::Signal(i), c)
                    .h(px(28.))
                    .child(mono(sig.name.clone()))
                    .child(space())
                    .child(mono(hex(sig.value_at(self.now))).text_color(t.green)),
            );
        }
        live = live
            .child(rule(t))
            .child(
                heading("SIGNALS", t).child(space()).child(
                    btn("all-signals", Op::Inspect(true), c)
                        .text_color(t.accent)
                        .child("View all"),
                ),
            )
            .child(outs);
        panel.child(live)
    }
    pub(super) fn vertical_divider(
        &self,
        id: &'static str,
        divider: Divider,
        x: f32,
        c: &Context<Self>,
    ) -> Stateful<Div> {
        let t = theme(c);
        div()
            .id(id)
            .absolute()
            .left(px(x - 3.))
            .top_0()
            .h_full()
            .w(px(6.))
            .cursor(CursorStyle::ResizeLeftRight)
            .hover(move |s| s.bg(t.accent.opacity(0.25)))
            .when(self.resizing == Some(divider), |b| {
                b.bg(t.accent.opacity(0.4))
            })
            .on_mouse_down(
                MouseButton::Left,
                c.listener(move |s, e: &MouseDownEvent, w, c| {
                    w.prevent_default();
                    c.stop_propagation();
                    if e.click_count == 2 {
                        match divider {
                            Divider::Left => s.left_width = 217.,
                            Divider::Right => s.right_width = 266.,
                            Divider::Board => s.fpga.board_fraction = fpga::DEFAULT_BOARD_FRACTION,
                            Divider::Bottom => unreachable!("horizontal divider"),
                        }
                        s.resizing = None;
                    } else {
                        s.resizing = Some(divider);
                    }
                    c.notify()
                }),
            )
    }

    fn dock(&self, height: f32, width: f32, c: &Context<Self>) -> Div {
        let compact = width < 1130.;
        let t = theme(c);
        let mut head = row()
            .h(px(38.))
            .flex_none()
            .pr(px(9.))
            .bg(t.dim)
            .border_b_1()
            .border_color(t.rule);
        for (i, (title, ico, tab)) in [
            ("Waveforms", "wave", DockTab::Waves),
            ("Console", "terminal", DockTab::Console),
            ("Tests", "test", DockTab::Tests),
            ("Hardware", "chip", DockTab::Hardware),
            ("Lab", "terminal", DockTab::Lab),
        ]
        .iter()
        .enumerate()
        {
            let sel = self.tab == *tab;
            let color = if sel { t.accent } else { t.sub };
            head = head.child(
                btn(
                    ("dock", i),
                    if i == 4 {
                        Op::Lab
                    } else if i == 3 {
                        Op::Hw(fpga::Action::Show)
                    } else if i == 2 {
                        Op::Tests
                    } else {
                        Op::ShowConsole(i == 1)
                    },
                    c,
                )
                .rounded_none()
                .px(px(if compact { 7. } else { 13. }))
                .h_full()
                .text_color(color)
                .font_weight(FontWeight::MEDIUM)
                .when(!compact || sel, |b| b.child(glyph(ico, 16., color)))
                .child(*title)
                .when(sel, |b| b.border_b_2().border_color(t.accent))
                .when(i == 2, |b| {
                    b.when_some(self.tests.indicator(t), |b, color| b.child(dot(color, 7.)))
                })
                .when(i == 3, |b| {
                    b.when_some(self.fpga.indicator(t), |b, v| b.child(dot(v, 7.)))
                })
                .when(i == 1 && self.failed, |b| b.child(dot(t.red, 7.))),
            );
        }
        head = head.child(space()).when(
            !matches!(self.tab, DockTab::Tests | DockTab::Hardware | DockTab::Lab)
                && self.stale
                && !self.busy
                && !self.trace.signals.is_empty(),
            |d| {
                d.child(
                    btn("stale", Op::Build, c)
                        .text_color(t.amber)
                        .child(if compact {
                            "Rebuild"
                        } else {
                            "Trace out of date · Rebuild"
                        }),
                )
            },
        );
        if self.tab == DockTab::Lab {
            head = head.child(
                btn("stage-fs", Op::Hw(fpga::Action::PackLab), c)
                    .px_2()
                    .text_color(t.accent)
                    .child("Pack routed design"),
            );
        } else if self.tab == DockTab::Hardware {
            head = head.child(self.hardware_controls(c))
        } else if self.tab == DockTab::Tests {
            head = head.child(self.test_controls(c))
        } else if self.tab == DockTab::Console {
            head = head.child(icon("copy", "@copy", "Copy log", Op::Copy, c))
        } else {
            head = head
                .when(!self.trace.signals.is_empty(), |d| {
                    d.child(self.waveform_controls(c))
                })
                .child(
                    btn("format", Op::Radix, c)
                        .text_color(t.sub)
                        .child(self.waves.read(c).radix())
                        .child(glyph("@chevron-down", 11., t.faint))
                        .tooltip(|w, c| Tooltip::new("Cycle Hex / Dec / Signed / Bin").build(w, c)),
                )
                .child(bar(t))
                .child(icon("minus", "zoom-out", "Zoom out", Op::ZoomOut, c))
                .child(icon("plus", "zoom-in", "Zoom in", Op::ZoomIn, c))
                .child(icon("fit", "fit", "Fit trace   ⌘0", Op::Fit, c))
                .child(bar(t))
                .child(icon("export", "download", "Export VCD", Op::Export, c));
        }
        head = head.child(icon(
            "collapse",
            "@chevron-down",
            "Hide panel   ⌘J",
            Op::Dock,
            c,
        ));
        let mut body = col()
            .h(px(height))
            .flex_none()
            .relative()
            .border_t_1()
            .border_color(t.rule)
            .child(head);
        if self.tab == DockTab::Lab {
            body = body.child(self.lab_view(width, c));
        } else if self.tab == DockTab::Hardware {
            body = body.child(self.hardware_body(width, c))
        } else if self.tab == DockTab::Tests {
            body = body.child(self.test_body(c));
        } else if self.tab == DockTab::Console {
            let mut log = col()
                .id("console")
                .overflow_y_scroll()
                .overflow_x_scroll()
                .flex_1()
                .p(px(12.))
                .font_family("Menlo")
                .text_size(px(12.))
                .line_height(px(20.));
            for (i, line) in self.log.lines().take(600).enumerate() {
                let color = if line.contains("%Error") || line.contains("failed") {
                    t.red
                } else if line.contains("%Warning") {
                    t.amber
                } else if line.contains("PASS") || line.contains("ready") {
                    t.green
                } else {
                    t.ink
                };
                let line = line.to_string();
                let dest = self.diagnostics.iter().find(|d| {
                    line.contains(&format!("{}:{}:", self.docs[d.0].path.display(), d.1))
                });
                let entry = div()
                    .id(("log", i))
                    .flex_none()
                    .text_color(color)
                    .whitespace_nowrap()
                    .child(line)
                    .when_some(dest, |b, d| {
                        let (index, n) = (d.0, d.1);
                        b.cursor_pointer()
                            .hover(|a| a.underline())
                            .on_click(c.listener(move |s, _, w, c| s.navigate(index, n, 1, w, c)))
                    });
                log = log.child(entry)
            }
            body = body.child(log)
        } else if self.trace.signals.is_empty() {
            body = body.child(
                row()
                    .flex_1()
                    .justify_center()
                    .gap(px(12.))
                    .text_color(t.sub)
                    .child(glyph("wave", 21., t.faint))
                    .child(if self.busy {
                        "Building the Verilator model…"
                    } else {
                        "No trace loaded"
                    })
                    .when(!self.busy, |b| {
                        b.child(
                            btn("init", Op::Build, c)
                                .bg(t.select)
                                .text_color(t.accent)
                                .child("Build   ⌘B"),
                        )
                        .child(btn("import", Op::Import, c).child("Import VCD…"))
                    }),
            )
        } else {
            body = body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(self.waves.clone()),
            )
        }
        body.child(
            div()
                .id("resize")
                .absolute()
                .top(px(-3.))
                .h(px(6.))
                .w_full()
                .cursor(CursorStyle::ResizeUpDown)
                .hover(|s| s.bg(t.accent.opacity(0.22)))
                .on_mouse_down(
                    MouseButton::Left,
                    c.listener(|s, _, w, c| {
                        w.prevent_default();
                        c.stop_propagation();
                        s.resizing = Some(Divider::Bottom);
                        c.notify()
                    }),
                ),
        )
    }
    fn footer(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let errors = self.log.matches("%Error").count().max(self.failed as usize);
        let warnings = self.log.matches("%Warning").count();
        let tool = self
            .tool
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or("Install Verilator 5".into());
        let status = if self.tool.is_some() { t.green } else { t.red };
        let mut foot = row()
            .h(px(28.))
            .flex_none()
            .px(px(9.))
            .gap(px(7.))
            .border_t_1()
            .border_color(t.rule)
            .bg(t.dim)
            .text_size(px(11.5))
            .text_color(t.sub);
        foot = foot
            .child(
                btn("engine", Op::ShowConsole(true), c)
                    .h(px(23.))
                    .text_color(status)
                    .child(glyph(
                        if self.tool.is_some() {
                            "@circle-check"
                        } else {
                            "@circle-x"
                        },
                        14.,
                        status,
                    ))
                    .child(if self.tool.is_some() {
                        "Verilator"
                    } else {
                        "Verilator missing"
                    })
                    .tooltip(move |w, c| Tooltip::new(tool.clone()).build(w, c)),
            )
            .child(
                btn("issues", Op::ShowConsole(true), c)
                    .h(px(23.))
                    .child(glyph(
                        "@circle-x",
                        13.,
                        if errors > 0 { t.red } else { t.sub },
                    ))
                    .child(errors.to_string())
                    .child(glyph(
                        "@triangle-alert",
                        13.,
                        if warnings > 0 { t.amber } else { t.sub },
                    ))
                    .child(warnings.to_string()),
            )
            .when(self.imported, |d| d.child("VCD playback"))
            .when(self.busy, |d| d.child("Building…"))
            .when(self.failed, |d| {
                d.child(
                    div()
                        .max_w(px(270.))
                        .truncate()
                        .text_color(t.red)
                        .child(self.last_error.clone().unwrap_or_default()),
                )
            })
            .child(space());
        if let Some(d) = self.docs.get(self.active) {
            let (l, col) = d.editor.read(c).position(c);
            let lang = match d.path.extension().and_then(|s| s.to_str()) {
                Some("v" | "vh") => "Verilog",
                Some("sv" | "svh") => "SystemVerilog",
                _ => "Memory",
            };
            foot = foot
                .child(
                    btn("pos", Op::Jump, c)
                        .h(px(23.))
                        .child(format!("Ln {l}, Col {col}")),
                )
                .child("Spaces: 2")
                .child(bar(t))
                .child(lang);
        }
        foot.child(
            btn("cycles", Op::Modal(Popup::Cycles), c)
                .h(px(23.))
                .child(glyph("clock", 13., t.sub))
                .child(format!("{} cycles", self.cycles)),
        )
        .child(
            icon(
                "dockshow",
                "@panel-bottom",
                "Toggle panel   ⌘J",
                Op::Dock,
                c,
            )
            .size(px(22.)),
        )
    }
    fn popup(&self, kind: &Popup, c: &Context<Self>) -> Div {
        let t = theme(c);
        let title = match kind {
            Popup::Commands => "Commands".into(),
            Popup::Hardware(pick) => pick.title(),
            Popup::Files => "Quick open".into(),
            Popup::Benches => "Testbench · Independent of simulation top".into(),
            Popup::Targets => "Simulation top · Build on selection".into(),
            Popup::Board => "Display signal".into(),
            Popup::Project => "Project".into(),
            Popup::Jump => "Go to line".into(),
            Popup::Time => format!("Go to time · 0–{} ns", self.trace.duration_ns),
            Popup::Value(k, n) => format!("Drive {k} · {n} bits"),
            Popup::Cycles => format!("Simulation length · {} cycles", self.cycles),
        };
        let choices = self.entries(c);
        let mut popup = col()
            .w(px(434.))
            .bg(t.bg)
            .border_1()
            .border_color(t.rule)
            .shadow_lg()
            .rounded(px(12.))
            .p(px(12.))
            .gap(px(8.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                row()
                    .h(px(24.))
                    .pl(px(4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .child(space())
                    .child(icon("dismiss", "@close", "Dismiss", Op::Dismiss, c)),
            )
            .child(Input::new(&self.query));
        let mut list = col()
            .id("choices")
            .track_scroll(&self.choice_scroll)
            .max_h(px(299.))
            .overflow_y_scroll();
        if choices.is_empty()
            && (matches!(kind,Popup::Hardware(pick) if !pick.freeform())
                || matches!(
                    kind,
                    Popup::Commands
                        | Popup::Files
                        | Popup::Targets
                        | Popup::Benches
                        | Popup::Project
                        | Popup::Board
                ))
        {
            list = list.child(div().p_2().text_color(t.sub).child("No matches"));
        }
        for (i, (name, key, action)) in choices.into_iter().enumerate() {
            list = list.child(
                btn(("choice", i), action, c)
                    .h(px(32.))
                    .px(px(9.))
                    .when(self.selected == i, |b| b.bg(t.select).text_color(t.accent))
                    .child(div().truncate().child(name))
                    .child(space())
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(t.sub)
                            .child(key),
                    ),
            );
        }
        if !self.message.is_empty() {
            popup = popup.child(
                div()
                    .text_size(px(11.5))
                    .text_color(t.sub)
                    .px(px(4.))
                    .child(self.message.clone()),
            )
        }
        row()
            .absolute()
            .inset_0()
            .items_start()
            .justify_center()
            .pt(px(66.))
            .bg(rgba(0x0a143735))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                c.listener(|s, _, w, c| s.perform(Op::Dismiss, w, c)),
            )
            .child(popup.child(list))
    }
}

impl Render for Latch {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        let t = theme(c);
        let max = f32::from(w.viewport_size().height) - 300.;
        let h = if matches!(self.tab, DockTab::Hardware | DockTab::Lab) {
            self.fpga.height.clamp(185., max.max(185.))
        } else {
            self.dock_height.clamp(110., max.max(110.))
        };
        let width = f32::from(w.viewport_size().width);
        let (left, right) = self.panel_sizes(width);
        let mut work = div()
            .relative()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        if left > 0. {
            work = work.child(self.explorer(left, c))
        }
        work = work.child(self.center(c));
        if right > 0. {
            work = work.child(self.sidebar(right, c))
        }
        for (id, divider, size, x) in [
            ("left-split", Divider::Left, left, left),
            ("right-split", Divider::Right, right, width - right),
        ] {
            if size == 0. {
                continue;
            }
            work = work.child(self.vertical_divider(id, divider, x, c));
        }
        let mut shell = col()
            .relative()
            .size_full()
            .bg(t.bg)
            .text_color(t.ink)
            .font_family(".SystemUIFont")
            .text_size(px(13.))
            .line_height(px(18.))
            .child(self.title(w, c))
            .child(work);
        if self.dock && !self.zoomed {
            shell = shell.child(self.dock(h, width, c))
        }
        shell = shell.child(self.footer(c));
        if let Some(kind) = self.modal.as_ref() {
            shell = shell.child(self.popup(kind, c))
        }
        shell
            .on_mouse_move(c.listener(|s, e: &MouseMoveEvent, w, c| {
                if let Some(divider) = s.resizing {
                    if e.pressed_button != Some(MouseButton::Left) {
                        s.resizing = None;
                        return;
                    }
                    let width = f32::from(w.viewport_size().width);
                    let (left, right) = s.panel_sizes(width);
                    let x = f32::from(e.position.x);
                    match divider {
                        Divider::Left => {
                            s.left_width = x.clamp(160., (width - right - 345.).clamp(160., 500.))
                        }
                        Divider::Right => {
                            s.right_width =
                                (width - x).clamp(230., (width - left - 345.).clamp(230., 540.))
                        }
                        Divider::Board => {
                            s.fpga.board_fraction = fpga::board_split(width, x) / width;
                        }
                        Divider::Bottom => {
                            let height = f32::from(w.viewport_size().height - e.position.y) - 28.;
                            if matches!(s.tab, DockTab::Hardware | DockTab::Lab) {
                                s.fpga.height = height;
                            } else {
                                s.dock_height = height;
                            }
                        }
                    }
                    c.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                c.listener(|s, _, _, c| {
                    if s.resizing.take().is_some() {
                        c.notify()
                    }
                }),
            )
            .capture_key_down(c.listener(|s, e: &KeyDownEvent, w, c| {
                if s.modal.is_none() {
                    if let Some(op) = s.shortcut(&e.keystroke) {
                        s.perform(op, w, c);
                        w.prevent_default();
                        c.stop_propagation();
                    }
                    return;
                }
                match e.keystroke.key.as_str() {
                    "escape" => s.perform(Op::Dismiss, w, c),
                    "down" => {
                        s.selected = (s.selected + 1).min(s.entries(c).len().saturating_sub(1))
                    }
                    "up" => s.selected = s.selected.saturating_sub(1),
                    "enter" => s.confirm(w, c),
                    _ => return,
                }
                if s.modal.is_some() {
                    s.choice_scroll.scroll_to_item(s.selected)
                }
                w.prevent_default();
                c.stop_propagation();
                c.notify();
            }))
    }
}
