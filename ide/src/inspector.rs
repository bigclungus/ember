use super::*;
use crate::ui::*;

const FORMATS: [&str; 6] = ["Hex", "Unsigned", "Signed", "Binary", "ASCII", "ASM"];
const DISASSEMBLY: usize = 5;

// Reflow the same 64 values so resizing never changes an address, the
// previous/next stride or the page fetched from the worker.
fn memory_columns(unit: u32, mode: usize, width: Option<f32>) -> u32 {
    if mode == 3 || mode == DISASSEMBLY {
        return 1;
    }
    let mut columns = if unit == 1 { 8 } else { 4 };
    if let Some(available) = width {
        // Reserve enough room for the signed decimal extremes and keep
        // byte cells wide enough to tap. Preserve power-of-two offsets.
        let cell = match (unit, mode) {
            (1, 1 | 2) => 44.,
            (1, _) => 40.,
            (_, 1 | 2) => 100.,
            _ => 80.,
        };
        while columns > 1 && columns as f32 * cell > available {
            columns /= 2;
        }
    }
    columns
}

#[test]
fn mobile_memory_layout_keeps_pages_aligned() {
    for width in [320., 390.] {
        let space = Some(width - 76.);
        for mode in [0, 1, 2, 4] {
            assert_eq!(memory_columns(4, mode, space), 2);
            assert_eq!(memory_columns(1, mode, space), 4);
        }
        assert_eq!(memory_columns(4, 3, space), 1);
        assert_eq!(memory_columns(4, DISASSEMBLY, space), 1);
    }
    assert_eq!(memory_columns(4, 0, None), 4);
    assert_eq!(memory_columns(1, 0, None), 8);
}

fn value_text(n: u32, unit: u32, mode: usize) -> String {
    match mode {
        1 => n.to_string(),
        2 if unit == 1 => (n as i8).to_string(),
        2 => (n as i32).to_string(),
        3 => format!("{n:0width$b}", width = (unit * 8) as usize),
        4 => n.to_le_bytes()[..unit as usize]
            .iter()
            .map(|b| match *b {
                b' ' => '␠',
                33..=126 => *b as char,
                _ => '·',
            })
            .collect(),
        DISASSEMBLY => ember_asm::disassemble(n),
        _ => format!("{n:0width$X}", width = (unit * 2) as usize),
    }
}

const LINK: u32 = 0x98c8f7;
const QUIET: u32 = 0x768399;
const SECTION: u32 = 0x1b202b;
const EMPHASIS: u32 = 0x372a27;

fn note(text: &'static str) -> Div {
    div()
        .flex_none()
        .px_3()
        .py_2()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(text)
}

fn report(icon: &str, color: u32, text: impl Into<SharedString>) -> Div {
    row()
        .gap_2()
        .px_3()
        .py_3()
        .flex_none()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(glyph(icon, 16., color))
        .child(div().flex_1().min_w_0().child(text.into()))
}

fn divider_line() -> Div {
    div().w(px(1.)).h(px(15.)).flex_none().bg(rgb(EDGE))
}

fn variable_tree(
    s: &Ide,
    f: &Frame,
    vars: &[engine::Variable],
    root: &str,
    depth: usize,
    cx: &mut Cx,
) -> Div {
    let mut list = col()
        .flex_none()
        .py_1()
        .font_family(MONO)
        .text_size(px(12.));
    for (i, v) in vars.iter().enumerate() {
        let id = format!("{root}/{i}");
        let page = s.expanded.get(&id).copied();
        let key = id.clone();
        let address = v.address;
        let bytes = v.bytes;
        let can_expand = v.count != 0 && depth < 12;
        let fields = row()
            .id(format!("var-{id}"))
            .h(px(25.))
            .min_w_0()
            .flex_1()
            .gap_1()
            .cursor_pointer()
            .child(row().flex_none().w(px(13.)).when(can_expand, |d| {
                d.child(glyph(
                    if page.is_some() {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    13.,
                    MUTED,
                ))
            }))
            .child(
                div()
                    .max_w(px(102.))
                    .truncate()
                    .text_color(rgb(TEXT))
                    .child(v.name.clone()),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(rgb(QUIET))
                    .text_size(px(11.))
                    .truncate()
                    .child(v.ty.clone()),
            )
            .child(
                div()
                    .max_w(px(140.))
                    .text_color(rgb(GREEN))
                    .truncate()
                    .child(v.value.clone()),
            )
            .tooltip(ui::tip(format!("{}: {}  =  {}", v.name, v.ty, v.value)))
            .on_click(cx.listener(move |s, _, _, cx| {
                if can_expand {
                    if s.expanded.remove(&key).is_none() {
                        s.expanded.insert(key.clone(), 0);
                    }
                } else {
                    s.inspect_address(address, bytes);
                }
                cx.notify();
            }));
        list = list.child(
            row()
                .flex_none()
                .pl(px(7. + (depth.min(6) * 9) as f32))
                .pr_1()
                .gap_1()
                .hover(|r| r.bg(rgb(ACTIVE)))
                .child(fields)
                .child(
                    button(
                        format!("addr-{id}"),
                        format!("{address:05X}"),
                        cx,
                        move |s, _, _| s.inspect_address(address, bytes),
                    )
                    .px_1()
                    .text_size(px(11.))
                    .text_color(rgb(LINK))
                    .tooltip(ui::tip(format!("Inspect 0x{address:05X} in memory"))),
                ),
        );
        if let Some(start) = page
            && can_expand
        {
            let start = if start < v.count { start } else { 0 };
            let children = v.children(f, start);
            list = list.child(variable_tree(
                s,
                f,
                &children,
                &format!("{id}-{start}"),
                depth + 1,
                cx,
            ));
            if v.count > 32 {
                let next = if start + 32 >= v.count { 0 } else { start + 32 };
                list = list.child(
                    button(
                        format!("more-{id}"),
                        format!(
                            "Show {} to {} of {}",
                            next + 1,
                            (next + 32).min(v.count),
                            v.count
                        ),
                        cx,
                        move |s, _, _| {
                            s.expanded.insert(id.clone(), next);
                        },
                    )
                    .text_color(rgb(LINK)),
                );
            }
        }
    }
    list
}

impl Ide {
    fn inspect_address(&mut self, address: u32, bytes: u32) {
        #[cfg(target_family = "wasm")]
        {
            self.inspector_expanded = false;
        }
        self.panel = Panel::Memory;
        self.memory = address & !15;
        self.follow_pc = false;
        self.unit = if bytes < 4 || address % 4 != 0 { 1 } else { 4 };
        if self.unit == 1 && self.format == DISASSEMBLY {
            self.format = 0;
        }
        self.highlight = address..address.saturating_add(bytes.max(1));
    }

    #[cfg(target_family = "wasm")]
    fn stack_bottom(&self, f: &Frame) -> Option<u32> {
        f.stack_bottom
    }
    #[cfg(not(target_family = "wasm"))]
    fn stack_bottom(&self, f: &Frame) -> Option<u32> {
        let program = self.output.as_ref()?.build.program.as_ref()?;
        program
            .stack_enabled
            .then(|| f.top().saturating_sub(program.stack_bytes))
    }

    fn memory_page(&mut self, stack: bool, base: u32) {
        if stack {
            self.stack_page = Some(base);
        } else {
            self.follow_pc = false;
            self.memory = base;
        }
    }

    pub(crate) fn jump_address(&mut self, value: &str) -> anyhow::Result<()> {
        let frame = self
            .frame
            .as_ref()
            .ok_or_else(|| anyhow!("Start debugging first"))?;
        let at = frame
            .lookup(value)
            .ok_or_else(|| anyhow!("Enter a valid address or label"))?;
        let stack = self.panel == Panel::Stack;
        if stack {
            self.stack_bottom(frame).ok_or_else(|| anyhow!("Stack disabled"))?;
        } else {
            self.panel = Panel::Memory;
        }
        if at % 4 != 0 {
            self.unit = 1;
            if self.format == DISASSEMBLY {
                self.format = 0;
            }
        }
        self.memory_page(stack, at);
        self.highlight = at..at + self.unit;
        Ok(())
    }
    // Prefix with a colon, which cannot occur in a project directory.
    fn section(&self, label: &'static str, count: Option<usize>, cx: &mut Cx) -> (Div, bool) {
        let key = format!(":cpu:{label}");
        let open = !self.collapsed.contains(&key);
        let caption = row()
            .id(key.clone())
            .flex_1()
            .h_full()
            .min_w_0()
            .gap_1()
            .cursor_pointer()
            .text_size(px(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(MUTED))
            .hover(|d| d.text_color(rgb(TEXT)))
            .child(glyph(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
                MUTED,
            ))
            .child(label)
            .when_some(count, |d, n| {
                d.child(
                    div()
                        .px_1()
                        .text_color(rgb(MUTED))
                        .text_size(px(11.))
                        .child(n.to_string()),
                )
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                if !s.collapsed.remove(&key) {
                    s.collapsed.insert(key.clone());
                }
                cx.notify();
            }));
        (
            row()
                .h(px(29.))
                .w_full()
                .flex_none()
                .px_1()
                .bg(rgb(SECTION))
                .border_t_1()
                .border_color(rgb(EDGE))
                .child(caption),
            open,
        )
    }

    fn cpu_registers(&self, cx: &mut Cx) -> Div {
        let labels = ["A", "B", "C", "D", "E", "F", "PC", "SP", "S", "CAUSE"];
        let mut table = col()
            .px_2()
            .py_1()
            .flex_none()
            .font_family(MONO)
            .text_size(px(12.));
        for (i, pair) in labels.chunks_exact(2).enumerate() {
            let mut line = row().w_full().h(px(26.)).flex_none().gap_1();
            for (j, &label) in pair.iter().enumerate() {
                if j == 1 {
                    line = line.child(divider_line());
                }
                let value = self
                    .frame
                    .as_ref()
                    .and_then(|f| f.regs.iter().find(|(k, _)| *k == label).map(|(_, n)| *n));
                let target = value.filter(|a| self.frame.as_ref().is_some_and(|f| *a < f.top()));
                let text = value.map_or_else(|| "········".into(), |v| format!("{v:08X}"));
                let color = match label {
                    _ if value.is_none() => QUIET,
                    "PC" => ORANGE,
                    "SP" => GREEN,
                    "CAUSE" if value != Some(0) => RED,
                    _ => TEXT,
                };
                let mut cell = row()
                    .id(("reg", i * 2 + j))
                    .flex_1()
                    .min_w_0()
                    .h(px(24.))
                    .px_1()
                    .rounded(px(3.))
                    .justify_between()
                    .child(div().text_color(rgb(MUTED)).text_size(px(11.)).child(label))
                    .child(div().flex_none().text_color(rgb(color)).child(text));
                if let Some(n) = value {
                    cell = cell.tooltip(ui::tip(if target.is_some() {
                        format!("{label} = {n}   ·   Inspect in memory")
                    } else {
                        format!("{label} = {n}")
                    }));
                }
                if let Some(n) = target {
                    cell =
                        cell.cursor_pointer()
                            .hover(|d| d.bg(rgb(ACTIVE)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.inspect_address(n, 4);
                                cx.notify();
                            }));
                }
                line = line.child(cell);
            }
            table = table.child(line);
        }
        if let Some(frame) = &self.frame {
            let mut metrics = row()
                .h(px(42.))
                .flex_none()
                .mt_1()
                .border_t_1()
                .border_color(rgb(EDGE))
                .gap_1();
            for (label, n) in [
                ("Cycles", frame.cycles),
                ("Instructions", frame.instructions),
            ] {
                if label == "Instructions" {
                    metrics = metrics.child(divider_line());
                }
                metrics = metrics.child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .px_1()
                        .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(label))
                        .child(div().truncate().text_color(rgb(TEXT)).child(n.to_string())),
                );
            }
            table = table.child(metrics);
        }
        table
    }

    pub fn cpu(&self, cx: &mut Cx) -> Stateful<Div> {
        let frame = self.frame.as_ref();
        let (state, ink) = match frame {
            None => ("Idle", MUTED),
            Some(f) if f.running => ("Running", GREEN),
            Some(f) if f.finished => ("Halted", ORANGE),
            _ => ("Paused", ORANGE),
        };
        #[cfg(target_family = "wasm")]
        let expanded = self.inspector_expanded;
        #[cfg(not(target_family = "wasm"))]
        let expanded = false;
        let control = |b: Stateful<Div>| b.when(expanded, |b| b.size(px(40.)));
        let heading = row()
            .h(px(if expanded { 44. } else { 36. }))
            .flex_none()
            .pl_3()
            .pr_1()
            .gap_1()
            .child(glyph("chip", 16., MUTED))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .child("CPU"),
            )
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .pl_2()
                    .gap_1()
                    .text_size(px(11.))
                    .text_color(rgb(ink))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(ink)))
                    .child(state),
            );
        #[cfg(target_family = "wasm")]
        let heading = heading.child(control(ui::shortcut(
            "hide-inspector",
            "close",
            "Hide CPU inspector",
            Action::Inspector,
            cx,
        )));
        let heading = heading.child(control(ui::shortcut(
            "cpu-speed",
            "dashboard",
            "Set execution speed",
            Action::Ask(Prompt::Speed),
            cx,
        )));
        let heading = heading.when(frame.is_some(), |d| {
            d.child(control(tool(
                "copy-regs",
                "copy",
                "Copy register values",
                cx,
                |s, _, cx| {
                    if let Some(f) = &s.frame {
                        let text = f
                            .regs
                            .iter()
                            .map(|(label, value)| format!("{label} = 0x{value:08X}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        s.status = "Copied register values".into();
                    }
                },
            )))
        });
        let mut view = col()
            .id("cpu")
            .h_full()
            .w(px(self.cpu_width))
            .flex_none()
            .text_size(px(12.))
            .bg(rgb(BASE))
            .child(heading);
        let mut body = col()
            .id("cpu-sections")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_2();
        let (head, open) = self.section("REGISTERS", None, cx);
        body = body.child(
            head.child(
                div()
                    .px_2()
                    .text_size(px(10.))
                    .text_color(rgb(QUIET))
                    .child("HEX"),
            ),
        );
        if open {
            body = body.child(self.cpu_registers(cx));
        }

        let (head, open) = self.section("CALL STACK", frame.map(|f| f.stack.len()), cx);
        body = body.child(head);
        if open {
            match frame {
                Some(f) if !f.stack.is_empty() => {
                    let mut list = col()
                        .id("stack-list")
                        .overflow_y_scroll()
                        .max_h(px(210.))
                        .flex_none()
                        .py_1();
                    for (i, call) in f.stack.iter().enumerate() {
                        let active = self.call == i;
                        let mut line = row()
                            .h(px(26.))
                            .flex_none()
                            .px_1()
                            .font_family(MONO)
                            .when(active, |d| d.bg(rgb(EMPHASIS)));
                        let pick = row()
                            .id(("stack-frame", i))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_1()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(ACTIVE)))
                            .child(
                                row()
                                    .w(px(18.))
                                    .flex_none()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .when(i == 0, |d| d.child(glyph("arrow-right", 14., ORANGE)))
                                    .when(i != 0, |d| d.child(i.to_string())),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(if active { ORANGE } else { TEXT }))
                                    .child(call.name.clone()),
                            )
                            .tooltip(ui::tip(call.name.clone()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.call = i;
                                cx.notify()
                            }));
                        line = line.child(pick);
                        if let Some(loc) = &call.location {
                            let at = loc.clone();
                            line = line.child(
                                button(
                                    format!("go-{i}"),
                                    format!(
                                        "{}:{}",
                                        loc.path.rsplit('/').next().unwrap_or(""),
                                        loc.line
                                    ),
                                    cx,
                                    move |s, w, cx| s.open(&at.path, Some(&at), w, cx),
                                )
                                .max_w(px(118.))
                                .px_1()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(LINK))
                                .tooltip(ui::tip(format!("{}:{}", loc.path, loc.line))),
                            );
                        }
                        list = list.child(line);
                    }
                    body = body.child(list);
                }
                Some(_) => body = body.child(note("No active frames")),
                None => body = body.child(note("Start debugging to inspect frames.")),
            }
        }
        if let Some(f) = frame {
            if let Some(call) = f.stack.get(self.call) {
                let (head, open) = self.section("PARAMETERS & LOCALS", Some(call.locals.len()), cx);
                body = body.child(head);
                if open {
                    body = body.child(if call.locals.is_empty() {
                        note("No variables in scope")
                    } else {
                        variable_tree(self, f, &call.locals, &format!("frame{}", self.call), 0, cx)
                    });
                }
            }
            if !f.statics.is_empty() {
                let (head, open) = self.section("STATICS", Some(f.statics.len()), cx);
                body = body.child(head);
                if open {
                    body = body.child(variable_tree(self, f, &f.statics, "static", 0, cx));
                }
            }
        }
        let (head, open) = self.section("BREAKPOINTS", Some(self.project.breaks.len()), cx);
        body = body.child(head.child(ui::shortcut(
            "toggle-break",
            "add",
            "Toggle breakpoint at cursor (F9)",
            Action::Breakpoint,
            cx,
        )));
        if open {
            if self.project.breaks.is_empty() {
                body = body.child(
                    row()
                        .id("empty-toggle")
                        .flex_none()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .cursor_pointer()
                        .text_color(rgb(MUTED))
                        .hover(|row| row.bg(rgb(ACTIVE)).text_color(rgb(TEXT)))
                        .child(ui::keycap("F9"))
                        .child("Toggle at cursor")
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.act(Action::Breakpoint, w, cx);
                            cx.notify();
                        })),
                );
            }
            for (i, (path, line)) in self.project.breaks.iter().enumerate() {
                let p = path.clone();
                let l = *line;
                let name = if path == LISTING {
                    "EmberASM"
                } else {
                    path.rsplit('/').next().unwrap_or(path)
                };
                let jump = row()
                    .id(("jump-bp", i))
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .cursor_pointer()
                    .child(glyph("debug-breakpoint", 14., RED))
                    .child(div().flex_1().min_w_0().truncate().child(name.to_string()))
                    .child(
                        div()
                            .font_family(MONO)
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(format!("Ln {l}")),
                    )
                    .tooltip(ui::tip(format!("{path}:{l}")))
                    .on_click(cx.listener(move |s, _, w, cx| s.jump_to(&p, l, w, cx)));
                let p = path.clone();
                body = body.child(
                    row()
                        .h(px(27.))
                        .flex_none()
                        .pl_2()
                        .pr_1()
                        .gap_1()
                        .hover(|d| d.bg(rgb(ACTIVE)))
                        .child(jump)
                        .child(tool(
                            format!("del-bp-{i}"),
                            "close",
                            "Remove breakpoint",
                            cx,
                            move |s, _, cx| s.toggle(p.clone(), l, cx),
                        )),
                );
            }
        }
        view = view.child(body);
        view
    }
    pub fn memory_panel(&self, cx: &mut Cx, #[cfg(target_family = "wasm")] width: f32) -> Div {
        let Some(f) = &self.frame else {
            return col()
                .child(report(
                    "debug-alt",
                    MUTED,
                    if self.panel == Panel::Stack {
                        "Load a program to inspect its stack."
                    } else {
                        "Load a program to inspect memory."
                    },
                ))
                .child(
                    row()
                        .px_3()
                        .child(action("Debug from entry", Action::Debug, cx).bg(rgb(ACTIVE))),
                );
        };
        #[cfg(target_family = "wasm")]
        if f.running || f.top() < 4 {
            return col().child(note("Pause to inspect memory."));
        }
        let stack = self.panel == Panel::Stack;
        let boot_bottom = if stack {
            let Some(bottom) = self.stack_bottom(f) else {
                return col().child(report("info", MUTED, "Stack disabled by @conf:noStack."));
            };
            bottom
        } else {
            0
        };
        let top = f.top();
        let unit = self.unit;
        let page = 64 * unit;
        let follow = if stack {
            self.stack_page.is_none()
        } else {
            self.follow_pc
        };
        let cursor = if stack {
            self.stack_page.unwrap_or(f.sp)
        } else if follow {
            f.pc
        } else {
            self.memory
        };
        let base = cursor.min(top - unit) & !(unit - 1);
        let previous = if stack && follow && f.sp == top {
            top.saturating_sub(page).max(boot_bottom)
        } else {
            base.saturating_sub(page)
        };
        let next = if base + page < top { base + page } else { base };
        #[cfg(target_family = "wasm")]
        let compact_width = (self.panel_expanded && width <= 640.).then_some(width);
        #[cfg(not(target_family = "wasm"))]
        let compact_width: Option<f32> = None;
        let compact = compact_width.is_some();
        let mut controls = row()
            .flex_none()
            .flex_wrap()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .text_size(px(12.))
            .border_b_1()
            .border_color(rgb(EDGE))
            .child(
                tool(
                    "page-back",
                    "chevron-left",
                    "Previous page",
                    cx,
                    move |s, _, _| {
                        if previous != base {
                            s.memory_page(stack, previous)
                        }
                    },
                )
                .when(compact, |d| d.size(px(38.)))
                .when(previous == base, |d| d.opacity(0.4)),
            )
            .child(
                button("mem-address", format!("0x{base:05X}"), cx, |s, w, cx| {
                    s.act(Action::Ask(Prompt::Address), w, cx)
                })
                .when(compact, |d| d.h(px(38.)))
                .font_family(MONO)
                .bg(rgb(BG))
                .border_1()
                .border_color(rgb(EDGE))
                .gap_2()
                .text_color(rgb(LINK))
                .child(glyph("search", 13., MUTED))
                .tooltip(ui::tip("Go to address or label")),
            )
            .child(
                tool(
                    "page-forward",
                    "chevron-right",
                    "Next page",
                    cx,
                    move |s, _, _| {
                        if next != base {
                            s.memory_page(stack, next)
                        }
                    },
                )
                .when(compact, |d| d.size(px(38.)))
                .when(next == base, |d| d.opacity(0.4)),
            )
            .when(!compact, |b| b.child(divider_line()))
            .child(
                button(
                    "follow",
                    if stack { "Follow SP" } else { "Follow PC" },
                    cx,
                    move |s, _, _| {
                        if follow {
                            s.memory_page(stack, base);
                        } else if stack {
                            s.stack_page = None;
                        } else {
                            s.follow_pc = true;
                        }
                    },
                )
                .when(compact, |d| d.h(px(38.)))
                .when(follow, |b| b.bg(rgb(ACTIVE)).text_color(rgb(GREEN))),
            )
            .when(!compact, |b| b.child(divider_line()));
        let mut units = row().rounded(px(4.)).flex_none().bg(rgb(BG));
        for (bytes, name) in [(4, "Words"), (1, "Bytes")] {
            units = units.child(
                button(name, name, cx, move |s, _, _| {
                    s.unit = bytes;
                    if bytes == 1 && s.format == DISASSEMBLY {
                        s.format = 0;
                    }
                })
                .when(compact, |d| d.h(px(38.)))
                .text_color(rgb(if unit == bytes { TEXT } else { MUTED }))
                .when(unit == bytes, |b| b.bg(rgb(ACTIVE))),
            );
        }
        let format = button("format", FORMATS[self.format], cx, |s, _, _| {
            s.format = (s.format + 1) % FORMATS.len();
            if s.format == DISASSEMBLY {
                s.unit = 4;
            }
        })
        .when(compact, |d| d.h(px(38.)))
        .gap_1()
        .child(glyph("arrow-swap", 13., MUTED))
        .tooltip(ui::tip("Cycle value format"));
        controls = if compact {
            controls.child(row().flex_none().gap_1().child(units).child(format))
        } else {
            controls.child(units).child(format)
        };
        if stack {
            let invalid = f.sp > top || f.sp % 4 != 0;
            let label = if invalid {
                format!("Invalid SP 0x{:05X}", f.sp)
            } else if f.sp < boot_bottom {
                format!("SP 0x{:05X} · outside boot stack", f.sp)
            } else if f.sp == top {
                "Empty stack".into()
            } else {
                format!("{} / {} words", (top - f.sp) / 4, (top - boot_bottom) / 4)
            };
            controls = controls.child(
                div()
                    .when(compact, |d| d.flex_none())
                    .pl_1()
                    .text_size(px(11.))
                    .text_color(rgb(if invalid { RED } else { MUTED }))
                    .child(label),
            );
        }
        let view = col().size_full().child(controls);
        if stack && follow && f.sp == top {
            return view.child(report(
                "layers",
                MUTED,
                "Stack is empty. Go to an address to inspect reserved memory.",
            ));
        }
        #[cfg(target_family = "wasm")]
        if !f.load(base) {
            return view.child(note("Reading memory…"));
        }
        let address_width = if compact {
            (format!("0x{:05X}", top - 1).len() as f32 * 8. + 16.).max(76.)
        } else {
            84.
        };
        let cols = memory_columns(unit, self.format, compact_width.map(|w| w - address_width));
        let asm = self.format == DISASSEMBLY;
        let row_height = if compact { 34. } else { 22. };
        let cell = || {
            div()
                .flex_1()
                .min_w_0()
                .px_2()
                .when(compact, |d| d.px(px(4.)))
                .truncate()
        };
        let address = || {
            div()
                .w(px(address_width))
                .flex_none()
                .pl_3()
                .when(compact, |d| d.pl(px(8.)))
                .text_color(rgb(MUTED))
        };
        let mut head = row()
            .h(px(23.))
            .flex_none()
            .bg(rgb(SECTION))
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .child(address().child("Address"));
        for i in 0..cols {
            head = head.child(cell().child(if asm {
                "Instruction".to_owned()
            } else {
                format!("+{:02X}", i * unit)
            }));
        }
        let mut min_width = if compact {
            0.
        } else if unit == 4 && matches!(self.format, 1 | 2) {
            480.
        } else {
            448.
        };
        let mut table = col()
            .w_full()
            .text_size(px(if compact && self.format != 3 {
                13.
            } else {
                12.
            }))
            .font_family(MONO)
            .child(head);
        let end = (base + page).min(top);
        let sp_visible = self.stack_bottom(f).is_some();
        for start in (base..end).step_by((unit * cols) as usize) {
            let mut line = row()
                .h(px(row_height))
                .flex_none()
                .hover(|d| d.bg(rgb(SECTION)))
                .child(address().child(format!("0x{start:05X}")));
            for i in 0..cols {
                let a = start + i * unit;
                if a >= end {
                    line = line.child(cell());
                    continue;
                }
                let n = if unit == 1 {
                    f.byte(a) as u32
                } else {
                    f.word(a)
                };
                let selected = a < self.highlight.end && a + unit > self.highlight.start;
                let value = value_text(n, unit, self.format);
                let detail = if asm {
                    format!("{n:08X}    {value}")
                } else {
                    value
                };
                if compact {
                    // The bundled mono face is 0.602 em wide. Allow long
                    // instructions or bit strings to scroll instead of clipping.
                    let advance = if self.format == 3 { 7.25 } else { 8. };
                    let cell_width = detail.chars().count().max(3) as f32 * advance + 10.;
                    min_width = f32::max(min_width, address_width + cols as f32 * cell_width);
                }
                line = line.child(
                    cell()
                        .id(("mem", a as usize))
                        .h_full()
                        .line_height(px(row_height))
                        .cursor_pointer()
                        .text_color(rgb(if n == 0 { QUIET } else { TEXT }))
                        .when(a == f.pc, |d| d.bg(rgb(EMPHASIS)).text_color(rgb(ORANGE)))
                        .when(a == f.sp && sp_visible, |d| {
                            d.bg(rgb(0x1d3638)).text_color(rgb(GREEN))
                        })
                        .when(selected, |d| d.bg(rgb(0x414056)).text_color(rgb(0xffdb97)))
                        .hover(|d| d.bg(rgb(ACTIVE)).text_color(rgb(TEXT)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.highlight = a..a + unit;
                            s.status = format!(
                                "0x{a:05X}   ·   {}   ·   {}",
                                value_text(n, unit, 0),
                                if unit == 4 {
                                    ember_asm::disassemble(n)
                                } else {
                                    value_text(n, unit, 4)
                                }
                            );
                            cx.notify();
                        }))
                        .child(detail),
                );
            }
            table = table.child(line);
        }
        view.child(
            div()
                .id(("memory-grid", base as usize))
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .child(table.min_w(px(min_width))),
        )
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn problems(&self, cx: &mut Cx) -> Div {
        let mut view = col().py_1().text_size(px(12.));
        let Some(out) = &self.output else {
            return view.child(report(
                "info",
                MUTED,
                if self.busy() {
                    "Checking project…"
                } else {
                    "Build a program to see diagnostics."
                },
            ));
        };
        if out.diagnostics.is_empty() {
            return view.child(report(
                "check",
                GREEN,
                format!("No problems in {}", out.entry),
            ));
        }
        for (i, (loc, msg)) in out.diagnostics.iter().enumerate() {
            let at = loc.clone();
            let path = format!("{}:{}:{}", loc.path, loc.line, loc.col);
            let go = row()
                .id(("diagnostic", i))
                .w_full()
                .flex_none()
                .py_1()
                .px_3()
                .gap_2()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(ACTIVE)))
                .child(glyph("error", 15., RED))
                .child(div().flex_1().min_w_0().child(msg.clone()))
                .child(
                    div()
                        .max_w(px(196.))
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(rgb(LINK))
                        .truncate()
                        .child(path.clone()),
                )
                .tooltip(ui::tip(path))
                .on_click(cx.listener(move |s, _, w, cx| s.open(&at.path, Some(&at), w, cx)));
            view = view.child(go);
        }
        view
    }
    #[cfg(not(target_family = "wasm"))]
    pub fn stages(&self, cx: &mut Cx) -> Div {
        const PAGE: usize = 80;
        let Some(out) = &self.output else {
            return col()
                .child(report(
                    "tools",
                    MUTED,
                    "Build a program to inspect its compiler stages.",
                ))
                .child(
                    row()
                        .px_3()
                        .child(action("Build", Action::Build, cx).bg(rgb(ACTIVE))),
                );
        };
        let b = &out.build;
        let count = match self.stage {
            0 => b.tokens.len(),
            1 => b.nodes.len(),
            2 => b.analysis.as_ref().map_or(0, |a| a.types.len()),
            3 => b.analysis.as_ref().map_or(0, |a| a.functions.len()),
            4 => out.lines.len(),
            _ => b.program.as_ref().map_or(0, |p| p.words.len()),
        };
        let start = self.page.min(count.saturating_sub(1) / PAGE) * PAGE;
        let mut tabs = row()
            .id("stage-options")
            .overflow_x_scroll()
            .min_w_0()
            .flex_1()
            .gap_1();
        for (i, name) in ["Tokens", "AST", "Types", "Functions", "Assembly", "Words"]
            .into_iter()
            .enumerate()
        {
            tabs = tabs.child(
                button(format!("stage-{i}"), name, cx, move |s, _, _| {
                    s.stage = i;
                    s.page = 0;
                })
                .px_1()
                .text_color(rgb(MUTED))
                .when(i == self.stage, |d| d.bg(rgb(ACTIVE)).text_color(rgb(TEXT))),
            );
        }
        let controls = row()
            .flex_none()
            .h(px(34.))
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(rgb(EDGE))
            .child(tabs)
            .when(count > PAGE, |d| {
                d.child(divider_line())
                    .child(
                        tool(
                            "stage-prev",
                            "chevron-left",
                            "Previous page",
                            cx,
                            move |s, _, _| s.page = (start / PAGE).saturating_sub(1),
                        )
                        .when(start == 0, |d| d.opacity(0.4)),
                    )
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .text_size(px(11.))
                            .child(format!("{} / {}", start / PAGE + 1, count.div_ceil(PAGE))),
                    )
                    .child(
                        tool(
                            "stage-next",
                            "chevron-right",
                            "Next page",
                            cx,
                            move |s, _, _| {
                                if start + PAGE < count {
                                    s.page = start / PAGE + 1;
                                }
                            },
                        )
                        .when(start + PAGE >= count, |d| d.opacity(0.4)),
                    )
            });
        let view = col().size_full().text_size(px(12.)).child(controls);
        if count == 0 {
            return view.child(report("info", MUTED, "No data for this stage."));
        }
        let mut records = col()
            .id(format!("stage-{}-{start}", self.stage))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .font_family(MONO);
        let mut asm = out.assembly.lines().skip(start);
        for i in start..(start + PAGE).min(count) {
            let (key, value, at) = match self.stage {
                0 => {
                    let tok = &b.tokens[i];
                    (
                        tok.kind.to_string(),
                        tok.text.clone(),
                        Some(out.source(tok.span)),
                    )
                }
                1 => {
                    let node = &b.nodes[i];
                    (
                        node.kind.to_string(),
                        format!("{}   {:?}", node.text, node.children),
                        Some(out.source(node.span)),
                    )
                }
                2 => {
                    let (id, t) = b.analysis.as_ref().unwrap().types.get_index(i).unwrap();
                    let node = &b.nodes[*id];
                    (
                        node.kind.to_string(),
                        format!("{}   →   {t}", node.text),
                        Some(out.source(node.span)),
                    )
                }
                3 => {
                    let (name, f) = b.analysis.as_ref().unwrap().functions.get_index(i).unwrap();
                    (
                        name.to_string(),
                        format!("{}   0x{:05X}   {} slots", f.ty, f.entry, f.slots),
                        Some(out.source(b.nodes[f.node].span)),
                    )
                }
                4 => {
                    let address = b
                        .program
                        .as_ref()
                        .and_then(|p| p.addresses.get(i))
                        .copied()
                        .flatten()
                        .map(|r| format!("0x{:05X}", r.start))
                        .unwrap_or_default();
                    (
                        address,
                        asm.next().unwrap_or_default().to_owned(),
                        out.lines[i].clone(),
                    )
                }
                _ => {
                    let word = b.program.as_ref().unwrap().words[i];
                    let pc = i as u32 * 4;
                    (
                        format!("0x{pc:05X}"),
                        format!("{word:08X}    {}", ember_asm::disassemble(word)),
                        out.at(pc).cloned(),
                    )
                }
            };
            let mut record = row()
                .id(("record", i))
                .h(px(23.))
                .flex_none()
                .gap_2()
                .px_3()
                .child(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .text_color(rgb(QUIET))
                        .child(format!("#{i}")),
                )
                .child(
                    div()
                        .w(px(110.))
                        .truncate()
                        .text_color(rgb(LINK))
                        .child(key.clone()),
                )
                .child(div().flex_1().min_w_0().truncate().child(value.clone()))
                .tooltip(ui::tip(format!("{key}    {value}")));
            if let Some(loc) = at {
                record = record
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(ACTIVE)))
                    .child(
                        div()
                            .max_w(px(135.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(format!(
                                "{}:{}",
                                loc.path.rsplit('/').next().unwrap_or_default(),
                                loc.line
                            )),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.open(&loc.path, Some(&loc), w, cx)));
            }
            records = records.child(record);
        }
        view.child(records)
    }
}
