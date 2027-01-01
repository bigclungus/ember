use super::*;
use gpui_component::{input::Input, tooltip::Tooltip};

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
        .h(px(26.))
        .whitespace_nowrap()
        .px(px(6.))
        .gap(px(6.))
        .rounded(px(4.))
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
        .size(px(26.))
        .child(glyph(path, 16., theme(c).sub))
        .tooltip(move |w, c| Tooltip::new(title).build(w, c))
}
pub(super) fn heading(text: &'static str, t: Palette) -> Div {
    row()
        .flex_none()
        .h(px(30.))
        .px(px(10.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.sub)
        .child(text)
}
pub(super) fn mono(text: impl Into<SharedString>) -> Div {
    div()
        .font_family(MONO)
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
        let show_right =
            self.right && !self.zoomed && width >= 575. && (!self.explorer || width >= 735.);
        let room = width - 345.;
        let max_left = if show_right { room - 230. } else { room };
        let left = if self.explorer && !self.zoomed && width >= 505. {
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
    fn simulation_bar(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let target = if self.top.is_empty() {
            "Select top".to_owned()
        } else {
            self.top.clone()
        };
        let scope = self.docs.get(self.active).and_then(|doc| {
            let line = doc.editor.read(c).position(c).0;
            doc.lines
                .iter()
                .rev()
                .find(|(_, n)| *n <= line)
                .or(doc.lines.first())
                .map(|(name, _)| name.clone())
        });
        row()
            .flex_none()
            .h(px(31.))
            .px_2()
            .gap_1()
            .text_size(px(12.))
            .text_color(t.sub)
            .child(
                btn("target", Op::Modal(Popup::Targets), c)
                    .h(px(24.))
                    .gap(px(7.))
                    .child(glyph("target", 14., t.green))
                    .when(width >= 380., |b| b.child("Sim top"))
                    .child(
                        div()
                            .truncate()
                            .max_w(px((width - 232.).clamp(72., 215.)))
                            .text_color(t.ink)
                            .child(target),
                    )
                    .child(glyph("@chevron-down", 12., t.sub))
                    .tooltip(|w, c| {
                        Tooltip::new("Choose the Verilator simulation top").build(w, c)
                    }),
            )
            .when_some(
                scope.filter(|s| width >= 550. && *s != self.top),
                |b, name| {
                    b.child(bar(t))
                        .child(glyph("box", 14., t.violet))
                        .child(div().min_w_0().truncate().child(name))
                },
            )
            .child(space())
            .child(icon(
                "restart",
                "reset",
                "Restart with current inputs",
                Op::Restart,
                c,
            ))
            .child(
                btn("loop", Op::Loop, c)
                    .size(px(26.))
                    .justify_center()
                    .when(self.looped, |d| d.bg(t.select))
                    .child(glyph(
                        "loop",
                        16.,
                        if self.looped { t.green } else { t.sub },
                    ))
                    .tooltip(|w, c| {
                        Tooltip::new("Loop playback and hold inputs on restart").build(w, c)
                    }),
            )
            .child(bar(t))
            .child(icon(
                "maximize",
                if self.zoomed {
                    "@minimize"
                } else {
                    "@maximize"
                },
                if self.zoomed {
                    "Restore panels"
                } else {
                    "Focus editor"
                },
                Op::Focus,
                c,
            ))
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
                heading("RTL DESIGN", t)
                    .h(px(36.))
                    .pr(px(4.))
                    .border_b_1()
                    .border_color(t.rule)
                    .child(space())
                    .child(icon("new", "@plus", "New Verilog file", Op::NewFile, c))
                    .child(icon(
                        "open",
                        "@folder-open",
                        "Open RTL file or folder",
                        Op::Open,
                        c,
                    )),
            )
            .child(
                btn("project-name", Op::Modal(Popup::Project), c)
                    .mx(px(5.))
                    .my(px(3.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(div().truncate().child(label(&self.source)))
                    .child(space())
                    .child(glyph("@chevron-down", 13., t.sub)),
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
    fn center(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let area = col().min_w_0().flex_1().bg(t.bg).overflow_hidden();
        if let Some(doc) = self.docs.get(self.active) {
            area.child(self.simulation_bar(width, c)).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(doc.editor.clone()),
            )
        } else {
            area.items_center()
                .justify_center()
                .gap(px(10.))
                .child(div().text_color(t.sub).child("No RTL source open"))
                .child(
                    btn("first", Op::NewFile, c)
                        .bg(t.select)
                        .text_color(t.ink)
                        .child("New Verilog file…"),
                )
                .child(
                    btn("project-open", Op::Modal(Popup::Project), c)
                        .text_color(t.accent)
                        .child("Open design or example…"),
                )
        }
    }

    fn sidebar(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let mut tabs = row()
            .h(px(34.))
            .text_size(px(12.))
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
                        d.bg(t.panel)
                            .border_b_2()
                            .border_color(t.active)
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
            .bg(t.panel)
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
                                .child("Build simulation"),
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
        let compact = width < 1070.;
        let narrow = width < 850.;
        let t = theme(c);
        let mut head = row()
            .id("rtl-panel-tabs")
            .overflow_x_scroll()
            .h(px(34.))
            .text_size(px(12.))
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
            ("Lab", "board", DockTab::Lab),
        ]
        .into_iter()
        .enumerate()
        {
            let sel = self.dock && self.tab == tab;
            let color = if sel { t.ink } else { t.sub };
            head = head.child(
                btn(
                    ("dock", i),
                    if sel {
                        Op::Dock
                    } else if i == 4 {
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
                .px(px(if compact { 7. } else { 10. }))
                .h_full()
                .text_color(color)
                .font_weight(FontWeight::MEDIUM)
                .when(!compact || narrow || sel, |b| {
                    b.child(glyph(ico, 15., if sel { t.active } else { color }))
                })
                .when(!narrow || sel || !self.dock, |b| b.child(title))
                .tooltip(move |w, c| Tooltip::new(title).build(w, c))
                .when(sel, |b| b.border_b_2().border_color(t.active))
                .when(i == 2, |b| {
                    b.when_some(self.tests.indicator(t), |b, color| b.child(dot(color, 7.)))
                })
                .when(i == 3, |b| {
                    b.when_some(self.fpga.indicator(t), |b, v| b.child(dot(v, 7.)))
                })
                .when(i == 1 && self.failed, |b| b.child(dot(t.red, 7.))),
            );
        }
        if !self.dock {
            return col()
                .flex_none()
                .border_t_1()
                .border_color(t.rule)
                .child(head);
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
                .child(icon("fit", "fit", "Fit trace", Op::Fit, c))
                .child(bar(t))
                .child(icon("export", "download", "Export VCD", Op::Export, c));
        }
        head = head.child(icon("collapse", "@chevron-down", "Hide panel", Op::Dock, c));
        let mut body = col()
            .debug_selector(|| "rtl-dock".into())
            .bg(t.panel)
            .h(px(height))
            .flex_none()
            .relative()
            .border_t_1()
            .border_color(t.rule)
            .child(head);
        if matches!(self.tab, DockTab::Lab | DockTab::Hardware | DockTab::Tests) {
            // Keep table columns and serial controls reachable if chat or
            // the workspace tree occupies part of the window.
            let available = match self.tab {
                DockTab::Lab => width.max(785.),
                DockTab::Hardware => width.max(910.),
                _ => width.max(680.),
            };
            let detail = match self.tab {
                DockTab::Lab => self.lab_view(available, c),
                DockTab::Hardware => self.hardware_body(available, c),
                _ => self.test_body(c),
            };
            body = body.child(
                row()
                    .id("rtl-panel-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .child(col().h_full().flex_none().w(px(available)).child(detail)),
            )
        } else if self.tab == DockTab::Console {
            let mut log = col()
                .id("console")
                .overflow_y_scroll()
                .overflow_x_scroll()
                .flex_1()
                .p(px(12.))
                .font_family(MONO)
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
                                .child("Build"),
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
    pub fn footer(&self, width: f32, c: &Context<Self>) -> Stateful<Div> {
        let t = theme(c);
        let errors = self.log.matches("%Error").count().max(self.failed as usize);
        let warnings = self.log.matches("%Warning").count();
        let tool = self
            .tool
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or("Install Verilator 5".into());
        let status = if self.tool.is_some() { t.green } else { t.red };
        let (message, color) = if self.busy {
            ("Building…", t.active)
        } else if self.failed {
            ("Build failed", t.red)
        } else if self.stale {
            ("Build required", t.sub)
        } else if self.playing {
            ("Running", t.green)
        } else if self.paused_at.is_some() {
            ("Breakpoint", t.amber)
        } else if self.now >= self.trace.duration_ns {
            ("Finished", t.green)
        } else {
            ("Paused", t.amber)
        };
        let mut foot = row()
            .id("rtl-status")
            .w_full()
            .overflow_x_scroll()
            .h(px(25.))
            .flex_none()
            .px(px(9.))
            .gap(px(7.))
            .border_t_1()
            .border_color(t.rule)
            .bg(t.status)
            .text_size(px(12.))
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
            .child(bar(t))
            .child(
                btn("time", Op::Modal(Popup::Time), c)
                    .h(px(23.))
                    .child(dot(color, 6.))
                    .child(message)
                    .when(!self.busy && !self.stale, |d| {
                        d.child(mono(format!("{} ns", self.now)).text_color(t.ink))
                    })
                    .tooltip(|w, c| Tooltip::new("Go to simulation time").build(w, c)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(self.imported, |d| d.child("VCD playback"))
                    .when(self.failed, |d| {
                        d.text_color(t.red)
                            .child(self.last_error.clone().unwrap_or_default())
                    }),
            );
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
                .when(width >= 810., |b| b.child(bar(t)).child(lang));
        }
        foot.child(
            btn("cycles", Op::Modal(Popup::Cycles), c)
                .h(px(23.))
                .child(glyph("clock", 13., t.sub))
                .child(format!("{} cycles", self.cycles))
                .tooltip(|w, c| Tooltip::new("Change simulation length").build(w, c)),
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
            .max_w_full()
            .w(px(480.))
            .bg(t.bg)
            .border_1()
            .border_color(t.rule)
            .shadow_lg()
            .rounded(px(7.))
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
            .max_h(px(self
                .viewport
                .map(|b| (f32::from(b.size.height) - 154.).clamp(100., 299.))
                .unwrap_or(299.)))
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
            .pt(px(16.))
            .bg(rgba(0x05080d7a))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                c.listener(|s, _, w, c| s.perform(Op::Dismiss, w, c)),
            )
            .child(popup.child(list))
    }
}

// Reserve space for the Lab controls even when resizing from a different tab.
fn dock_height(requested: f32, viewport: Bounds<Pixels>) -> f32 {
    let max = f32::from(viewport.size.height) - 123.;
    requested.clamp(185., max.max(185.))
}

impl Render for Latch {
    fn render(&mut self, w: &mut Window, c: &mut Context<Self>) -> impl IntoElement {
        self.stop_hidden_video(w, c);
        let t = theme(c);
        let viewport = self
            .viewport
            .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), w.viewport_size()));
        let h = dock_height(self.dock_height, viewport);
        let width = f32::from(viewport.size.width);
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
        work = work.child(self.center(width - left - right, c));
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
        let measured = self.viewport;
        let view = c.weak_entity();
        let mut shell = col()
            .relative()
            .size_full()
            .bg(t.bg)
            .text_color(t.ink)
            .text_size(px(13.))
            .line_height(px(18.))
            // The activity rail, tabs, explorer and chat are owned by the
            // host. Measure the embedded viewport, including its origin.
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, cx| {
                        if measured != Some(bounds) {
                            cx.defer(move |cx| {
                                let _ = view.update(cx, |s, c| {
                                    if s.viewport != Some(bounds) {
                                        s.viewport = Some(bounds);
                                        c.notify();
                                    }
                                });
                            });
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(work);
        if !self.zoomed {
            shell = shell.child(self.dock(h, width, c))
        }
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
                    let viewport = s
                        .viewport
                        .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), w.viewport_size()));
                    let width = f32::from(viewport.size.width);
                    let (left, right) = s.panel_sizes(width);
                    let x = f32::from(e.position.x - viewport.left());
                    match divider {
                        Divider::Left => {
                            s.left_width = x.clamp(160., (width - right - 345.).clamp(160., 500.))
                        }
                        Divider::Right => {
                            s.right_width =
                                (width - x).clamp(230., (width - left - 345.).clamp(230., 540.))
                        }
                        Divider::Board => {
                            let board_width = width.max(910.);
                            s.fpga.board_fraction = fpga::board_split(board_width, x) / board_width;
                        }
                        Divider::Bottom => {
                            let height = f32::from(viewport.bottom() - e.position.y);
                            s.dock_height = dock_height(height, viewport);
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

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn rtl_tabs_share_the_resized_dock(cx: &mut gpui::TestAppContext) {
    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("top.v"), "module top; endmodule").unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| {
        let mut latch = Latch::new(Some(project.path().to_owned()), w, c);
        latch.dock_height = 220.;
        latch
    });
    cx.simulate_resize(size(px(1200.), px(800.)));
    let show = |cx: &mut gpui::VisualTestContext, op| {
        cx.update(|w, c| view.update(c, |s, c| s.perform(op, w, c)));
        cx.run_until_parked();
        cx.update(|w, c| w.draw(c).clear(c));
        cx.debug_bounds("rtl-dock").unwrap()
    };
    let original = show(cx, Op::ShowConsole(false));
    assert_eq!(show(cx, Op::Hw(fpga::Action::Show)), original);

    let from = point(original.center().x, original.top() + px(1.));
    let to = point(from.x, from.y - px(56.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    cx.update(|w, c| w.draw(c).clear(c));
    let resized = cx.debug_bounds("rtl-dock").unwrap();
    assert_eq!(resized.top(), to.y);
    cx.read(|c| assert_eq!(px(view.read(c).session().dock), resized.size.height));
    for op in [
        Op::Lab,
        Op::Tests,
        Op::ShowConsole(true),
        Op::ShowConsole(false),
    ] {
        assert_eq!(show(cx, op), resized);
    }
}
