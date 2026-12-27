use super::*;
use crate::ui::*;

const FORMATS: [&str; 6] = ["Hex", "Unsigned", "Signed", "Binary", "ASCII", "ASM"];
const DISASSEMBLY: usize = 5;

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

fn variable_tree(
    s: &Ide,
    f: &Frame,
    vars: &[engine::Variable],
    root: &str,
    depth: usize,
    cx: &mut Cx,
) -> Div {
    let mut list = col().flex_none();
    for (i, v) in vars.iter().enumerate() {
        let id = format!("{root}/{i}");
        let page = s.expanded.get(&id).copied();
        let symbol = if v.count == 0 || depth >= 12 {
            ""
        } else if page.is_some() {
            "▾ "
        } else {
            "▸ "
        };
        let key = id.clone();
        let address = v.address;
        let bytes = v.bytes;
        let label = format!("{symbol}{}  {}   {}", v.name, v.ty, v.value);
        let can_expand = v.count != 0 && depth < 12;
        list = list.child(
            row()
                .pl(px((depth * 9) as f32))
                .child(
                    button(format!("var-{id}"), label, cx, move |s, _, cx| {
                        if can_expand {
                            if s.expanded.remove(&key).is_none() {
                                s.expanded.insert(key.clone(), 0);
                            }
                        } else {
                            s.inspect_address(address, bytes);
                        }
                        cx.notify();
                    })
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
                .child(
                    button(
                        format!("addr-{id}"),
                        format!("{address:05X}"),
                        cx,
                        move |s, _, _| s.inspect_address(address, bytes),
                    )
                    .text_color(rgb(GREEN)),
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
                list = list.child(button(
                    format!("more-{id}"),
                    format!("Show from {next} of {}", v.count),
                    cx,
                    move |s, _, _| {
                        s.expanded.insert(id.clone(), next);
                    },
                ));
            }
        }
    }
    list
}
impl Ide {
    fn inspect_address(&mut self, address: u32, bytes: u32) {
        self.panel = Panel::Memory;
        self.memory = address & !15;
        self.follow_pc = false;
        self.unit = if bytes < 4 || address % 4 != 0 { 1 } else { 4 };
        if self.unit == 1 && self.format == DISASSEMBLY {
            self.format = 0;
        }
        self.highlight = address..address.saturating_add(bytes.max(1));
    }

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
            let bottom = self
                .stack_bottom(frame)
                .ok_or_else(|| anyhow!("Stack disabled"))?;
            ensure!(
                at >= bottom,
                "Choose a stack address from 0x{bottom:05X} to 0x{:05X}",
                frame.top() - 1
            );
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
    pub fn cpu(&self, cx: &mut Cx) -> Stateful<Div> {
        let mut view = col()
            .id("cpu")
            .h_full()
            .w(px(self.cpu_width))
            .flex_none()
            .overflow_y_scroll()
            .bg(rgb(BASE))
            .border_l_1()
            .border_color(rgb(EDGE))
            .p_1()
            .gap_1()
            .child(
                row()
                    .justify_between()
                    .child(title("EMBER CPU"))
                    .child(action("Speed", Action::Ask(Prompt::Speed), cx))
                    .child(action("Reset", Action::Debug, cx)),
            );
        let mut regs = row()
            .flex_wrap()
            .font_family(MONO)
            .text_size(px(12.))
            .gap_1();
        for (i, label) in ["A", "B", "C", "D", "E", "F", "PC", "SP", "S", "CAUSE"]
            .iter()
            .enumerate()
        {
            let v = self
                .frame
                .as_ref()
                .and_then(|f| f.regs.iter().find(|(k, _)| k == label).map(|(_, v)| *v));
            let n = v.map_or("········".to_string(), |v| format!("{v:08X}"));
            regs = regs.child(
                row()
                    .id(("reg", i))
                    .cursor_pointer()
                    .w(px(125.))
                    .flex_none()
                    .h(px(28.))
                    .px_2()
                    .rounded_md()
                    .bg(rgb(BG))
                    .justify_between()
                    .child(div().text_color(rgb(MUTED)).child(*label))
                    .child(
                        div()
                            .text_color(rgb(if *label == "PC" { ORANGE } else { GREEN }))
                            .child(n),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(a) = v
                            && s.frame.as_ref().is_some_and(|f| a < f.top())
                        {
                            s.inspect_address(a, 4);
                            cx.notify();
                        }
                    })),
            );
        }
        view = view.child(regs.flex_none()).child(
            row()
                .child(action("Memory", Action::Panel(Panel::Memory), cx))
                .child(action("Stack", Action::Panel(Panel::Stack), cx))
                .child(action("Devices", Action::Panel(Panel::Devices), cx)),
        );
        if let Some(f) = &self.frame {
            view = view.child(
                div()
                    .px_2()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!(
                        "{} cycles    {} instructions",
                        f.cycles, f.instructions
                    )),
            );
            view = view.child(title("CALL STACK"));
            for (i, call) in f.stack.iter().enumerate() {
                let mut r = row().child(
                    button(
                        format!("frame-{i}"),
                        format!("{}{}", if i == 0 { "→ " } else { "" }, call.name),
                        cx,
                        move |s, _, _| s.call = i,
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(self.call == i, |b| b.bg(rgb(ACTIVE))),
                );
                if let Some(loc) = &call.location {
                    let at = loc.clone();
                    r = r.child(
                        button(
                            format!("go-{i}"),
                            format!("{}:{}", loc.path.rsplit('/').next().unwrap_or(""), loc.line),
                            cx,
                            move |s, w, cx| s.open(&at.path, Some(&at), w, cx),
                        )
                        .max_w(px(118.))
                        .truncate()
                        .text_color(rgb(GREEN)),
                    );
                }
                view = view.child(r);
            }
            if let Some(call) = f.stack.get(self.call) {
                view = view
                    .child(title("PARAMETERS & LOCALS"))
                    .child(variable_tree(
                        self,
                        f,
                        &call.locals,
                        &format!("frame{}", self.call),
                        0,
                        cx,
                    ));
            }
            if !f.statics.is_empty() {
                view = view
                    .child(title("STATICS"))
                    .child(variable_tree(self, f, &f.statics, "static", 0, cx));
            }
        } else {
            view = view.child(title("CALL STACK")).child(
                div()
                    .px_3()
                    .py_1()
                    .text_color(rgb(MUTED))
                    .child("Debug to load the program at its first instruction."),
            );
        }
        view = view.child(
            row()
                .justify_between()
                .child(title("BREAKPOINTS"))
                .child(action("Toggle   F9", Action::Breakpoint, cx)),
        );
        for (i, (path, line)) in self.project.breaks.iter().enumerate() {
            let p = path.clone();
            let l = *line;
            let name = if path == LISTING { "EmberASM" } else { path };
            view = view.child(
                row()
                    .child(
                        button(
                            format!("bp-{i}"),
                            format!("●   {name}:{line}"),
                            cx,
                            move |s, w, cx| s.jump_to(&p, l, w, cx),
                        )
                        .flex_1()
                        .truncate()
                        .text_color(rgb(RED)),
                    )
                    .child(button(format!("del-bp-{i}"), "×", cx, {
                        let p = path.clone();
                        move |s, _, cx| s.toggle(p.clone(), l, cx)
                    })),
            );
        }
        view
    }
    pub fn memory_panel(&self, cx: &mut Cx) -> Div {
        let Some(f) = &self.frame else {
            return col().p_3().child("Start debugging to inspect the CPU.");
        };
        let stack = self.panel == Panel::Stack;
        let lower = if stack {
            let Some(bottom) = self.stack_bottom(f) else {
                return col().p_3().child("Stack disabled by @conf:noStack.");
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
        let base = cursor.clamp(lower, top - unit) & !(unit - 1);
        let previous = if stack && follow && f.sp == top {
            top.saturating_sub(page).max(lower)
        } else {
            base.saturating_sub(page).max(lower)
        };
        let next = if base + page < top { base + page } else { base };
        let mut controls = row()
            .flex_wrap()
            .gap_1()
            .child(action("Address", Action::Ask(Prompt::Address), cx))
            .child(
                button("prev", "‹ Prev", cx, move |s, _, _| {
                    s.memory_page(stack, previous)
                })
                .when(previous == base, |b| b.text_color(rgb(MUTED))),
            )
            .child(
                button("next", "Next ›", cx, move |s, _, _| {
                    s.memory_page(stack, next)
                })
                .when(next == base, |b| b.text_color(rgb(MUTED))),
            )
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
                .when(follow, |b| b.bg(rgb(ACTIVE)).text_color(rgb(GREEN))),
            )
            .child(button(
                "unit",
                if unit == 4 { "Words" } else { "Bytes" },
                cx,
                |s, _, _| {
                    s.unit = 5 - s.unit;
                    if s.unit == 1 && s.format == DISASSEMBLY {
                        s.format = 0;
                    }
                },
            ))
            .child(button("format", FORMATS[self.format], cx, |s, _, _| {
                s.format = (s.format + 1) % FORMATS.len();
                if s.format == DISASSEMBLY {
                    s.unit = 4;
                }
            }));
        if stack {
            let label = if f.sp < lower || f.sp > top || f.sp % 4 != 0 {
                format!("Invalid SP 0x{:05X}", f.sp)
            } else if f.sp == top {
                "Empty stack".into()
            } else {
                format!("{} / {} words", (top - f.sp) / 4, (top - lower) / 4)
            };
            controls = controls.child(div().text_color(rgb(MUTED)).child(label));
        }
        let mut view = col().w_full().p_2().gap_1().child(controls);
        if stack && follow && f.sp == top {
            return view.child(
                div()
                    .text_color(rgb(MUTED))
                    .child("Use Prev or Address to inspect reserved stack memory."),
            );
        }
        let cols = if self.format == 3 || self.format == DISASSEMBLY {
            1
        } else if unit == 1 {
            8
        } else {
            4
        };
        let width = px(match cols {
            1 => 315.,
            4 => 107.,
            _ => 50.,
        });
        let mut head = row()
            .flex_none()
            .font_family(MONO)
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .child(div().w(px(78.)).child("Address"));
        for i in 0..cols {
            head = head.child(div().w(width).child(format!("+{}", i * unit)));
        }
        view = view.child(head);
        let end = (base + page).min(top);
        for start in (base..end).step_by((unit * cols) as usize) {
            let mut line = row()
                .flex_none()
                .font_family(MONO)
                .text_size(px(12.))
                .child(
                    div()
                        .w(px(78.))
                        .text_color(rgb(MUTED))
                        .child(format!("0x{start:05X}")),
                );
            for i in 0..cols {
                let a = start + i * unit;
                if a >= end {
                    break;
                }
                let n = if unit == 1 {
                    f.byte(a) as u32
                } else {
                    f.word(a)
                };
                let selected = a < self.highlight.end && a + unit > self.highlight.start;
                line = line.child(
                    div()
                        .id(("mem", a as usize))
                        .w(width)
                        .cursor_pointer()
                        .when(a == f.pc, |d| d.bg(rgb(0x50392b)).text_color(rgb(ORANGE)))
                        .when(a == f.sp && self.stack_bottom(f).is_some(), |d| {
                            d.bg(rgb(0x23464b)).text_color(rgb(GREEN))
                        })
                        .when(selected, |d| d.bg(rgb(0x674226)).text_color(rgb(ORANGE)))
                        .hover(|d| d.bg(rgb(ACTIVE)))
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
                        .child(value_text(n, unit, self.format)),
                );
            }
            view = view.child(line);
        }
        view
    }
    pub fn problems(&self, cx: &mut Cx) -> Div {
        let mut view = col().gap_1().p_2();
        if let Some(out) = &self.output {
            if out.diagnostics.is_empty() {
                return view.child(format!("{}   ·   No problems", out.entry));
            }
            for (i, (loc, msg)) in out.diagnostics.iter().enumerate() {
                view = view.child(
                    link(
                        format!("problem-{i}"),
                        format!("{}:{}:{}   {msg}", loc.path, loc.line, loc.col),
                        Action::Jump(loc.clone()),
                        cx,
                    )
                    .text_color(rgb(RED)),
                );
            }
        }
        view
    }
    pub fn stages(&self, cx: &mut Cx) -> Div {
        const PAGE: usize = 80;
        let Some(out) = &self.output else {
            return col()
                .p_3()
                .child("Build a program to inspect its compiler stages.");
        };
        let b = &out.build;
        let mut controls = row().flex_wrap().gap_1();
        for (i, t) in ["Tokens", "AST", "Types", "Functions", "Assembly", "Words"]
            .iter()
            .enumerate()
        {
            controls = controls.child(
                button(format!("stage-{i}"), *t, cx, move |s, _, _| {
                    s.stage = i;
                    s.page = 0;
                })
                .when(i == self.stage, |v| {
                    v.bg(rgb(ACTIVE)).text_color(rgb(GREEN))
                }),
            );
        }
        let count = match self.stage {
            0 => b.tokens.len(),
            1 => b.nodes.len(),
            2 => b.analysis.as_ref().map_or(0, |a| a.types.len()),
            3 => b.analysis.as_ref().map_or(0, |a| a.functions.len()),
            4 => out.lines.len(),
            _ => b.program.as_ref().map_or(0, |p| p.words.len()),
        };
        let start = self.page.min(count.saturating_sub(1) / PAGE) * PAGE;
        controls = controls
            .child(button("stage-prev", "‹", cx, |s, _, _| {
                s.page = s.page.saturating_sub(1)
            }))
            .child(format!(
                "{} / {}",
                if count == 0 { 0 } else { start / PAGE + 1 },
                count.div_ceil(PAGE)
            ))
            .child(button("stage-next", "›", cx, move |s, _, _| {
                if start + PAGE < count {
                    s.page += 1;
                }
            }));
        let mut view = col().p_2().child(controls);
        let mut asm = out.assembly.lines().skip(start);
        for i in start..(start + PAGE).min(count) {
            let (text, at) = match self.stage {
                0 => {
                    let tok = &b.tokens[i];
                    (
                        format!("{:12}  {}", tok.kind, tok.text),
                        Some(out.source(tok.span)),
                    )
                }
                1 => {
                    let n = &b.nodes[i];
                    (
                        format!("#{i}  {}  {}   {:?}", n.kind, n.text, n.children),
                        Some(out.source(n.span)),
                    )
                }
                2 => {
                    let (id, t) = b.analysis.as_ref().unwrap().types.get_index(i).unwrap();
                    let n = &b.nodes[*id];
                    (
                        format!("{}  {}   →   {t}", n.kind, n.text),
                        Some(out.source(n.span)),
                    )
                }
                3 => {
                    let (name, f) = b.analysis.as_ref().unwrap().functions.get_index(i).unwrap();
                    (
                        format!("{name}   {}   0x{:05X}   {} slots", f.ty, f.entry, f.slots),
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
                        .map(|r| format!("{:05X}", r.start))
                        .unwrap_or_else(|| "     ".into());
                    (
                        format!("{address}   {}", asm.next().unwrap_or("")),
                        out.lines[i].clone(),
                    )
                }
                _ => {
                    let word = b.program.as_ref().unwrap().words[i];
                    let pc = i as u32 * 4;
                    (
                        format!("{pc:05X}   {word:08X}   {}", ember_asm::disassemble(word)),
                        out.at(pc).cloned(),
                    )
                }
            };
            view = view.child(
                button(format!("record-{i}"), text, cx, move |s, w, cx| {
                    if let Some(at) = &at {
                        s.open(&at.path, Some(at), w, cx)
                    }
                })
                .font_family(MONO)
                .text_size(px(12.))
                .truncate(),
            );
        }
        view
    }
}
