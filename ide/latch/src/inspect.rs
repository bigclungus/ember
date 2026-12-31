//! Index array entries once per trace. The visible list only contains row
//! descriptors and GPUI materializes the current viewport on demand.
use super::ui::{btn, col, glyph, hex, icon, mono, row, rule};
use super::*;
use gpui_component::{Sizable, input::Input, scroll::Scrollbar, tooltip::Tooltip};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Weak};

const PAGE: usize = 64;
const ROW_HEIGHT: f32 = 30.;

type GroupKey = (String, Option<usize>);

enum Item {
    Signal(usize),
    Array {
        base: String,
        entries: Vec<(usize, Vec<i64>)>,
    },
}

#[derive(Debug)]
enum Row {
    Signal(usize, bool),
    Group {
        key: GroupKey,
        label: String,
        count: usize,
        expanded: bool,
    },
}

#[derive(Default)]
struct Index {
    trace: Weak<Trace>,
    top: String,
    paths: Vec<String>,
    items: Vec<Item>,
    query: String,
    expanded: HashSet<GroupKey>,
    collapsed_matches: HashSet<GroupKey>,
    rows: Option<Rc<Vec<Row>>>,
    last_watch: Option<usize>,
}

// Only unpacked elements end in an integer index. Packed ranges and scopes
// like alu[3].sum are still ordinary signals.
fn element(path: &str) -> Option<(&str, Vec<i64>)> {
    let mut base = path;
    let mut indices = Vec::new();
    while let Some((prefix, index)) = base.strip_suffix(']').and_then(|v| v.rsplit_once('[')) {
        let Ok(index) = index.parse::<i64>() else {
            break;
        };
        indices.push(index);
        base = prefix;
    }
    indices.reverse();
    (!indices.is_empty() && !base.is_empty()).then_some((base, indices))
}

fn relative<'a>(path: &'a str, top: &str) -> &'a str {
    path.strip_prefix(top)
        .and_then(|s| s.strip_prefix('.'))
        .unwrap_or(path)
}

impl Index {
    fn load(&mut self, trace: &Arc<Trace>) {
        self.trace = Arc::downgrade(trace);
        if trace.top != self.top {
            self.expanded.clear();
            self.top.clone_from(&trace.top);
        }
        self.paths.clear();
        self.items.clear();
        self.last_watch = None;
        self.rows = None;
        self.collapsed_matches.clear();
        let mut groups = HashMap::new();
        for (i, s) in trace.signals.iter().enumerate() {
            self.paths.push(s.path.to_lowercase());
            let Some((base, indices)) = element(&s.path) else {
                self.items.push(Item::Signal(i));
                continue;
            };
            let slot = *groups.entry(base).or_insert_with(|| {
                self.items.push(Item::Array {
                    base: base.to_owned(),
                    entries: vec![],
                });
                self.items.len() - 1
            });
            if let Item::Array { entries, .. } = &mut self.items[slot] {
                entries.push((i, indices));
            }
        }
        self.expanded
            .retain(|(path, _)| groups.contains_key(path.as_str()));
        for item in &mut self.items {
            if let Item::Array { entries, .. } = item {
                entries.sort_by(|a, b| a.1.cmp(&b.1));
            }
        }
    }

    fn toggle(&mut self, key: GroupKey, opened: bool) {
        if opened {
            self.expanded.remove(&key);
            self.collapsed_matches.insert(key);
        } else {
            self.collapsed_matches.remove(&key);
            self.expanded.insert(key);
        }
        self.rows = None;
    }

    fn reveal(&mut self, watch: usize) {
        for item in &self.items {
            let Item::Array { base, entries } = item else {
                continue;
            };
            if let Some(n) = entries.iter().position(|(i, _)| *i == watch) {
                let base = base.clone();
                self.toggle((base.clone(), Some(n / PAGE)), false);
                self.toggle((base, None), false);
                break;
            }
        }
    }

    fn rows(
        &mut self,
        trace: &Arc<Trace>,
        query: &str,
        watched: Option<usize>,
        scroll: &UniformListScrollHandle,
    ) -> Rc<Vec<Row>> {
        let new_trace = self.trace.as_ptr() != Arc::as_ptr(trace);
        let reset_scroll = new_trace && trace.top != self.top;
        if new_trace {
            self.load(trace);
        }
        let query = query.trim().to_lowercase();
        let changed = self.query != query;
        if changed {
            self.query = query;
            self.rows = None;
            self.collapsed_matches.clear();
        }
        let reveal = watched.filter(|_| self.last_watch != watched);
        self.last_watch = watched;
        if let Some(watch) = reveal {
            self.reveal(watch);
        }
        let rows = self.rows.get_or_insert_with(|| {
            let mut rows = vec![];
            let matches = |index: usize| self.paths[index].contains(&self.query);
            let open = |key: &GroupKey, count: usize| {
                self.expanded.contains(key)
                    || (!self.query.is_empty()
                        && count <= PAGE
                        && !self.collapsed_matches.contains(key))
            };
            for item in &self.items {
                match item {
                    Item::Signal(i) => {
                        if matches(*i) {
                            rows.push(Row::Signal(*i, false))
                        }
                    }
                    Item::Array { base, entries } => {
                        let count = entries.iter().filter(|(i, _)| matches(*i)).count();
                        if count == 0 {
                            continue;
                        }
                        let key = (base.clone(), None);
                        let expanded = open(&key, count);
                        rows.push(Row::Group {
                            key,
                            label: relative(base, &self.top).to_string(),
                            count,
                            expanded,
                        });
                        if !expanded {
                            continue;
                        }
                        for (page, chunk) in entries.chunks(PAGE).enumerate() {
                            if entries.len() > PAGE * 2 {
                                let n = chunk.iter().filter(|(i, _)| matches(*i)).count();
                                if n == 0 {
                                    continue;
                                }
                                let key = (base.clone(), Some(page));
                                let expanded = open(&key, count);
                                let suffix = |id: usize| {
                                    trace.signals[id].path.trim_start_matches(base.as_str())
                                };
                                let label = format!(
                                    "{} … {}",
                                    suffix(chunk[0].0),
                                    suffix(chunk.last().unwrap().0)
                                );
                                rows.push(Row::Group {
                                    key,
                                    label,
                                    count: n,
                                    expanded,
                                });
                                if !expanded {
                                    continue;
                                }
                            }
                            for &(i, _) in chunk {
                                if matches(i) {
                                    rows.push(Row::Signal(i, true));
                                }
                            }
                        }
                    }
                }
            }
            Rc::new(rows)
        });
        if let Some(at) = reveal.and_then(|watched| {
            rows.iter()
                .position(|r| matches!(r,Row::Signal(i,_) if *i==watched))
        }) {
            scroll.scroll_to_item(at, ScrollStrategy::Center);
        } else if changed || reset_scroll {
            scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        } else {
            // Folding a large page can leave the previous scroll offset
            // beyond the end of the shorter list.
            let state = scroll.0.borrow();
            let handle = &state.base_handle;
            let offset = handle.offset();
            let limit =
                (handle.bounds().size.height - px(rows.len() as f32 * ROW_HEIGHT)).min(px(0.));
            if offset.y < limit {
                handle.set_offset(point(offset.x, limit));
            }
        }
        rows.clone()
    }
}

pub(super) struct Browser {
    index: RefCell<Index>,
    last_top: RefCell<String>,
    scroll: UniformListScrollHandle,
    filter: Entity<InputState>,
}

impl Browser {
    pub(super) fn new(window: &mut Window, c: &mut Context<Latch>) -> Self {
        let filter = c.new(|c| {
            InputState::new(window, c)
                .placeholder("Filter waves…")
                .validate(|s, _| !s.contains(['\r', '\n']))
        });
        c.subscribe(&filter, |s, field, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                let query = field.read(c).value();
                s.waves.update(c, |waves, c| waves.set_filter(&query, c));
                c.notify();
            }
        })
        .detach();
        Self {
            index: RefCell::default(),
            last_top: RefCell::default(),
            scroll: UniformListScrollHandle::new(),
            filter,
        }
    }
}

impl Latch {
    pub(super) fn sync_wave_controls(&self, w: &mut Window, c: &mut Context<Self>) {
        if self.browser.last_top.borrow().as_str() != self.trace.top {
            self.browser
                .last_top
                .borrow_mut()
                .clone_from(&self.trace.top);
            self.browser.index.replace(Index::default());
            self.browser
                .scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
            if !self.search.read(c).value().is_empty() {
                self.search.update(c, |field, c| field.set_value("", w, c));
            }
        }
        if self.waves.read(c).filter().is_empty()
            && !self.browser.filter.read(c).value().trim().is_empty()
        {
            self.browser.filter.update(c, |v, c| v.set_value("", w, c));
        }
        c.notify();
    }

    pub(super) fn waveform_controls(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let waves = self.waves.read(c);
        let count = waves.pin_count();
        let active = waves.pins_only();
        let hint = if count == 0 {
            "Pin signals beside their names"
        } else if active {
            "Show all waveforms"
        } else {
            "Show only pinned waveforms"
        };
        row()
            .gap(px(4.))
            .w(px(212.))
            .min_w(px(152.))
            .flex_shrink(1.)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&self.browser.filter).small().cleanable(true)),
            )
            .child(
                row()
                    .id("pins-only")
                    .h(px(26.))
                    .min_w(px(56.))
                    .justify_center()
                    .flex_none()
                    .px(px(7.))
                    .gap(px(5.))
                    .rounded(px(5.))
                    .text_color(if active { t.accent } else { t.sub })
                    .when(active, |d| d.bg(t.select))
                    .when(count != 0, |d| {
                        d.cursor_pointer().hover(move |h| h.bg(t.soft))
                    })
                    .on_click(c.listener(move |s, _, _, c| {
                        if count == 0 {
                            return;
                        }
                        s.waves.update(c, |waves, c| waves.toggle_pins_only(c));
                    }))
                    .child(glyph("pin", 15., if active { t.accent } else { t.sub }))
                    .child(if count == 0 {
                        "Pinned".into()
                    } else {
                        format!("{count}")
                    })
                    .tooltip(move |w, c| Tooltip::new(hint).build(w, c)),
            )
    }

    pub(super) fn signal_browser(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let rows = self.browser.index.borrow_mut().rows(
            &self.trace,
            &self.search.read(c).value(),
            self.watched,
            &self.browser.scroll,
        );
        let mut panel = col().flex_1().child(
            div()
                .p(px(9.))
                .flex_none()
                .child(Input::new(&self.search).small().cleanable(true)),
        );
        if rows.is_empty() {
            panel = panel.child(
                div()
                    .p_2()
                    .flex_1()
                    .text_color(t.sub)
                    .child("No matching signals"),
            );
        } else {
            let list = uniform_list(
                "inspect-list",
                rows.len(),
                c.processor(move |s, range: Range<usize>, _, c| {
                    rows[range]
                        .iter()
                        .map(|r| s.signal_row(r, c))
                        .collect::<Vec<_>>()
                }),
            )
            .size_full()
            .min_h_0()
            .track_scroll(&self.browser.scroll);
            panel = panel.child(
                div()
                    .min_h_0()
                    .flex_1()
                    .relative()
                    .overflow_hidden()
                    .px(px(5.))
                    .child(list)
                    .child(Scrollbar::vertical(&self.browser.scroll)),
            );
        }
        if let Some((i, s)) = self
            .watched
            .and_then(|i| self.trace.signals.get(i).map(|s| (i, s)))
        {
            let bits = s.value_at(self.now);
            let pinned = self.waves.read(c).is_pinned(i);
            let path = s.path.clone();
            panel = panel.child(rule(t)).child(
                col()
                    .flex_none()
                    .p(px(10.))
                    .gap(px(4.))
                    .child(
                        row()
                            .child(
                                div()
                                    .id("watch-path")
                                    .min_w_0()
                                    .flex_1()
                                    .child(mono(path.clone()).text_color(t.accent))
                                    .tooltip(move |w, c| Tooltip::new(path.clone()).build(w, c)),
                            )
                            .child(
                                row()
                                    .id("pin-watch")
                                    .cursor_pointer()
                                    .justify_center()
                                    .size(px(22.))
                                    .rounded(px(4.))
                                    .when(pinned, |d| d.bg(t.select))
                                    .hover(move |h| h.bg(t.soft))
                                    .on_click(c.listener(move |view, _, _, c| {
                                        view.waves.update(c, |v, c| v.toggle_pin(i, c))
                                    }))
                                    .child(glyph("pin", 15., if pinned { t.accent } else { t.sub }))
                                    .tooltip(move |w, c| {
                                        Tooltip::new(if pinned {
                                            "Unpin waveform"
                                        } else {
                                            "Pin waveform"
                                        })
                                        .build(w, c)
                                    }),
                            ),
                    )
                    .child(format!(
                        "{} bits   ·   {} transitions",
                        s.width,
                        s.changes.len().saturating_sub(1)
                    ))
                    .child(mono(format!("{}'b{}", s.width, bits)).text_color(t.sub))
                    .when_some(u64::from_str_radix(bits, 2).ok(), |d, n| {
                        d.child(mono(format!("{}  ·  {n} unsigned", hex(bits))))
                    }),
            );
        }
        panel
    }

    fn signal_row(&self, entry: &Row, c: &Context<Self>) -> Div {
        let t = theme(c);
        let line = row().w_full().h(px(ROW_HEIGHT)).flex_none();
        match entry {
            Row::Group {
                key,
                label,
                count,
                expanded,
            } => {
                let key = key.clone();
                let expanded = *expanded;
                let nested = key.1.is_some();
                let title = key.0.clone();
                line.child(
                    row()
                        .id(SharedString::from(format!("group-{key:?}")))
                        .h_full()
                        .w_full()
                        .pl(px(if nested { 24. } else { 7. }))
                        .pr(px(12.))
                        .gap(px(7.))
                        .rounded(px(5.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(t.soft))
                        .on_click(c.listener(move |view, _, _, c| {
                            view.browser
                                .index
                                .borrow_mut()
                                .toggle(key.clone(), expanded);
                            c.notify()
                        }))
                        .child(glyph(
                            if expanded {
                                "@chevron-down"
                            } else {
                                "@chevron-right"
                            },
                            14.,
                            t.sub,
                        ))
                        .child(
                            mono(label.clone())
                                .min_w_0()
                                .flex_1()
                                .text_color(if nested { t.sub } else { t.ink }),
                        )
                        .child(div().text_size(px(11.)).text_color(t.sub).child(if nested {
                            count.to_string()
                        } else if *count == 1 {
                            "1 item".into()
                        } else {
                            format!("{count} items")
                        }))
                        .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c)),
                )
            }
            Row::Signal(index, child) => {
                let i = *index;
                let signal = &self.trace.signals[i];
                let visible = self.waves.read(c).is_visible(i);
                let path = signal.path.clone();
                let name = if *child {
                    signal.name.clone()
                } else {
                    relative(&signal.path, &self.trace.top).to_owned()
                };
                line.child(
                    row()
                        .w_full()
                        .h_full()
                        .rounded(px(4.))
                        .when(*child, |d| d.pl(px(10.)))
                        .when(self.watched == Some(i), |d| d.bg(t.select))
                        .child(
                            icon(
                                ("vis", i),
                                if visible { "@eye" } else { "@eye-off" },
                                if visible {
                                    "Hide waveform"
                                } else {
                                    "Add waveform"
                                },
                                Op::Track(i),
                                c,
                            )
                            .size(px(25.))
                            .opacity(if visible { 1. } else { 0.5 }),
                        )
                        .child(
                            btn(("net", i), Op::Signal(i), c)
                                .min_w_0()
                                .flex_1()
                                .px(px(3.))
                                .child(mono(name).min_w_0().flex_1())
                                .child(
                                    mono(hex(signal.value_at(self.now)))
                                        .max_w(px(84.))
                                        .text_color(t.green),
                                )
                                .tooltip(move |w, c| Tooltip::new(path.clone()).build(w, c)),
                        )
                        .child(
                            icon(("board-pin", i), "board", "Display on board", Op::Pin(i), c)
                                .size(px(26.))
                                .opacity(if self.board == Some(i) { 1. } else { 0.65 }),
                        ),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Index, PAGE, Rc, Row, Trace, UniformListScrollHandle, element, sim};

    fn signal(path: String) -> sim::Signal {
        sim::Signal {
            name: path.rsplit('.').next().unwrap().into(),
            path,
            width: 8,
            changes: vec![],
        }
    }

    fn memory(count: usize) -> Arc<Trace> {
        let mut trace = Trace {
            top: "tb".into(),
            ..Default::default()
        };
        trace.signals = (0..count)
            .rev()
            .map(|i| signal(format!("tb.DUT.RAM[{i}]")))
            .collect();
        Arc::new(trace)
    }

    #[test]
    fn indices_accept_nested_arrays_but_not_bit_ranges_or_module_scopes() {
        assert_eq!(
            element("tb.s.mem[9][-12]"),
            Some(("tb.s.mem", vec![9, -12]))
        );
        assert_eq!(element("tb.u[2].sig"), None);
        assert_eq!(element("tb.bus[31:0]"), None);
    }

    #[test]
    fn large_arrays_paginate_numerically_and_reveal_watched_signal() {
        let trace = memory(1024);
        let scroll = UniformListScrollHandle::new();
        let mut index = Index::default();
        let initial = index.rows(&trace, "", None, &scroll);
        assert_eq!(initial.len(), 1);
        assert!(matches!(
            initial[0],
            Row::Group {
                expanded: false,
                count: 1024,
                ..
            }
        ));
        index.toggle(("tb.DUT.RAM".into(), None), false);
        let pages = index.rows(&trace, "", None, &scroll);
        assert_eq!(pages.len(), 17);
        assert!(matches!(&pages[1],Row::Group{label,..} if label=="[0] … [63]"));
        let opened = index.rows(&trace, "", Some(1), &scroll);
        assert_eq!(opened.len(), 17 + PAGE);
        assert!(matches!(opened[opened.len() - 2], Row::Signal(1, true)));
        assert!(Rc::ptr_eq(
            &opened,
            &index.rows(&trace, "", Some(1), &scroll)
        ));
        index.toggle(("tb.DUT.RAM".into(), None), true);
        assert_eq!(index.rows(&trace, "", Some(1), &scroll).len(), 1);
    }

    #[test]
    fn search_reaches_entire_trace_and_keeps_same_named_arrays_separate() {
        let mut trace = memory(4096);
        Arc::make_mut(&mut trace)
            .signals
            .push(signal("tb.Other.RAM[0]".into()));
        let mut index = Index::default();
        let scroll = UniformListScrollHandle::new();
        assert_eq!(index.rows(&trace, "", None, &scroll).len(), 2);
        let result = index.rows(&trace, "dUt.Ram[0]", None, &scroll);
        assert_eq!(result.len(), 3);
        assert!(matches!(result[2], Row::Signal(4095, true)));
        let singles = Arc::new(Trace {
            signals: (0..2048).map(|i| signal(format!("tb.net{i}"))).collect(),
            ..Default::default()
        });
        assert_eq!(index.rows(&singles, "net", None, &scroll).len(), 2048);
    }
}
