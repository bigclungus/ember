//! Read-only view of unpacked arrays at the waveform cursor. Keep a word
//! address in every format, even for odd-width buses and sparse VCD dumps.
use super::*;
use gpui_component::tooltip::Tooltip;
use memory_grid::{Grid, PAGE};
use memory_trace::Memory;
use ui::{bar, btn, col, glyph, icon, mono, row};
use waves::Radix;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Words,
    Bytes,
    Bits,
    Unsigned,
    Signed,
    Ascii,
}

impl Format {
    fn value(self, bits: &str) -> String {
        match self {
            Self::Words => Radix::Hex.format(bits),
            Self::Bits => Radix::Binary.format(bits),
            Self::Unsigned => Radix::Unsigned.format(bits),
            Self::Signed if bits == "1" => "-1".into(),
            Self::Signed => Radix::Signed.format(bits),
            // Present slices from the most significant end of the vector.
            // Do not invent byte addresses or an ISA-specific byte order.
            Self::Bytes | Self::Ascii => {
                let mut text = String::new();
                for bytes in bits.as_bytes().rchunks(8).rev() {
                    let chunk = std::str::from_utf8(bytes).unwrap();
                    if self == Self::Bytes {
                        if !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(&Radix::Hex.format(chunk));
                    } else {
                        text.push(
                            u8::from_str_radix(chunk, 2)
                                .map(memory_grid::ascii)
                                .unwrap_or('?'),
                        );
                    }
                }
                text
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Panel {
    path: Option<String>,
    start: usize,
    selected: Option<usize>,
    pub format: Format,
}

impl Panel {
    pub fn select(&mut self, path: String) {
        if self.path.as_ref() != Some(&path) {
            self.path = Some(path);
            self.page(0);
        }
    }

    pub fn page(&mut self, pos: usize) {
        self.start = pos;
        self.selected = None;
    }

    fn active<'a>(&self, memories: &'a [Memory]) -> Option<&'a Memory> {
        memories
            .iter()
            .find(|m| Some(&m.path) == self.path.as_ref())
            .or_else(|| memories.first())
    }
}

impl Memory {
    pub fn shape(&self) -> String {
        format!("{} × {} bit", self.entries.len(), self.width)
    }

    // Offsets in the column headers only make sense for adjacent addresses.
    fn sequential(&self, start: usize, end: usize) -> bool {
        let [base] = self.entries[start].1.as_slice() else {
            return false;
        };
        self.entries[start..end]
            .iter()
            .enumerate()
            .all(|(i, (_, addr))| base.checked_add(i as i64) == addr.first().copied())
    }
}

fn indices(text: &str) -> Option<Vec<i64>> {
    fn integer(s: &str) -> Option<i64> {
        let s = s.trim();
        let abs = s.strip_prefix('-').unwrap_or(s);
        if let Some(hex) = abs.strip_prefix("0x").or_else(|| abs.strip_prefix("0X")) {
            let n = i128::from_str_radix(hex, 16).ok()?;
            return i64::try_from(if s.starts_with('-') {
                n.checked_neg()?
            } else {
                n
            })
            .ok();
        }
        s.parse().ok()
    }
    if let Some(s) = text.strip_prefix('[') {
        s.strip_suffix(']')?.split("][").map(integer).collect()
    } else {
        Some(vec![integer(text)?])
    }
}

impl Latch {
    pub(super) fn jump_memory(&mut self, address: &str) -> bool {
        let list = self.browser.memories(&self.trace);
        let Some(memory) = self.memory.active(&list) else {
            return false;
        };
        let Some(pos) = indices(address).and_then(|v| memory.find(&v)) else {
            return false;
        };
        self.memory.page(pos);
        self.memory.selected = Some(pos);
        true
    }

    pub(super) fn memory_body(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let list = self.browser.memories(&self.trace);
        let Some(memory) = self.memory.active(&list) else {
            return col()
                .flex_1()
                .justify_center()
                .items_center()
                .p_3()
                .gap_1()
                .child("No unpacked arrays in this trace")
                .child(div().text_color(t.sub).child(
                    "Build a top containing RAM or ROM, or import a VCD with indexed signals.",
                ));
        };
        let count = memory.entries.len();
        let start = if self.memory.start < count {
            self.memory.start
        } else {
            0
        };
        let end = (start + PAGE).min(count);
        let format = self.memory.format;
        let previous = start.saturating_sub(PAGE);
        let next = if end < count { end } else { start };
        let path = memory.path.clone();
        let label = path
            .strip_prefix(&self.trace.top)
            .and_then(|p| p.strip_prefix('.'))
            .unwrap_or(&path);
        let mut controls = row()
            .id("ram-controls")
            .overflow_x_scroll()
            .flex_none()
            .h(px(34.))
            .text_size(px(12.))
            .px_1()
            .gap_1()
            .border_b_1()
            .border_color(t.rule)
            .child(
                btn("ram-choose", Op::Modal(Popup::Memories), c)
                    .debug_selector(|| "ram-choose".into())
                    .bg(t.bg)
                    .text_color(t.accent)
                    .child(div().max_w(px(190.)).truncate().child(label.to_owned()))
                    .child(glyph("@chevron-down", 12., t.sub))
                    .tooltip(move |w, c| Tooltip::new(path.clone()).build(w, c)),
            )
            .child(div().flex_none().text_color(t.sub).child(memory.shape()))
            .child(bar(t))
            .child(
                icon(
                    "ram-back",
                    "@chevron-left",
                    "Previous page",
                    Op::MemoryPage(previous),
                    c,
                )
                .when(start == previous, |b| b.opacity(0.4)),
            )
            .child(
                btn("ram-index", Op::Modal(Popup::MemoryAddress), c)
                    .bg(t.bg)
                    .text_color(t.accent)
                    .child(mono(memory.address(start)))
                    .tooltip(|w, c| Tooltip::new("Go to word index").build(w, c)),
            )
            .child(
                icon(
                    "ram-next",
                    "@chevron-right",
                    "Next page",
                    Op::MemoryPage(next),
                    c,
                )
                .debug_selector(|| "ram-next".into())
                .when(start == next, |b| b.opacity(0.4)),
            )
            .child(bar(t));
        for (option, name, tip) in [
            (
                Format::Words,
                "Words",
                "Hexadecimal at the declared word width",
            ),
            (
                Format::Bytes,
                "Bytes",
                "Hex bytes per word, most significant first",
            ),
            (Format::Bits, "Bits", "Binary, most significant bit first"),
            (Format::Unsigned, "Unsigned", "Unsigned decimal"),
            (Format::Signed, "Signed", "Signed decimal, two’s complement"),
            (
                Format::Ascii,
                "ASCII",
                "Characters per word, most significant byte first",
            ),
        ] {
            controls = controls.child(
                btn(name, Op::MemoryFormat(option), c)
                    .debug_selector(|| name.into())
                    .text_color(t.sub)
                    .when(format == option, |b| b.bg(t.select).text_color(t.ink))
                    .child(name)
                    .tooltip(move |w, c| Tooltip::new(tip).build(w, c)),
            );
        }

        let mut digits = 3;
        let mut addresses = 7;
        let mut cells = vec![];
        for pos in start..end {
            let bits = memory.bits(&self.trace, pos, self.now);
            let value = format.value(&bits);
            digits = digits.max(value.chars().count());
            addresses = addresses.max(memory.address(pos).len());
            cells.push((value, bits.bytes().all(|bit| bit == b'0')));
        }
        let address_width = 24. + addresses as f32 * 8.;
        let cell_width = 18. + digits as f32 * 8.;
        let cols = if memory.sequential(start, end) {
            [16, 8, 4, 2, 1]
                .into_iter()
                .find(|&n| n as f32 * cell_width <= width - address_width)
                .unwrap_or(1)
        } else {
            1
        };
        let grid = Grid {
            address_width,
            compact: false,
            muted: t.sub,
            section: t.soft,
            mono: MONO,
        };
        let mut table = grid.table(
            "Index",
            (0..cols).map(|i| {
                if cols == 1 {
                    "Value".into()
                } else {
                    format!("+{i:02X}")
                }
            }),
            format == Format::Bits,
        );
        for (r, values) in cells.chunks(cols).enumerate() {
            let first = start + r * cols;
            let mut line = grid.line(memory.address(first));
            for (offset, (value, zero)) in values.iter().enumerate() {
                let pos = first + offset;
                let signal = memory.entries[pos].0;
                let name = self.trace.signals[signal].path.clone();
                let selected = self.memory.selected == Some(pos);
                line = line.child(
                    grid.value(("ram-cell", pos))
                        .text_color(if *zero { t.faint } else { t.ink })
                        .when(selected, |b| b.bg(t.warm).text_color(t.amber))
                        .hover(move |b| b.bg(t.select).text_color(t.ink))
                        .child(value.clone())
                        .tooltip(move |w, c| {
                            Tooltip::new(format!("{name} · Double-click for waveform")).build(w, c)
                        })
                        .on_click(c.listener(move |s, e: &ClickEvent, w, c| {
                            s.memory.selected = Some(pos);
                            if e.click_count() == 2 {
                                s.perform(Op::Signal(signal), w, c);
                            }
                            c.notify();
                        })),
                );
            }
            table = table.child(line.children((values.len()..cols).map(|_| grid.cell())));
        }
        col().flex_1().min_w_0().child(controls).child(grid.scroll(
            format!("ram-{}-{start}", memory.path),
            table,
            address_width + cols as f32 * cell_width,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn views_keep_declared_width_and_show_high_byte_first() {
        let word = "1111111101000001";
        assert_eq!(Format::Words.value(word), "FF41");
        assert_eq!(Format::Bytes.value(word), "FF 41");
        assert_eq!(Format::Bits.value(word), word);
        assert_eq!(Format::Unsigned.value(word), "65345");
        assert_eq!(Format::Signed.value(word), "-191");
        assert_eq!(Format::Ascii.value(word), "·A");
        assert_eq!(Format::Signed.value("1"), "-1");
        assert_eq!(Format::Bytes.value("101010101010"), "A AA");
        assert_eq!(Format::Bytes.value("0001xxxxzzzz0000"), "1X Z0");
    }

    #[test]
    fn jumping_handles_hex_signed_and_nested_addresses() {
        assert_eq!(indices("0xF8"), Some(vec![248]));
        assert_eq!(indices("[-0xa][5]"), Some(vec![-10, 5]));
        assert_eq!(indices("0x"), None);
        assert_eq!(indices("[4][1"), None);
    }
}

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn browse_ram_in_dock_and_follow_trace_time(cx: &mut gpui::TestAppContext) {
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("data_ram.sv"),
        "module data_ram; endmodule",
    )
    .unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| {
        let mut latch = Latch::new(Some(project.path().to_owned()), w, c);
        latch.trace = Arc::new(Trace {
            signals: (0..256)
                .map(|i| sim::Signal {
                    path: format!("data_ram.store[{i}]"),
                    name: format!("store[{i}]"),
                    width: 16,
                    changes: vec![(0, "0".repeat(16)), (5, format!("{i:016b}"))],
                })
                .collect(),
            top: "data_ram".into(),
            duration_ns: 20,
            edges: vec![0, 5, 10, 15],
            ..Default::default()
        });
        latch.now = 0;
        latch
    });
    cx.simulate_resize(size(px(1260.), px(800.)));
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        cx.update(|w, c| w.draw(c).clear(c));
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
    };
    click(cx, "dock-Memory");
    click(cx, "ram-next");
    click(cx, "Bytes");
    cx.update(|w, c| {
        view.update(c, |s, c| {
            assert!(s.tab == DockTab::Memory);
            assert_eq!(s.memory.start, 64);
            assert_eq!(s.memory.format, Format::Bytes);
            assert!(s.jump_memory("0xff"));
            assert!(!s.jump_memory("256"));
            let memories = s.browser.memories(&s.trace);
            let m = s.memory.active(&memories).unwrap();
            let cell = |s: &Latch| {
                s.memory
                    .format
                    .value(&m.bits(&s.trace, s.memory.start, s.now))
            };
            assert_eq!(cell(s), "00 00");
            s.perform(Op::Step, w, c);
            assert!(s.tab == DockTab::Memory);
            assert_eq!(cell(s), "00 FF");
            s.perform(Op::Back, w, c);
            assert_eq!(cell(s), "00 00");
        })
    });
    click(cx, "Bits");
    click(cx, "dock-Waveforms");
    click(cx, "dock-Memory");
    cx.read(|c| {
        let s = view.read(c);
        assert_eq!(s.memory.start, 255);
        assert_eq!(s.memory.format, Format::Bits);
    });
}
