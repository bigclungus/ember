//! A seekable digital timing diagram. Only visible tracks and transitions
//! participate in a frame. Time stays in ns until the final screen transform.
use crate::{
    Palette,
    sim::{Signal, Trace},
    theme,
};
use gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, EventEmitter, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Point, ScrollEvent, TextRun, Window,
    canvas, div, fill, font, point, prelude::*, px, rgb, size,
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

const HEADER: f32 = 28.;
const ROW: f32 = 35.;
const AMPLITUDE: f32 = 9.;
const LABEL_WIDTH: f32 = 221.;
// Very wide memory dumps can have tens of thousands of bits per value.
const MAX_EXPAND: usize = 4096;
const MAX_DECIMAL: usize = 256;

pub enum WaveEvent {
    Seek(u64),
    Select(usize),
    PinsChanged,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Radix {
    #[default]
    Hex,
    Unsigned,
    Signed,
    Binary,
}

impl Radix {
    pub(super) fn format(self, bits: &str) -> String {
        if bits.len() <= 1 || matches!(self, Self::Binary) {
            return bits.to_ascii_uppercase();
        }
        if matches!(self, Self::Hex) {
            let mut result = String::with_capacity(bits.len().div_ceil(4));
            for chunk in bits.as_bytes().rchunks(4).rev() {
                let digit = chunk.iter().try_fold(0usize, |value, &bit| match bit {
                    b'0' | b'1' => Some(2 * value + usize::from(bit - b'0')),
                    _ => None,
                });
                result.push(match digit {
                    Some(v) => b"0123456789ABCDEF"[v] as char,
                    None if chunk.iter().all(|b| b.eq_ignore_ascii_case(&b'z')) => 'Z',
                    None => 'X',
                });
            }
            return result;
        }
        if bits.bytes().any(|b| !matches!(b, b'0' | b'1')) {
            return if bits.bytes().all(|b| b.eq_ignore_ascii_case(&b'z')) {
                "Z"
            } else {
                "X"
            }
            .into();
        }
        // Do not run a quadratic conversion for megabit vectors on each frame.
        if bits.len() > MAX_DECIMAL {
            return format!("0x{}", Self::Hex.format(bits));
        }
        // Decimal by doubling base-10 digits, including vectors wider than a
        // machine integer. Two's complement magnitude is ~bits + 1.
        let negative = matches!(self, Self::Signed) && bits.starts_with('1');
        let mut digits = vec![0u8];
        for (i, bit) in bits.bytes().enumerate() {
            let mut carry = (bit - b'0') ^ u8::from(negative);
            if negative && i + 1 == bits.len() {
                carry += 1;
            }
            for d in &mut digits {
                let digit = 2 * *d + carry;
                *d = digit % 10;
                carry = digit / 10;
            }
            if carry != 0 {
                digits.push(carry);
            }
        }
        let mut text = String::with_capacity(digits.len() + 1);
        if negative {
            text.push('-');
        }
        text.extend(digits.into_iter().rev().map(|d| char::from(b'0' + d)));
        text
    }
}

#[derive(Clone, Copy)]
struct Axis {
    start: f64,
    span: f64,
    end: u64,
}

impl Axis {
    fn full(end: u64) -> Self {
        Self {
            start: 0.,
            span: end.max(1) as f64,
            end,
        }
    }

    fn fraction(self, ns: u64) -> f64 {
        (ns as f64 - self.start) / self.span
    }

    fn at(self, fraction: f64) -> u64 {
        ((self.start + fraction.clamp(0., 1.) * self.span).round() as u64).min(self.end)
    }

    fn center_on(&mut self, time: u64) {
        if !(0.0..=1.0).contains(&self.fraction(time)) {
            self.move_to(time as f64 - self.span * 0.5);
        }
    }

    fn move_to(&mut self, start: f64) {
        self.start = start.clamp(0., (self.end as f64 - self.span).max(0.));
    }

    fn zoom(&mut self, factor: f64, at: f64) {
        let span = (self.span * factor).clamp(1., self.end.max(1) as f64);
        let shift = at.clamp(0., 1.) * (self.span - span);
        self.span = span;
        self.move_to(self.start + shift);
    }

    fn tick_step(self, width: f32) -> u64 {
        let desired =
            self.span * (42. + 6. * self.end.to_string().len() as f64) / width.max(1.) as f64;
        let decade = 10f64.powf(desired.max(1.).log10().floor());
        ([1., 2., 5., 10.]
            .into_iter()
            .map(|m| m * decade)
            .find(|&v| v >= desired)
            .unwrap_or(10. * decade) as u64)
            .max(1)
    }
}

#[derive(Clone)]
struct Track {
    index: usize,
    bit: Option<usize>,
    label: String,
}

/// Start with the outermost signal by each local name. Testbench aliases
/// and memory words stay accessible from Inspect without hiding CPU state.
fn default_tracks(trace: &Trace) -> Vec<usize> {
    let mut order: Vec<_> = (0..trace.signals.len()).collect();
    order.sort_by_cached_key(|&index| {
        let signal = &trace.signals[index];
        let priority = match signal.name.to_ascii_lowercase().as_str() {
            name if crate::sim::clock(name) => 0,
            "rst" | "reset" | "rst_n" | "reset_n" | "i_rst" => 1,
            "en" | "enable" | "i_en" => 2,
            "pc" | "program_counter" | "count" => 3,
            "instruction" | "instr" | "ir" => 4,
            "acc" | "accumulator" => 5,
            _ => 6,
        };
        (
            signal.name.contains('['),
            signal.path.matches('.').count(),
            priority,
        )
    });
    let mut seen = HashSet::new();
    order
        .into_iter()
        .filter(|&index| seen.insert(trace.signals[index].name.as_str()))
        .take(12)
        .collect()
}

impl Track {
    fn bus(&self, signal: &Signal) -> bool {
        self.bit.is_none() && signal.width > 1
    }

    fn can_expand(&self, signal: &Signal) -> bool {
        self.bus(signal) && signal.width <= MAX_EXPAND
    }

    fn value<'a>(&self, bits: &'a str) -> &'a str {
        match self.bit {
            Some(i) if i < bits.len() => &bits[bits.len() - i - 1..bits.len() - i],
            Some(_) => "X",
            None => bits,
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Seek,
    Pan(f32, f64),
    Resize,
    Scroll(f32, f32),
}

pub struct Waves {
    trace: Arc<Trace>,
    time: u64,
    reference: Option<u64>,
    visible: Vec<usize>,
    pins: HashSet<usize>,
    pins_only: bool,
    filter: String,
    expanded: HashSet<usize>,
    tracks: Rc<Vec<Track>>,
    selected: Option<usize>,
    axis: Axis,
    radix: Radix,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    labels: f32,
    scroll: f32,
    drag: Option<Drag>,
    cursor: CursorStyle,
}

impl EventEmitter<WaveEvent> for Waves {}

impl Waves {
    pub fn new() -> Self {
        Self {
            trace: Arc::new(Trace::default()),
            time: 0,
            reference: None,
            visible: vec![],
            pins: HashSet::new(),
            pins_only: false,
            filter: String::new(),
            expanded: HashSet::new(),
            tracks: Rc::new(vec![]),
            selected: None,
            axis: Axis::full(0),
            radix: Radix::Hex,
            bounds: Rc::default(),
            labels: LABEL_WIDTH,
            scroll: 0.,
            drag: None,
            cursor: CursorStyle::Arrow,
        }
    }

    pub fn set_trace(&mut self, trace: Arc<Trace>, time: u64, cx: &mut Context<Self>) {
        self.replace_trace(trace);
        self.set_time(time, cx);
        cx.emit(WaveEvent::PinsChanged);
    }

    fn replace_trace(&mut self, trace: Arc<Trace>) {
        // Resolve layouts by hierarchical path, since Verilator can renumber
        // signals when the source changes.
        let same_top = self.trace.top == trace.top && !self.trace.signals.is_empty();
        let ids: HashMap<_, _> = trace
            .signals
            .iter()
            .enumerate()
            .map(|(i, s)| (s.path.as_str(), i))
            .collect();
        let resolve = |i: &usize| ids.get(self.trace.signals[*i].path.as_str()).copied();
        let preserved: Vec<_> = self.visible.iter().filter_map(resolve).collect();
        if same_top && (!preserved.is_empty() || self.visible.is_empty()) {
            self.visible = preserved;
            self.pins = self.pins.iter().filter_map(resolve).collect();
            self.pins_only &= !self.pins.is_empty();
            self.expanded = self.expanded.iter().filter_map(resolve).collect();
            self.selected = self.selected.as_ref().and_then(resolve);
            self.reference = self.reference.filter(|&r| r <= trace.duration_ns);
            if self.axis.span >= self.axis.end as f64 {
                self.axis = Axis::full(trace.duration_ns);
            } else {
                self.axis.end = trace.duration_ns;
                self.axis.zoom(1., 0.);
            }
        } else {
            self.visible = default_tracks(&trace);
            self.pins.clear();
            self.pins_only = false;
            self.filter.clear();
            self.expanded.clear();
            self.selected = None;
            self.reference = None;
            self.scroll = 0.;
            self.axis = Axis::full(trace.duration_ns);
        }
        self.trace = trace;
        self.rebuild_tracks();
    }

    pub fn set_time(&mut self, time: u64, cx: &mut Context<Self>) {
        self.time = time.min(self.trace.duration_ns);
        self.axis.center_on(self.time);
        cx.notify();
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.axis.zoom(0.5, self.axis.fraction(self.time));
        cx.notify();
    }

    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.axis.zoom(2., self.axis.fraction(self.time));
        cx.notify();
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.axis = Axis::full(self.trace.duration_ns);
        cx.notify();
    }

    pub fn cycle_radix(&mut self, cx: &mut Context<Self>) {
        self.radix = match self.radix {
            Radix::Hex => Radix::Unsigned,
            Radix::Unsigned => Radix::Signed,
            Radix::Signed => Radix::Binary,
            Radix::Binary => Radix::Hex,
        };
        cx.notify();
    }

    pub fn radix(&self) -> &'static str {
        match self.radix {
            Radix::Hex => "Hex",
            Radix::Unsigned => "Dec",
            Radix::Signed => "Signed",
            Radix::Binary => "Bin",
        }
    }

    pub fn is_visible(&self, index: usize) -> bool {
        self.visible.contains(&index)
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, text: &str, cx: &mut Context<Self>) {
        let filter = text.trim().to_lowercase();
        if filter != self.filter {
            self.filter = filter;
            self.scroll = 0.;
            self.rebuild_tracks();
            cx.notify();
        }
    }

    pub fn pin_count(&self) -> usize {
        self.pins.len()
    }

    pub fn is_pinned(&self, index: usize) -> bool {
        self.pins.contains(&index)
    }

    pub fn pins_only(&self) -> bool {
        self.pins_only
    }

    pub fn toggle_pins_only(&mut self, cx: &mut Context<Self>) {
        self.pins_only = !self.pins_only && !self.pins.is_empty();
        self.scroll = 0.;
        self.rebuild_tracks();
        cx.emit(WaveEvent::PinsChanged);
        cx.notify();
    }

    pub fn toggle_pin(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.trace.signals.len() {
            return;
        }
        if !self.pins.remove(&index) {
            self.pins.insert(index);
            if !self.is_visible(index) {
                self.visible.push(index);
            }
        }
        self.pins_only &= !self.pins.is_empty();
        self.rebuild_tracks();
        cx.emit(WaveEvent::PinsChanged);
        cx.notify();
    }

    fn matches(&self, index: usize) -> bool {
        self.filter.is_empty()
            || self.trace.signals[index]
                .path
                .to_lowercase()
                .contains(&self.filter)
    }

    pub fn toggle_signal(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.is_visible(index) {
            self.visible.retain(|&id| id != index);
            self.expanded.remove(&index);
            if self.pins.remove(&index) {
                self.pins_only &= !self.pins.is_empty();
                cx.emit(WaveEvent::PinsChanged);
            }
            if self.selected == Some(index) {
                self.selected = None;
            }
            self.rebuild_tracks();
            cx.notify();
        } else {
            self.show_signal(index, cx);
        }
    }

    pub fn show_signal(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.trace.signals.len() {
            return;
        }
        let new_track = !self.is_visible(index);
        let excluded = self.pins_only && !self.pins.contains(&index);
        if new_track || excluded || !self.matches(index) {
            if new_track {
                self.visible.push(index);
            }
            if excluded {
                self.pins_only = false;
            }
            if !self.matches(index) {
                self.filter.clear();
            }
            self.rebuild_tracks();
            cx.emit(WaveEvent::PinsChanged);
        }
        self.selected = Some(index);
        if let Some(row) = self.tracks.iter().position(|r| r.index == index) {
            let top = row as f32 * ROW;
            let height = self.geometry().body_height().max(ROW);
            self.scroll = self.scroll.clamp(top + ROW - height, top).max(0.);
        }
        cx.notify();
    }

    fn rebuild_tracks(&mut self) {
        let mut tracks = vec![];
        let mut names = HashMap::new();
        for &index in &self.visible {
            let path = self.trace.signals[index].path.as_str();
            for start in std::iter::once(0).chain(path.match_indices('.').map(|(i, _)| i + 1)) {
                *names.entry(&path[start..]).or_insert(0) += 1;
            }
        }
        for &index in &self.visible {
            if (self.pins_only && !self.pins.contains(&index)) || !self.matches(index) {
                continue;
            }
            let signal = &self.trace.signals[index];
            let name = signal
                .path
                .rmatch_indices('.')
                .map(|(i, _)| &signal.path[i + 1..])
                .find(|suffix| names.get(*suffix) == Some(&1))
                .unwrap_or(signal.path.as_str());
            let label = if signal.width > 1 {
                format!("{name}[{}:0]", signal.width - 1)
            } else {
                name.to_owned()
            };
            tracks.push(Track {
                index,
                bit: None,
                label,
            });
            if self.expanded.contains(&index) && signal.width <= MAX_EXPAND {
                for bit in (0..signal.width).rev() {
                    tracks.push(Track {
                        index,
                        bit: Some(bit),
                        label: format!("{name}[{bit}]"),
                    });
                }
            }
        }
        self.tracks = Rc::new(tracks);
        self.scroll = self.geometry().scroll;
    }

    fn geometry(&self) -> Geometry {
        Geometry::new(
            self.bounds.get(),
            self.labels,
            self.scroll,
            self.tracks.len(),
        )
    }

    fn seek(&mut self, time: u64, cx: &mut Context<Self>) {
        self.time = time;
        cx.emit(WaveEvent::Seek(time));
        cx.notify();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let g = self.geometry();
        let (x, y) = g.local(event.position);
        if (x - g.labels).abs() < 4. {
            if event.click_count > 1 {
                self.labels = LABEL_WIDTH;
            } else {
                self.drag = Some(Drag::Resize);
            }
        } else if x < g.labels {
            if y < HEADER {
                self.reference = None;
            } else if let Some(track) = self.tracks.get(((y - HEADER + g.scroll) / ROW) as usize) {
                let index = track.index;
                if x < 23. && track.bit.is_none() {
                    self.toggle_pin(index, cx);
                } else if x < 47. && track.can_expand(&self.trace.signals[index]) {
                    if !self.expanded.remove(&index) {
                        self.expanded.insert(index);
                    }
                    self.rebuild_tracks();
                } else {
                    self.selected = Some(index);
                    cx.emit(WaveEvent::Select(index));
                }
            }
        } else if x > g.width - 10. && g.max_scroll() > 0. && y >= HEADER {
            self.drag = Some(Drag::Scroll(y, g.scroll));
        } else if event.modifiers.shift {
            self.drag = Some(Drag::Pan(x, self.axis.start));
        } else {
            let time = self.axis.at(g.fraction(x));
            if event.modifiers.alt {
                self.reference = (self.reference != Some(time)).then_some(time);
            } else {
                self.drag = Some(Drag::Seek);
                self.seek(time, cx);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let g = self.geometry();
        let (x, y) = g.local(event.position);
        if !event.dragging() {
            self.drag = None;
        }
        let cursor = if matches!(self.drag, Some(Drag::Resize)) || (x - g.labels).abs() < 4. {
            CursorStyle::ResizeLeftRight
        } else if x < g.labels {
            CursorStyle::PointingHand
        } else if matches!(self.drag, Some(Drag::Pan(..))) {
            CursorStyle::ClosedHand
        } else if event.modifiers.shift {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Crosshair
        };
        if cursor != self.cursor {
            self.cursor = cursor;
            cx.notify();
        }
        match self.drag {
            Some(Drag::Seek) => {
                let time = self.axis.at(g.fraction(x));
                if self.time != time {
                    self.seek(time, cx);
                }
                return;
            }
            Some(Drag::Pan(initial_x, start)) => self
                .axis
                .move_to(start - ((x - initial_x) / g.plot_width()) as f64 * self.axis.span),
            Some(Drag::Resize) => self.labels = x.clamp(150., (g.width - 100.).max(150.)),
            Some(Drag::Scroll(initial_y, offset)) => {
                let delta =
                    (y - initial_y) * g.max_scroll() / (g.body_height() - g.thumb_height()).max(1.);
                self.scroll = (offset + delta).clamp(0., g.max_scroll());
            }
            None => return,
        }
        cx.notify();
    }

    fn scroll_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(ROW));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let g = self.geometry();
        if event.modifiers.platform || event.modifiers.control {
            let (x, _) = g.local(event.position);
            self.axis
                .zoom((-dy as f64 / 160.).clamp(-1., 1.).exp(), g.fraction(x));
        } else if event.modifiers.shift || dx.abs() > dy.abs() {
            let pan = if dx.abs() >= dy.abs() { dx } else { dy };
            self.axis
                .move_to(self.axis.start - self.axis.span * (pan / g.plot_width()) as f64);
        } else {
            self.scroll = (g.scroll - dy).clamp(0., g.max_scroll());
        }
        cx.stop_propagation();
        cx.notify();
    }
}

struct Geometry {
    bounds: Bounds<Pixels>,
    width: f32,
    height: f32,
    labels: f32,
    scroll: f32,
    content: f32,
}

impl Geometry {
    fn new(bounds: Bounds<Pixels>, labels: f32, scroll: f32, count: usize) -> Self {
        let width = f32::from(bounds.size.width);
        let height = f32::from(bounds.size.height);
        let mut g = Self {
            bounds,
            width,
            height,
            labels: labels.min((width - 100.).max(0.)),
            scroll,
            content: count as f32 * ROW,
        };
        g.scroll = g.scroll.clamp(0., g.max_scroll());
        g
    }
    fn plot_width(&self) -> f32 {
        (self.width - self.labels).max(1.)
    }
    fn body_height(&self) -> f32 {
        (self.height - HEADER).max(0.)
    }
    fn max_scroll(&self) -> f32 {
        (self.content - self.body_height()).max(0.)
    }
    fn thumb_height(&self) -> f32 {
        (self.body_height().powi(2) / self.content.max(1.))
            .max(21.)
            .min(self.body_height())
    }
    fn fraction(&self, x: f32) -> f64 {
        ((x - self.labels) / self.plot_width()) as f64
    }
    fn local(&self, position: Point<Pixels>) -> (f32, f32) {
        let p = position - self.bounds.origin;
        (p.x.into(), p.y.into())
    }
    fn p(&self, x: f32, y: f32) -> Point<Pixels> {
        self.bounds.origin + point(px(x), px(y))
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(self.p(x, y), size(px(w), px(h)))
    }
}

enum Align {
    Left,
    Center,
    Right,
}

struct Painter<'a> {
    g: Geometry,
    axis: Axis,
    radix: Radix,
    colors: Palette,
    window: &'a mut Window,
    cx: &'a mut App,
}

impl Painter<'_> {
    fn text(&mut self, text: &str, x: f32, y: f32, size: f32, color: Hsla, align: Align) {
        let run = TextRun {
            len: text.len(),
            color,
            font: font("Menlo"),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line =
            self.window
                .text_system()
                .shape_line(text.to_owned().into(), px(size), &[run], None);
        let origin = self.g.p(x, y - 8.)
            - point(
                match align {
                    Align::Left => px(0.),
                    Align::Right => line.width,
                    Align::Center => line.width / 2.,
                },
                px(0.),
            );
        let _ = line.paint(
            origin,
            px(16.),
            gpui::TextAlign::Left,
            None,
            self.window,
            self.cx,
        );
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Hsla) {
        self.window.paint_quad(fill(self.g.rect(x, y, w, h), color));
    }

    fn path(&mut self, builder: PathBuilder, color: Hsla) {
        if let Ok(path) = builder.build() {
            self.window.paint_path(path, color);
        }
    }

    fn x(&self, time: u64) -> f32 {
        self.g.labels + self.g.plot_width() * self.axis.fraction(time) as f32
    }

    fn in_view(&self, time: u64) -> bool {
        (0.0..=1.0).contains(&self.axis.fraction(time))
    }

    fn ruler(&mut self, time: u64, reference: Option<u64>) {
        let p = self.colors;
        let step = self.axis.tick_step(self.g.plot_width());
        let first = (self.axis.start / step as f64).ceil() as u64;
        let last = ((self.axis.start + self.axis.span) / step as f64).floor() as u64;
        let label = format!("{time} ns");
        let width = (6.8 * label.len() as f32 + 14.).max(54.);
        let left = (self.x(time) - width * 0.5)
            .clamp(self.g.labels, (self.g.width - width).max(self.g.labels));
        let mut grid = PathBuilder::stroke(px(0.85));
        for tick in first..=last {
            let ns = tick.saturating_mul(step);
            let x = self.x(ns).round();
            let text = format!("{ns} ns");
            let right = x + 6.4 * text.len() as f32 + 9.;
            if right < self.g.width && (!self.in_view(time) || x > left + width || right < left) {
                self.text(&text, x + 5., HEADER / 2., 10.5, p.sub, Align::Left);
            }
            let mut y = HEADER - 4.;
            while y < self.g.height {
                grid.move_to(self.g.p(x, y));
                grid.line_to(self.g.p(x, y + 3.));
                y += 6.;
            }
        }
        self.path(grid, p.rule);
        let status = match reference {
            Some(anchor) => format!("Δ {} ns  ×", time.abs_diff(anchor)),
            None => "Signal".to_owned(),
        };
        self.text(
            &status,
            12.,
            HEADER / 2.,
            11.,
            if reference.is_some() { p.accent } else { p.sub },
            Align::Left,
        );
        self.text(
            "Value",
            self.g.labels - 12.,
            HEADER / 2.,
            11.,
            p.sub,
            Align::Right,
        );
        self.rect(0., HEADER - 1., self.g.width, 1., p.rule);
        if self.in_view(time) {
            self.window.paint_quad(
                fill(self.g.rect(left, 4., width, 20.), rgb(0xf3a344)).corner_radii(px(4.)),
            );
            self.text(
                &label,
                left + width * 0.5,
                HEADER / 2.,
                11.,
                rgb(0x361c04).into(),
                Align::Center,
            );
        }
    }

    fn marker(&mut self, time: u64, reference: Option<u64>) {
        if let Some(anchor) = reference.filter(|&t| self.in_view(t)) {
            let x = self.x(anchor).min(self.g.width - 1.);
            self.rect(
                x,
                HEADER - 4.,
                1.,
                self.g.body_height() + 4.,
                self.colors.accent,
            );
        }
        if self.in_view(time) {
            let x = self.x(time).min(self.g.width - 1.5);
            self.rect(
                x,
                HEADER - 4.,
                1.5,
                self.g.body_height() + 4.,
                rgb(0xed922f).into(),
            );
        }
    }

    fn draw_track(
        &mut self,
        track: &Track,
        signal: &Signal,
        time: u64,
        center: f32,
        expanded: bool,
        pinned: bool,
    ) {
        let p = self.colors;
        let color = match signal.name.to_ascii_lowercase().as_str() {
            name if crate::sim::clock(name) => p.accent,
            "rst" | "reset" | "rst_n" | "reset_n" | "i_rst" => p.red,
            "en" | "enable" | "i_en" => p.violet,
            _ if signal.width > 1 => p.bus,
            _ => [p.accent, p.violet, p.green, p.amber][track.index % 4],
        };
        let bus = track.bus(signal);
        let inset = if track.bit.is_some() { 32. } else { 19. };
        if track.bit.is_none() {
            // Same outline as the toolbar pin, solid when this track is pinned.
            let mut pin = if pinned {
                PathBuilder::fill()
            } else {
                PathBuilder::stroke(px(1.2))
            };
            pin.move_to(self.g.p(9., center - 6.));
            for (x, y) in [
                (15., -6.),
                (14., -5.),
                (14., -1.),
                (17., 2.),
                (7., 2.),
                (10., -1.),
                (10., -5.),
            ] {
                pin.line_to(self.g.p(x, center + y));
            }
            pin.close();
            let tint = if pinned {
                p.accent
            } else {
                p.faint.opacity(0.68)
            };
            self.path(pin, tint);
            self.rect(11.4, center + 2., 1.2, 4., tint);
        }
        let mut symbol = PathBuilder::stroke(px(1.5));
        let points: &[(f32, f32)] = if !bus {
            &[
                (11., 3.),
                (15., 3.),
                (15., -3.),
                (21., -3.),
                (21., 3.),
                (25., 3.),
            ]
        } else if !track.can_expand(signal) {
            &[
                (11., 0.),
                (14., -3.),
                (22., -3.),
                (25., 0.),
                (22., 3.),
                (14., 3.),
                (11., 0.),
            ]
        } else if expanded {
            &[(12., -2.), (16., 2.), (20., -2.)]
        } else {
            &[(14., -4.), (18., 0.), (14., 4.)]
        };
        for (i, &(x, y)) in points.iter().enumerate() {
            let point = self.g.p(inset + x, center + y);
            if i == 0 {
                symbol.move_to(point)
            } else {
                symbol.line_to(point)
            }
        }
        self.path(symbol, if bus { p.sub } else { color });
        let value = self.radix.format(track.value(signal.value_at(time)));
        let budget = ((self.g.labels - inset - 54.) / 7.25).max(6.) as usize;
        let value = elide(
            &value,
            budget.saturating_sub(track.label.len().min(budget / 2)),
            false,
        );
        let name = elide(
            &track.label,
            budget.saturating_sub(value.chars().count()),
            true,
        );
        self.text(&name, 32. + inset, center, 12., p.ink, Align::Left);
        self.text(
            &value,
            self.g.labels - 12.,
            center,
            12.,
            color,
            Align::Right,
        );
        if signal.changes.is_empty() {
            return;
        }
        let segments = segments(signal, track, self.axis, self.g.plot_width());
        let high = center - AMPLITUDE;
        let low = center + AMPLITUDE;
        let mut stroke = PathBuilder::stroke(px(if bus { 1.35 } else { 1.65 }));
        let mut shade = PathBuilder::fill();
        let mut has_shade = false;
        let mut has_stroke = false;
        let mut labels = vec![];
        for segment in segments {
            let x0 = self.g.labels + segment.from;
            let x1 = self.g.labels + segment.to;
            let width = x1 - x0;
            if segment.dense {
                self.rect(
                    x0,
                    high,
                    width.max(0.5),
                    2. * AMPLITUDE,
                    color.opacity(0.48),
                );
                has_stroke = false;
            } else if bus {
                let d = 4.0_f32.min(width * 0.35);
                for builder in [&mut stroke, &mut shade] {
                    builder.move_to(self.g.p(x0, center));
                    builder.line_to(self.g.p(x0 + d, high));
                    builder.line_to(self.g.p(x1 - d, high));
                    builder.line_to(self.g.p(x1, center));
                    builder.line_to(self.g.p(x1 - d, low));
                    builder.line_to(self.g.p(x0 + d, low));
                    builder.close();
                }
                has_shade = true;
                if width > 15.
                    && (segment.bits.len() <= MAX_DECIMAL
                        || width > segment.bits.len() as f32 * 1.75)
                {
                    let label = self.radix.format(segment.bits);
                    if width > label.len() as f32 * 7. + 8. {
                        labels.push((label, x0 + width * 0.5));
                    }
                }
            } else {
                let y = match segment.bits {
                    "1" => high,
                    "0" => low,
                    _ => center,
                };
                if has_stroke {
                    stroke.line_to(self.g.p(x0, y))
                } else {
                    stroke.move_to(self.g.p(x0, y))
                }
                stroke.line_to(self.g.p(x1, y));
                has_stroke = true;
                if y == center && width > 24. {
                    labels.push((segment.bits.to_ascii_uppercase(), x0 + width * 0.5));
                }
            }
        }
        if has_shade {
            self.path(shade, color.opacity(0.08));
        }
        self.path(stroke, color);
        for (label, x) in labels {
            if !bus {
                self.rect(x - 6., center - 7., 12., 14., p.bg);
            }
            self.text(&label, x, center, 11.5, color, Align::Center);
        }
    }
}

fn elide(s: &str, limit: usize, keep_end: bool) -> String {
    let n = s.chars().count();
    if n <= limit {
        return s.to_owned();
    }
    if keep_end {
        format!("…{}", s.chars().skip(n + 1 - limit).collect::<String>())
    } else {
        let half = limit.saturating_sub(1) / 2;
        format!(
            "{}…{}",
            s.chars().take(half).collect::<String>(),
            s.chars().skip(n - half).collect::<String>()
        )
    }
}

struct Segment<'a> {
    from: f32,
    to: f32,
    bits: &'a str,
    dense: bool,
}

/// Binary search skips empty time ranges. When transitions are denser than
/// pixels, jump to the next pixel boundary and mark the region as unresolved.
fn segments<'a>(signal: &'a Signal, track: &Track, axis: Axis, width: f32) -> Vec<Segment<'a>> {
    let changes = &signal.changes;
    let mut next = changes.partition_point(|c| c.0 as f64 <= axis.start);
    let mut from = 0.;
    let mut result: Vec<Segment<'a>> = vec![];
    while from < width {
        let bits = if next == 0 {
            "X"
        } else {
            track.value(&changes[next - 1].1)
        };
        let mut to = changes
            .get(next)
            .map(|c| (width * axis.fraction(c.0) as f32).min(width))
            .unwrap_or(width);
        let dense = to - from < 1. && next < changes.len() && to < width;
        if dense {
            to = (from + 1.).min(width);
            let until = axis.start + axis.span * (to / width) as f64;
            next += changes[next..]
                .partition_point(|c| c.0 as f64 <= until)
                .max(1);
        } else {
            next += 1;
        }
        if let Some(last) = result.last_mut()
            && last.dense == dense
            && (dense || last.bits == bits)
        {
            last.to = to;
        } else {
            result.push(Segment {
                from,
                to,
                bits,
                dense,
            });
        }
        from = to;
    }
    result
}

impl Render for Waves {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = theme(cx);
        let trace = self.trace.clone();
        let tracks = self.tracks.clone();
        let pins = self.pins.clone();
        let filtered = !self.filter.is_empty();
        let (axis, radix, labels, scroll) = (self.axis, self.radix, self.labels, self.scroll);
        let (time, reference, selected) = (self.time, self.reference, self.selected);
        let rect = self.bounds.clone();
        let diagram = canvas(
            move |bounds, _, _| rect.set(bounds),
            move |bounds, _, window, cx| {
                let g = Geometry::new(bounds, labels, scroll, tracks.len());
                if g.width < 140. || g.height < HEADER {
                    return;
                }
                if tracks.is_empty() {
                    let prompt = if trace.signals.is_empty() {
                        "Run a simulation to display waveforms"
                    } else if filtered {
                        "No matching waveforms"
                    } else {
                        "Add signals from Inspect"
                    };
                    let mut paint = Painter {
                        g,
                        axis,
                        radix,
                        colors,
                        window,
                        cx,
                    };
                    paint.text(
                        prompt,
                        paint.g.width / 2.,
                        paint.g.height / 2.,
                        12.,
                        colors.sub,
                        Align::Center,
                    );
                    return;
                }
                let body = ContentMask {
                    bounds: g.rect(0., HEADER, g.width, g.body_height()),
                };
                let first = (g.scroll / ROW).floor() as usize;
                let end = (((g.scroll + g.body_height()) / ROW).ceil() as usize).min(tracks.len());
                let row_top = move |i: usize| HEADER + i as f32 * ROW - g.scroll;
                for i in first..end {
                    if selected == Some(tracks[i].index) && tracks[i].bit.is_none() {
                        let y = row_top(i).max(HEADER);
                        window.paint_quad(fill(
                            g.rect(0., y, g.width, row_top(i) + ROW - y),
                            colors.select,
                        ));
                    }
                }
                let mut paint = Painter {
                    g,
                    axis,
                    radix,
                    colors,
                    window,
                    cx,
                };
                paint.ruler(time, reference);
                let g = paint.g;
                window.with_content_mask(Some(body), |window| {
                    let mut paint = Painter {
                        g,
                        axis,
                        radix,
                        colors,
                        window,
                        cx,
                    };
                    for i in first..end {
                        let track = &tracks[i];
                        let y = row_top(i);
                        paint.draw_track(
                            track,
                            &trace.signals[track.index],
                            time,
                            y + ROW * 0.5,
                            tracks
                                .get(i + 1)
                                .is_some_and(|next| next.index == track.index),
                            pins.contains(&track.index),
                        );
                        paint.rect(
                            0.,
                            y + ROW - 1.,
                            paint.g.width,
                            1.,
                            colors.rule.opacity(0.6),
                        );
                    }
                    paint.marker(time, reference);
                    let g = &paint.g;
                    if g.max_scroll() > 0. {
                        let thumb = g.thumb_height();
                        let y = HEADER + (g.body_height() - thumb) * g.scroll / g.max_scroll();
                        paint.window.paint_quad(
                            fill(
                                g.rect(g.width - 7., y, 5., thumb),
                                colors.faint.opacity(0.55),
                            )
                            .corner_radii(px(2.5)),
                        );
                    }
                });
                let left = labels.min((f32::from(bounds.size.width) - 100.).max(0.));
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(px(left - 1.), px(0.)),
                        size(px(1.), bounds.size.height),
                    ),
                    colors.rule,
                ));
            },
        )
        .size_full();
        div()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(colors.bg)
            .cursor(self.cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.drag = None),
            )
            .on_scroll(cx.listener(Self::scroll_wheel))
            .child(diagram)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radix_preserves_width_and_unknown_states() {
        assert_eq!(Radix::Hex.format("00010101"), "15");
        assert_eq!(Radix::Hex.format("10000"), "10");
        assert_eq!(Radix::Hex.format("00001000"), "08");
        assert_eq!(Radix::Hex.format("zzzz00x1"), "ZX");
        assert_eq!(Radix::Unsigned.format("10x1"), "X");
        assert_eq!(Radix::Binary.format("10xz"), "10XZ");
        assert_eq!(Radix::Unsigned.format("0000"), "0");
        assert_eq!(Radix::Signed.format("11111111"), "-1");
        assert_eq!(Radix::Signed.format("10000000"), "-128");
        assert_eq!(Radix::Signed.format("01111111"), "127");
        assert_eq!(
            Radix::Unsigned.format(&"1".repeat(128)),
            u128::MAX.to_string()
        );
        assert_eq!(Radix::Signed.format(&"1".repeat(129)), "-1");
        assert!(Radix::Signed.format(&"1".repeat(4096)).starts_with("0x"));
    }

    #[test]
    fn zoom_holds_cursor_and_never_leaves_the_trace() {
        let mut axis = Axis::full(200);
        let cursor = axis.fraction(95);
        axis.zoom(0.5, cursor);
        assert_eq!(axis.at(cursor), 95);
        assert_eq!(axis.span, 100.);
        axis.center_on(200);
        assert_eq!(axis.at(1.), 200);
        axis.move_to(-300.);
        assert_eq!(axis.at(0.), 0);
        axis.zoom(40., cursor);
        assert_eq!(axis.start, 0.);
        assert_eq!(axis.span, 200.);
        axis.zoom(0.00001, 0.);
        assert_eq!(axis.span, 1.);
        assert_eq!(axis.tick_step(800.), 1);
        assert_eq!(Axis::full(0).at(1.), 0);
    }

    #[test]
    fn expanded_bits_merge_unchanged_intervals_and_scrub_past_left_edge() {
        let signal = Signal {
            name: "q".into(),
            path: "dut.q".into(),
            width: 2,
            changes: vec![
                (0, "00".into()),
                (5, "01".into()),
                (15, "10".into()),
                (25, "11".into()),
            ],
        };
        let mut track = Track {
            index: 0,
            bit: Some(1),
            label: "q[1]".into(),
        };
        let mut axis = Axis::full(30);
        axis.zoom(0.5, 0.5);
        let s = segments(&signal, &track, axis, 60.);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].from, s[0].to, s[0].bits), (0., 30., "0"));
        assert_eq!((s[1].from, s[1].to, s[1].bits), (30., 60., "1"));
        let s = segments(&signal, &track, Axis::full(30), 60.);
        assert_eq!(s.len(), 2);
        track.bit = Some(0);
        let s = segments(&signal, &track, Axis::full(30), 60.);
        assert_eq!(s.len(), 4);
        assert_eq!(s[1].bits, "1");
    }

    #[test]
    fn dense_transitions_are_bounded_by_pixel_width() {
        let signal = Signal {
            name: "clk".into(),
            path: "dut.clk".into(),
            width: 1,
            changes: (0..50_000).map(|t| (t, (t % 2).to_string())).collect(),
        };
        let track = Track {
            index: 0,
            bit: None,
            label: "clk".into(),
        };
        let s = segments(&signal, &track, Axis::full(50_000), 700.);
        assert!(s.len() <= 700);
        assert!(s[0].dense);
        assert_eq!(s.last().unwrap().to, 700.);
    }

    #[test]
    fn scroll_clamps_on_resize_and_expansion() {
        let bounds = Bounds::new(point(px(100.), px(500.)), size(px(1000.), px(168.)));
        let g = Geometry::new(bounds, 200., f32::MAX, 12);
        assert_eq!(g.scroll, 8. * ROW);
        assert_eq!(g.local(point(px(400.), px(550.))), (300., 50.));
        let g = Geometry::new(bounds, 200., g.scroll, 4);
        assert_eq!(g.scroll, 0.);
        assert_eq!(g.fraction(600.), 0.5);
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;

    fn trace(names: &[&str]) -> Arc<Trace> {
        let signals = names
            .iter()
            .map(|name| Signal {
                name: name.rsplit('.').next().unwrap().to_string(),
                path: format!("top.{name}"),
                width: 8,
                changes: vec![],
            })
            .collect();
        Arc::new(Trace {
            top: "top".into(),
            signals,
            ..Default::default()
        })
    }

    #[test]
    fn filter_uses_full_path_and_intersects_pins_without_removing_tracks() {
        let mut w = Waves::new();
        w.replace_trace(trace(&["clk", "U1.data", "U2.READ", "u3.result"]));
        w.pins = HashSet::from([1, 2]);
        w.pins_only = true;
        w.filter = "u2.re".into();
        w.rebuild_tracks();
        assert_eq!(w.tracks.len(), 1);
        assert_eq!(w.tracks[0].index, 2);
        assert_eq!(w.visible.len(), 4);
        w.filter.clear();
        w.rebuild_tracks();
        assert_eq!(w.tracks.len(), 2);
        w.pins_only = false;
        w.rebuild_tracks();
        assert_eq!(w.tracks.len(), 4);
    }

    #[test]
    fn rebuild_reassigns_pins_by_path_and_recovers_from_removed_signals() {
        let mut w = Waves::new();
        w.replace_trace(trace(&["clk", "count", "flag"]));
        w.pins = HashSet::from([1, 2]);
        w.pins_only = true;
        w.replace_trace(trace(&["count", "clk"]));
        assert_eq!(w.tracks.len(), 1);
        assert_eq!(w.tracks[0].index, 0);
        assert_eq!(w.pins, HashSet::from([0]));
        w.replace_trace(trace(&["clk"]));
        assert!(!w.pins_only);
        assert!(w.pins.is_empty());
        assert_eq!(w.tracks.len(), 1);
    }
}
