//! Wiring editor, live screens, switches, USB keyboard and register inspector.
use super::*;
use crate::ui::{
    BASE, BG, EDGE, GREEN, MONO, MUTED, ORANGE, RED, TEXT, col, command, glyph, row, tip, tool,
};
use serde_json::{Value, json};
use std::cell::Cell;
#[cfg(target_family = "wasm")]
use {
    anyhow::Result,
    gpui::{Bounds, Keystroke},
    std::rc::Rc,
};

const RAIL: u32 = 0x141820;
const FIELD: u32 = 0x10131a;
const HOVER: u32 = 0x242c3b;
const SELECTED: u32 = 0x2b3342;
const BLUE: u32 = 0x9abeef;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Overview,
    Component(&'static str, usize),
    Examples,
}

#[derive(Default)]
pub(super) struct HardwareUi {
    page: Page,
    // Use the address so changing the board order keeps the same selection.
    live: Option<u64>,
    // Index and byte offset in an immutable snapshot, including private VRAM.
    pub(super) live_bank: Option<(usize, usize)>,
}

fn caption(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .whitespace_nowrap()
        .child(text.into())
}

fn mono(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .font_family(MONO)
        .text_size(px(12.))
        .whitespace_nowrap()
        .text_color(rgb(color))
        .child(text.into())
}

fn chip(text: impl Into<SharedString>, color: u32) -> Div {
    row()
        .flex_none()
        .justify_center()
        .rounded(px(3.))
        .h(px(20.))
        .px_1()
        .text_size(px(11.))
        .whitespace_nowrap()
        .bg(rgba((color << 8) | 0x19))
        .text_color(rgb(color))
        .child(text.into())
}

fn mark(name: &str) -> (&'static str, u32) {
    match name.to_ascii_lowercase().as_str() {
        "keyboard" => ("keyboard", BLUE),
        "display" | "text720" => ("device-desktop", GREEN),
        "gpio" => ("circuit-board", ORANGE),
        "timer" | "counter" => ("watch", 0xceafff),
        "speaker" => ("unmute", 0xf0bd73),
        "rtc" => ("history", BLUE),
        _ => ("plug", BLUE),
    }
}

fn name(item: &Value) -> String {
    item["label"]
        .as_str()
        .filter(|v| !v.is_empty())
        .or_else(|| item["name"].as_str())
        .or_else(|| item["source"].as_str().and_then(|p| p.rsplit('/').next()))
        .unwrap_or("Device")
        .to_owned()
}

fn address(item: &Value) -> String {
    item["base"]
        .as_u64()
        .map(|n| format!("0x{n:05X}"))
        .unwrap_or_else(|| "Private".into())
}

fn bytes(item: &Value) -> String {
    let n = item["bytes"].as_u64().unwrap_or(0);
    if n >= 1024 && n % 1024 == 0 {
        format!("{} KiB", n / 1024)
    } else {
        format!("{n} B")
    }
}

fn choice(
    id: impl Into<SharedString>,
    icon: (&str, u32),
    label: String,
    selected: bool,
    compact: bool,
    cx: &mut Cx,
    f: impl Fn(&mut Ide) + 'static,
) -> Stateful<Div> {
    row()
        .id(id.into())
        .w_full()
        .h(px(27.))
        .when(compact, |b| {
            b.w(px((label.chars().count() as f32 * 7.5 + 45.).min(170.)))
                .h(px(36.))
        })
        .flex_none()
        .px_2()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.))
        .text_color(rgb(if selected { TEXT } else { 0xc1ccdc }))
        .when(selected, |b| b.bg(rgb(SELECTED)))
        .when(!selected, |b| b.hover(|v| v.bg(rgb(HOVER))))
        .when(label.len() > 11, |b| b.tooltip(tip(label.clone())))
        .on_click(cx.listener(move |s, _, _, cx| {
            f(s);
            cx.notify();
        }))
        .child(glyph(icon.0, 15., icon.1))
        .child(div().flex_1().min_w_0().truncate().child(label))
}

fn rail(id: &'static str, width: f32) -> Stateful<Div> {
    if width == 0. {
        return row()
            .id(id)
            .min_w_0()
            .w_full()
            .flex_none()
            .h(px(40.))
            .px_1()
            .gap_1()
            .bg(rgb(RAIL))
            .overflow_x_scroll();
    }
    col()
        .id(id)
        .flex_none()
        .w(px(width))
        .h_full()
        .min_h_0()
        .py_1()
        .px_1()
        .bg(rgb(RAIL))
        .border_r_1()
        .border_color(rgb(EDGE))
        .overflow_y_scroll()
}

fn section(text: impl Into<SharedString>) -> Div {
    row().flex_none().px_2().h(px(27.)).child(caption(text))
}

fn group() -> Div {
    col()
        .w_full()
        .flex_none()
        .bg(rgb(BASE))
        .border_1()
        .border_color(rgb(EDGE))
        .rounded(px(4.))
}

fn settings_row() -> Div {
    row().w_full().gap_2().flex_wrap().flex_none()
}

fn detail(id: impl Into<SharedString>) -> Stateful<Div> {
    col()
        .id(id.into())
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_y_scroll()
        .px_3()
        .py_2()
        .gap_2()
}

fn panel(controls: Stateful<Div>) -> Div {
    col()
        .size_full()
        .min_h_0()
        .min_w_0()
        .when(!cfg!(target_family = "wasm"), |p| {
            p.min_w(px(368.)).bg(rgb(BG))
        })
        .text_color(rgb(TEXT))
        .text_size(px(12.))
        .child(controls)
}

fn toolbar(compact: bool) -> Stateful<Div> {
    row()
        .id("hardware-tools")
        .overflow_x_scroll()
        .min_w_0()
        .w_full()
        .flex_none()
        .h(px(if compact { 42. } else { 37. }))
        .px_2()
        .gap_1()
        .bg(rgb(BASE))
        .border_b_1()
        .border_color(rgb(EDGE))
}

fn message(icon: &str, text: impl Into<SharedString>, color: u32) -> Div {
    row()
        .flex_none()
        .gap_2()
        .p_2()
        .text_color(rgb(color))
        .child(glyph(icon, 16., color))
        .child(div().flex_1().min_w_0().child(text.into()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Field {
    section: &'static str,
    index: usize,
    key: &'static str,
}

impl Field {
    pub fn title(self) -> &'static str {
        match self.key {
            "hz" => "Board clock · Hz",
            "bank_offset" => "Memory bank offset · hex or decimal bytes",
            "base" => "Base address · hex or decimal bytes",
            "bytes" => "Size · bytes, multiple of four",
            "irq" => "Interrupt · 0 to 255, blank for polling",
            "settings" => "Instance settings · JSON object of integer values",
            "ports" => "Wiring · JSON object mapping port names to memory bank names",
            "shared_address" => "Shared RAM address · below the I/O window",
            "device_address" => "I/O address · leave blank for private memory",
            "policy" => "Arbitration · priority or round-robin",
            "latency" => "Latency · cycles",
            "lanes" => "Parallel lanes · 1 or 2",
            "interval" => "Issue interval · cycles",
            "name" => "Bank name",
            "label" => "Peripheral label",
            _ => "Configure hardware",
        }
    }

    fn control(self, v: &Value, cx: &mut Cx) -> Div {
        let key = self.key;
        let title = match key {
            "hz" => "Clock rate (Hz)",
            "base" if self.section == "board" => "I/O start",
            "base" => "Base address",
            "label" => "Label",
            "bytes" => "Size (bytes)",
            "irq" => "Interrupt",
            "settings" => "Parameters",
            "ports" => "Port wiring",
            "name" => "Bank name",
            "latency" => "Latency (cycles)",
            "lanes" => "Parallel lanes",
            "interval" => "Interval (cycles)",
            "policy" => "Arbitration",
            "system" => "Use CPU RAM",
            _ => key,
        };
        let value = match &v[key] {
            Value::Null if matches!(key, "ports" | "settings") => "{}".to_owned(),
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Number(n) if key == "base" => format!("0x{:05X}", n.as_u64().unwrap_or(0)),
            other => other.to_string(),
        };
        let column = col()
            .gap_1()
            .flex_1()
            .min_w(px(126.))
            .child(div().text_color(rgb(MUTED)).child(title));
        let options = match key {
            "lanes" => Some([("1", "1"), ("2", "2")]),
            "policy" => Some([("round-robin", "Round robin"), ("priority", "Priority")]),
            "system" => Some([("false", "No"), ("true", "Yes")]),
            _ => None,
        };
        if let Some(options) = options {
            let mut selector = row()
                .w_full()
                .h(px(if cfg!(target_family = "wasm") {
                    35.
                } else {
                    28.
                }))
                .p(px(2.))
                .gap(px(2.))
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(0x343d4c))
                .bg(rgb(FIELD));
            for (option, label) in options {
                let selected = value == option;
                selector = selector.child(
                    row()
                        .id(format!(
                            "field-{}-{}-{key}-{option}",
                            self.section, self.index
                        ))
                        .flex_1()
                        .h_full()
                        .rounded(px(3.))
                        .justify_center()
                        .whitespace_nowrap()
                        .child(label)
                        .when(selected, |b| b.bg(rgb(SELECTED)).text_color(rgb(TEXT)))
                        .when(!selected, |b| {
                            b.text_color(rgb(MUTED))
                                .cursor_pointer()
                                .hover(|b| b.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if self.key == "system" {
                                        let key = if option == "true" {
                                            "shared_address"
                                        } else {
                                            "device_address"
                                        };
                                        s.ask(Prompt::Board(Field { key, ..self }), "", w, cx);
                                    } else if let Err(e) = s.edit_board(self, option, w, cx) {
                                        s.error(e.to_string());
                                    }
                                    cx.notify();
                                }))
                        }),
                );
            }
            return column.child(selector);
        }
        let label = match key {
            "irq" if value == "256" => "Polling".to_owned(),
            "base" if value.is_empty() => "Private".to_owned(),
            _ if value.is_empty() || value == "{}" => "None".to_owned(),
            "settings" | "ports" => v[key]
                .as_object()
                .map(|map| {
                    map.iter()
                        .map(|(k, v)| {
                            format!(
                                "{k} = {}",
                                v.as_str()
                                    .map(str::to_owned)
                                    .unwrap_or_else(|| v.to_string())
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| value.clone()),
            _ => value.clone(),
        };
        let edit = if self.section == "banks" && key == "base" {
            Field {
                key: if v["system"] == true {
                    "shared_address"
                } else {
                    "device_address"
                },
                ..self
            }
        } else {
            self
        };
        let control = row()
            .id(format!("field-{}-{}-{key}", self.section, self.index))
            .w_full()
            .h(px(if cfg!(target_family = "wasm") {
                35.
            } else {
                28.
            }))
            .px_2()
            .gap_1()
            .rounded(px(4.))
            .bg(rgb(FIELD))
            .cursor_pointer()
            .border_1()
            .border_color(rgb(0x343d4c))
            .hover(|b| b.border_color(rgb(0x707e97)).bg(rgb(RAIL)))
            .tooltip(tip(format!("{} · {label}", edit.title())))
            .child(
                mono(label, if key == "base" { BLUE } else { TEXT })
                    .min_w_0()
                    .flex_1()
                    .truncate(),
            )
            .child(glyph("edit", 12., MUTED))
            .on_click(cx.listener(move |s, _, w, cx| s.ask(Prompt::Board(edit), &value, w, cx)));
        column.child(control)
    }
}

fn field_value(field: Field, text: &str) -> Result<Value> {
    Ok(match field.key {
        "settings" | "ports" => {
            let value: Value = serde_json::from_str(if text.is_empty() { "{}" } else { text })?;
            ensure!(value.is_object(), "Expected a JSON object");
            value
        }
        "name" | "label" | "policy" => json!(text),
        "irq" if text.is_empty() => json!(256),
        "base" if field.section == "banks" && text.is_empty() => Value::Null,
        _ => json!(
            if let Some(n) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                u32::from_str_radix(n, 16)?
            } else {
                text.parse::<u32>()?
            }
        ),
    })
}

fn show(panel: Panel) -> Action {
    #[cfg(target_family = "wasm")]
    {
        Action::Show(panel)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        Action::Panel(panel)
    }
}

impl Ide {
    fn hardware_width(&self, w: &Window) -> f32 {
        #[cfg(target_family = "wasm")]
        {
            if self.panel_expanded {
                f32::from(w.viewport_size().width)
            } else {
                self.center_width(w)
            }
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.center_width(w).max(368.)
        }
    }

    fn board_data(&self) -> Option<&Value> {
        #[cfg(target_family = "wasm")]
        {
            self.live_hardware
                .is_object()
                .then_some(&self.live_hardware)
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.frame.as_ref().map(|f| &f.hardware)
        }
    }

    fn device_input(&self, index: usize, value: u32) {
        #[cfg(target_family = "wasm")]
        host("board-input", &json!([index, value]).to_string());
        #[cfg(not(target_family = "wasm"))]
        self.engine.send(Command::Input(index, value));
    }

    pub(crate) fn reveal_added_device(&mut self, template: &str) {
        self.hardware_ui = HardwareUi::default();
        let section = match template {
            "" | "Empty" | "Starter" => return,
            "Memory" => "banks",
            _ => "nodes",
        };
        if let Ok(Some(board)) = hardware::board(&self.project.files)
            && let Some(items) = board[section].as_array()
            && let Some(index) = items.len().checked_sub(1)
        {
            self.hardware_ui.page = Page::Component(section, index);
        }
    }

    pub(crate) fn edit_board(
        &mut self,
        field: Field,
        text: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        if field.key == "bank_offset" {
            let offset = field_value(field, text)?.as_u64().unwrap_or_default();
            let len = self
                .board_data()
                .and_then(|d| d["banks"][field.index]["bytes"].as_u64());
            ensure!(
                len.is_some_and(|n| offset < n),
                "Offset outside memory bank"
            );
            self.hardware_ui.live_bank = Some((field.index, offset as usize));
            return Ok(());
        }
        let mut board = hardware::board(&self.project.files)
            .map_err(anyhow::Error::msg)?
            .ok_or_else(|| anyhow!("Open or create a board first"))?;
        let Field {
            section,
            index,
            key,
        } = field;
        let item = if section == "board" {
            &mut board
        } else {
            board
                .get_mut(section)
                .and_then(|items| items.get_mut(index))
                .ok_or_else(|| anyhow!("Board changed"))?
        };
        ensure!(item.is_object(), "Invalid board item");
        let previous = item[key].clone();
        if key == "detach" {
            board[section].as_array_mut().unwrap().remove(index);
        } else if section == "banks" && matches!(key, "shared_address" | "device_address") {
            // Shared windows must lie below the I/O region. Device windows must
            // lie inside it, so a change of mapping and address is atomic.
            let shared = key == "shared_address";
            ensure!(!shared || !text.is_empty(), "Enter an address in CPU RAM");
            item["system"] = json!(shared);
            item["base"] = field_value(
                Field {
                    key: "base",
                    ..field
                },
                text,
            )?;
        } else {
            item[key] = field_value(field, text)?;
            if section == "banks" && key == "name" {
                if let Some(nodes) = board["nodes"].as_array_mut() {
                    for n in nodes {
                        if let Some(ports) = n["ports"].as_object_mut() {
                            for bank in ports.values_mut() {
                                if *bank == previous {
                                    *bank = json!(text);
                                }
                            }
                        }
                    }
                }
            }
        }
        let toml = hardware::configure(&self.project.files, board).map_err(anyhow::Error::msg)?;
        #[cfg(target_family = "wasm")]
        self.apply_hardware(Files::from([("board.toml".into(), toml)]), w, cx)?;
        #[cfg(not(target_family = "wasm"))]
        {
            self.put("board.toml".into(), toml, w, cx);
            self.modified(w, cx);
        }
        self.panel = Panel::Board;
        Ok(())
    }

    #[cfg(not(target_family = "wasm"))]
    fn load_demo(&mut self, kind: &'static str, w: &mut Window, cx: &mut Cx) {
        let answer=w.prompt(PromptLevel::Warning,"Replace the current board configuration?",
            Some("This updates board.toml and creates new files for the demo. Existing source files stay in the workspace."),&["Cancel","Load demo"],cx);
        cx.spawn_in(w, async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, cx| {
                        let mut available = Files::new();
                        for path in s.project.files.keys().filter(|p| p.ends_with(".ts")) {
                            available.insert(path.clone(), String::new());
                        }
                        let (source, ext) = match kind {
                            "Text720" => (
                                include_str!(concat!(env!("OUT_DIR"), "/text720.mbr")),
                                "mbr",
                            ),
                            "Counter" => (
                                include_str!(concat!(env!("OUT_DIR"), "/counter.mbr")),
                                "mbr",
                            ),
                            _ => (
                                include_str!(concat!(env!("OUT_DIR"), "/keyboard.asm")),
                                "asm",
                            ),
                        };
                        let Ok(changes) = hardware::add(&available, kind) else {
                            s.error("Could not load demo");
                            cx.notify();
                            return;
                        };
                        for (p, t) in changes {
                            s.put(p, t, w, cx);
                        }
                        let path = (1..)
                            .map(|i| format!("demo-{i}.{ext}"))
                            .find(|p| !s.project.files.keys().any(|k| k.eq_ignore_ascii_case(p)))
                            .unwrap();
                        if ext == "mbr" {
                            s.project.entry = path.clone();
                        }
                        s.put(path.clone(), source.into(), w, cx);
                        s.open(&path, None, w, cx);
                        s.modified(w, cx);
                        s.hardware_ui = HardwareUi::default();
                        s.panel = Panel::Devices;
                        s.status = "Demo loaded. Run with F5.".into();
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn board(&self, w: &Window, cx: &mut Cx) -> Div {
        let width = self.hardware_width(w);
        let compact = width < 530. && cfg!(target_family = "wasm");
        let file = if self.project.files.contains_key("board.toml") {
            "board.toml"
        } else {
            "board.json"
        };
        let attached = self.project.files.contains_key(file);
        let mut controls = toolbar(compact)
            .child(
                command("add-device", "add", "Add device", cx, |s, w, cx| {
                    s.act(Action::Ask(Prompt::Device), w, cx)
                })
                .bg(rgb(0x422d26))
                .when(compact, |b| b.h(px(36.)))
                .border_color(rgb(0x704836))
                .text_color(rgb(0xffb99b)),
            )
            .child(div().flex_1());
        if attached {
            controls = controls
                .when(width > 540., |b| {
                    b.child(command(
                        "open-board",
                        "file-code",
                        file,
                        cx,
                        move |s, w, cx| s.act(Action::Open(file.into()), w, cx),
                    ))
                })
                .when(width <= 540., |b| {
                    b.child(tool(
                        "open-board",
                        "file-code",
                        "Edit board source",
                        cx,
                        move |s, w, cx| s.act(Action::Open(file.into()), w, cx),
                    ))
                })
                .child(tool(
                    "check-board",
                    "checklist",
                    "Validate layout and TypeScript",
                    cx,
                    |s, _, cx| {
                        match hardware::validate(&s.project.files) {
                            #[cfg(target_family = "wasm")]
                            Ok(()) => s.status = "Checking board layout and TypeScript…".into(),
                            #[cfg(not(target_family = "wasm"))]
                            Ok(()) => s.log("Board layout and TypeScript syntax checked"),
                            Err(e) => s.error(e),
                        }
                        cx.notify();
                    },
                ));
        } else {
            controls = controls.child(command(
                "empty-board",
                "new-file",
                "Empty board",
                cx,
                |s, w, cx| s.act(Action::Device("Empty".into()), w, cx),
            ));
        }
        controls = controls
            .child(tool(
                "open-sdk",
                "book",
                "Open peripheral SDK",
                cx,
                |s, w, cx| s.act(Action::Open(SDK.into()), w, cx),
            ))
            .child(tool(
                "live-devices",
                "device-desktop",
                "Open live devices",
                cx,
                |s, w, cx| s.act(show(Panel::Devices), w, cx),
            ));
        let root = panel(controls);
        let board = match hardware::board(&self.project.files) {
            Ok(Some(v)) => v,
            Ok(None) => {
                return root.child(
                    detail("blank-board")
                        .child(message(
                            "circuit-board",
                            "No board attached. Add a device or try an example.",
                            MUTED,
                        ))
                        .child(self.examples(cx)),
                );
            }
            Err(e) => return root.child(detail("bad-board").child(message("warning", e, RED))),
        };
        let nodes = board["nodes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let banks = board["banks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let page = match self.hardware_ui.page {
            Page::Component(section, i) if board[section].get(i).is_none() => Page::Overview,
            page => page,
        };
        let mut nav = rail(
            "board-rail",
            if compact {
                0.
            } else if width < 610. {
                124.
            } else {
                162.
            },
        )
        .child(choice(
            "overview",
            ("circuit-board", ORANGE),
            "Overview".into(),
            page == Page::Overview,
            compact,
            cx,
            |s| s.hardware_ui.page = Page::Overview,
        ))
        .child(choice(
            "examples",
            ("beaker", MUTED),
            "Examples".into(),
            page == Page::Examples,
            compact,
            cx,
            |s| s.hardware_ui.page = Page::Examples,
        ));
        for (key, label, items) in [("nodes", "DEVICES", nodes), ("banks", "MEMORY", banks)] {
            if items.is_empty() {
                continue;
            }
            if !compact {
                nav = nav.child(section(format!("{label}   {}", items.len())));
            }
            for (idx, item) in items.iter().enumerate() {
                let next = Page::Component(key, idx);
                let label = name(item);
                let icon = if key == "banks" {
                    ("database", BLUE)
                } else {
                    mark(&label)
                };
                nav = nav.child(choice(
                    format!("board-nav-{key}-{idx}"),
                    icon,
                    label,
                    page == next,
                    compact,
                    cx,
                    move |s| s.hardware_ui.page = next,
                ));
            }
        }
        let mut body = (if compact { col() } else { row().items_start() })
            .w_full()
            .flex_1()
            .min_h_0()
            .child(nav);
        body = match page {
            Page::Examples => body.child(detail("board-examples").child(self.examples(cx))),
            Page::Overview => {
                let mut pane = detail("board-overview");
                let field = |key| Field {
                    section: "board",
                    index: 0,
                    key,
                };
                pane = pane.child(
                    settings_row()
                        .child(field("hz").control(&board, cx))
                        .child(field("base").control(&board, cx)),
                );
                if board["parts"].as_array().is_some_and(|p| !p.is_empty()) {
                    pane = pane.child(command(
                        "convert-board",
                        "replace-all",
                        if compact {
                            "Convert legacy devices"
                        } else {
                            "Convert legacy devices to TypeScript"
                        },
                        cx,
                        |s, w, cx| s.act(Action::Device(String::new()), w, cx),
                    ));
                }
                if nodes.is_empty() && banks.is_empty() {
                    pane = pane.child(message(
                        "plug",
                        "No I/O mapped yet. Add your first device above.",
                        MUTED,
                    ));
                } else {
                    let mut table = group().child(
                        row()
                            .gap_2()
                            .px_2()
                            .h(px(26.))
                            .bg(rgb(0x202632))
                            .flex_none()
                            .child(caption("MEMORY MAP").flex_1())
                            .when(width > 760., |b| b.child(caption("SOURCE").w(px(142.))))
                            .child(caption("ADDRESS").w(px(78.)))
                            .when(width > 560., |r| r.child(caption("SIZE").w(px(73.))))
                            .when(width > 630., |r| r.child(caption("IRQ").w(px(57.))))
                            .child(div().w(px(14.))),
                    );
                    let mut rows = nodes
                        .iter()
                        .enumerate()
                        .map(|(i, n)| ("nodes", i, n))
                        .chain(banks.iter().enumerate().map(|(i, b)| ("banks", i, b)))
                        .collect::<Vec<_>>();
                    rows.sort_by_key(|(_, _, v)| v["base"].as_u64().unwrap_or(u64::MAX));
                    for (kind, index, item) in rows {
                        let label = name(item);
                        let (icon, ink) = if kind == "banks" {
                            ("database", BLUE)
                        } else {
                            mark(&label)
                        };
                        let irq = item["irq"]
                            .as_u64()
                            .filter(|n| *n < 256)
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| {
                                (if kind == "banks" { "" } else { "Polling" }).to_owned()
                            });
                        table = table.child(
                            row()
                                .id(format!("map-{kind}-{index}"))
                                .gap_2()
                                .px_2()
                                .w_full()
                                .h(px(if compact { 36. } else { 29. }))
                                .flex_none()
                                .border_t_1()
                                .border_color(rgb(EDGE))
                                .cursor_pointer()
                                .hover(|b| b.bg(rgb(HOVER)))
                                .tooltip(tip(format!("Configure {label}")))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.hardware_ui.page = Page::Component(kind, index);
                                    cx.notify();
                                }))
                                .child(glyph(icon, 14., ink))
                                .child(div().flex_1().truncate().min_w_0().child(label))
                                .when(width > 760., |b| {
                                    b.child(
                                        div()
                                            .flex_none()
                                            .w(px(142.))
                                            .truncate()
                                            .text_color(rgb(MUTED))
                                            .child(
                                                item["source"]
                                                    .as_str()
                                                    .unwrap_or_default()
                                                    .trim_start_matches('/')
                                                    .to_owned(),
                                            ),
                                    )
                                })
                                .child(mono(address(item), BLUE).w(px(78.)))
                                .when(width > 560., |r| {
                                    r.child(mono(bytes(item), MUTED).w(px(73.)))
                                })
                                .when(width > 630., |r| {
                                    r.child(
                                        div()
                                            .w(px(57.))
                                            .text_color(rgb(if irq == "Polling" {
                                                MUTED
                                            } else {
                                                GREEN
                                            }))
                                            .child(irq),
                                    )
                                })
                                .child(glyph("chevron-right", 14., MUTED)),
                        );
                    }
                    pane = pane.child(table);
                }
                body.child(pane.child(self.config_hint()))
            }
            Page::Component(section, index) => {
                let item = &board[section][index];
                let label = name(item);
                let (icon, ink) = if section == "banks" {
                    ("database", BLUE)
                } else {
                    mark(&label)
                };
                let mut head = row()
                    .w_full()
                    .flex_none()
                    .gap_2()
                    .child(glyph(icon, 17., ink))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    );
                if let Some(path) = item["source"].as_str() {
                    let path = path.trim_start_matches('/').to_owned();
                    head = head.child(command(
                        "device-source",
                        "go-to-file",
                        "Source",
                        cx,
                        move |s, w, cx| s.act(Action::Open(path.clone()), w, cx),
                    ));
                }
                let field = |key| Field {
                    section,
                    index,
                    key,
                };
                let detach = field("detach");
                let title = format!("Detach {} from the board?", name(item));
                head = head.child(tool(
                    "remove-device",
                    "trash",
                    "Detach from board",
                    cx,
                    move |s, w, cx| s.confirm_detach(detach, &title, w, cx),
                ));
                let mut pane = detail(format!("configure-{section}-{index}")).child(head);
                let rows: &[&[&str]] = if section == "banks" {
                    &[
                        &["name", "system"],
                        &["base", "bytes"],
                        &["lanes", "latency", "interval"],
                        &["policy"],
                    ]
                } else {
                    &[
                        &["label", "irq"],
                        &["base", "bytes"],
                        &["settings", "ports"],
                    ]
                };
                for &keys in rows {
                    pane = pane.child(
                        settings_row()
                            .children(keys.iter().map(|&key| field(key).control(item, cx))),
                    );
                }
                body.child(pane.child(self.config_hint()))
            }
        };
        root.child(body)
    }

    fn config_hint(&self) -> Div {
        let text = if self.project.root.is_some() {
            "Edits rewrite board.toml. Save to write changes to disk."
        } else {
            "Edits rewrite board.toml. Use the source editor to keep comments."
        };
        div()
            .text_size(px(11.))
            .text_color(rgb(MUTED))
            .flex_none()
            .child(text)
    }

    fn examples(&self, cx: &mut Cx) -> Div {
        let mut demos = col()
            .w_full()
            .flex_none()
            .gap_2()
            .child(caption("BOARD EXAMPLES"));
        for (kind, icon, label, desc) in [
            (
                "Starter",
                "keyboard",
                "Keyboard and display",
                "Assembly program with the starter peripherals",
            ),
            (
                "Counter",
                "symbol-numeric",
                "TypeScript counter",
                "Custom device and Ember driver",
            ),
            (
                "Text720",
                "device-desktop",
                "720p video",
                "Text mode with a dedicated video memory bank",
            ),
        ] {
            demos = demos.child(
                row()
                    .id(format!("demo-{kind}"))
                    .cursor_pointer()
                    .w_full()
                    .gap_2()
                    .p_2()
                    .rounded(px(4.))
                    .bg(rgb(BASE))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .hover(|b| b.bg(rgb(HOVER)))
                    .child(glyph(icon, 18., BLUE))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                            .child(div().text_color(rgb(MUTED)).child(desc)),
                    )
                    .child(glyph("chevron-right", 15., MUTED))
                    .on_click(cx.listener(move |s, _, w, cx| s.load_demo(kind, w, cx))),
            );
        }
        demos
    }

    #[cfg(target_family = "wasm")]
    fn confirm_detach(&mut self, field: Field, title: &str, w: &mut Window, cx: &mut Cx) {
        if host(
            "confirm",
            &format!("{title} Source files will stay in your project."),
        ) == "yes"
        {
            match self.edit_board(field, "", w, cx) {
                Ok(()) => self.hardware_ui = HardwareUi::default(),
                Err(e) => self.error(e.to_string()),
            }
            cx.notify();
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn confirm_detach(&mut self, field: Field, title: &str, w: &mut Window, cx: &mut Cx) {
        let original = self.project.files.get("board.toml").cloned();
        let legacy = self.project.files.get("board.json").cloned();
        let answer = w.prompt(
            PromptLevel::Warning,
            title,
            Some("The source files will stay in your project."),
            &["Cancel", "Detach"],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, cx| {
                        if s.project.files.get("board.toml") != original.as_ref()
                            || s.project.files.get("board.json") != legacy.as_ref()
                        {
                            s.error(
                                "Board changed. Check its contents before detaching a component.",
                            );
                        } else if let Err(e) = s.edit_board(field, "", w, cx) {
                            s.error(e);
                        } else {
                            s.hardware_ui = HardwareUi::default();
                        }
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn capturing_keyboard(&mut self, w: &Window) -> bool {
        // A text field can take focus while the running board stays visible.
        if self.keyboard.is_some() && !self.focus.is_focused(w) {
            self.release_keyboard();
        }
        self.keyboard.is_some()
    }
    pub(crate) fn release_keyboard(&mut self) {
        if let Some(i) = self.keyboard.take() {
            for code in std::mem::take(&mut self.pressed) {
                self.device_input(i, code | 256);
            }
        }
    }

    pub(crate) fn device_key(&mut self, key: &Keystroke, release: bool, repeat: bool, cx: &mut Cx) {
        let Some(i) = self.keyboard else { return };
        if key.key == "escape" {
            self.release_keyboard();
            cx.notify();
            return;
        }
        let Some(code) = usb(&key.key) else { return };
        if release {
            if !self.pressed.remove(&code) {
                return;
            }
        } else {
            self.pressed.insert(code);
        }
        let m = key.modifiers;
        self.device_input(
            i,
            code | ((release as u32) << 8)
                | ((m.shift as u32) << 9)
                | ((m.control as u32) << 10)
                | ((m.alt as u32) << 11)
                | ((m.platform as u32) << 12)
                | ((repeat as u32) << 13),
        );
    }

    pub(crate) fn devices(&self, w: &Window, cx: &mut Cx) -> Div {
        let width = self.hardware_width(w);
        let compact = width < 530. && cfg!(target_family = "wasm");
        let data = self.board_data();
        let devices = data
            .and_then(|d| d["devices"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let banks = data
            .and_then(|d| d["banks"].as_array())
            .map(Vec::as_slice)
            .unwrap_or_default();
        if devices.is_empty() && banks.is_empty() {
            #[cfg(target_family = "wasm")]
            let shared = self.guest || host("sharing", "") == "yes";
            #[cfg(not(target_family = "wasm"))]
            let shared = self.project.guest || self.session.is_some();
            let has_board = ["board.toml", "board.json"]
                .iter()
                .any(|k| self.project.files.contains_key(*k));
            let label = if has_board && self.frame.is_none() {
                "Ready to inspect devices"
            } else {
                "No devices connected"
            };
            let mut actions = row().gap_2().flex_wrap().flex_none();
            if has_board && self.frame.is_none() {
                actions = actions
                    .child(command(
                        "load-devices",
                        "debug-alt",
                        "Load and pause",
                        cx,
                        |s, w, cx| s.act(Action::Debug, w, cx),
                    ))
                    .child(
                        command("run-devices", "play", "Run program", cx, |s, w, cx| {
                            s.act(Action::Run, w, cx)
                        })
                        .text_color(rgb(GREEN)),
                    );
            }
            actions = actions.child(command(
                "board-config",
                "circuit-board",
                "Configure board",
                cx,
                |s, w, cx| s.act(show(Panel::Board), w, cx),
            ));
            return col().size_full().min_h_0().child(detail("no-devices").text_size(px(12.))
                .child(row().gap_2().child(glyph("device-desktop",17.,BLUE))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(label)))
                .child(div().text_color(rgb(MUTED)).child(if shared {
                    "Review shared TypeScript files before running this project."
                }else if has_board&&self.frame.is_none(){
                    "Load the board at the first instruction or run with F5."
                }else{
                    "Attach a TypeScript peripheral in Board to view its registers and controls."
                }))
                .child(actions));
        };
        let i = self
            .hardware_ui
            .live
            .and_then(|base| {
                devices
                    .iter()
                    .position(|v| v["base"].as_u64() == Some(base))
            })
            .or_else(|| devices.iter().position(|d| d["canvas"].is_object()))
            .unwrap_or(0);
        let bank = self
            .hardware_ui
            .live_bank
            .filter(|(idx, _)| *idx < banks.len())
            .or_else(|| devices.is_empty().then_some((0, 0)));
        let selected = devices.get(i);
        #[cfg(target_family = "wasm")]
        let (running, finished, cycles) = {
            let d = &self.live_hardware;
            (
                d["running"] == true,
                d["finished"] == true,
                d["cycles"].as_u64().unwrap_or(0),
            )
        };
        #[cfg(not(target_family = "wasm"))]
        let (running, finished, cycles) = self
            .frame
            .as_ref()
            .map(|f| (f.running, f.finished, f.cycles))
            .unwrap_or_default();
        let rail_w = if compact {
            0.
        } else if width < 610. {
            124.
        } else {
            162.
        };
        let mut bar = toolbar(compact);
        let mut nav = rail("device-rail", rail_w).when(!devices.is_empty(), |nav| {
            nav.child(section(format!("DEVICES   {}", devices.len())))
        });
        for (idx, device) in devices.iter().enumerate() {
            let label = name(device);
            let addr = device["base"].as_u64();
            let entry = choice(
                format!("device-{idx}"),
                mark(&label),
                label,
                bank.is_none() && i == idx,
                compact,
                cx,
                move |s| {
                    s.hardware_ui.live_bank = None;
                    s.hardware_ui.live = addr;
                },
            );
            if compact {
                bar = bar.child(entry);
            } else {
                nav = nav.child(entry);
            }
        }
        if !banks.is_empty() && !compact {
            nav = nav.child(section(format!("MEMORY   {}", banks.len())));
        }
        for (idx, item) in banks.iter().enumerate() {
            let entry = choice(
                format!("live-bank-{idx}"),
                ("database", BLUE),
                name(item),
                bank.is_some_and(|(index, _)| index == idx),
                compact,
                cx,
                move |s| {
                    s.release_keyboard();
                    s.hardware_ui.live_bank = Some((idx, 0));
                },
            );
            if compact {
                bar = bar.child(entry);
            } else {
                nav = nav.child(entry);
            }
        }
        bar = bar
            .child(chip(
                if running {
                    "Running"
                } else if finished {
                    "Halted"
                } else {
                    "Paused"
                },
                if running { GREEN } else { ORANGE },
            ))
            .when(width >= 660., |b| {
                b.child(
                    mono(format!("  {cycles} cycles"), MUTED)
                        .min_w_0()
                        .truncate(),
                )
            })
            .child(div().flex_1());
        if let Some(keyboard) = selected
            .filter(|d| d["controls"]["keyboard"] == true)
            .map(|_| i)
            .or_else(|| {
                devices
                    .iter()
                    .position(|d| d["controls"]["keyboard"].as_bool() == Some(true))
            })
        {
            let capturing = self.keyboard.is_some();
            bar = bar.child(
                command(
                    "capture",
                    "keyboard",
                    if capturing {
                        "Release  Esc"
                    } else {
                        "Capture keys"
                    },
                    cx,
                    move |s, w, cx| {
                        s.release_keyboard();
                        if !capturing {
                            s.keyboard = Some(keyboard);
                            s.focus.focus(w, cx);
                        }
                    },
                )
                .when(capturing, |b| {
                    b.bg(rgb(0x1e433a))
                        .border_color(rgb(0x3b7864))
                        .text_color(rgb(GREEN))
                }),
            );
        }
        if devices.iter().any(|d| d["controls"]["tone"].is_object()) {
            bar = bar.child(tool(
                "audio",
                if self.muted { "mute" } else { "unmute" },
                if self.muted {
                    "Enable audio"
                } else {
                    "Mute audio"
                },
                cx,
                |s, _, _| {
                    s.muted = !s.muted;
                    #[cfg(target_family = "wasm")]
                    host("board-audio", if s.muted { "no" } else { "yes" });
                    #[cfg(not(target_family = "wasm"))]
                    if let Some(f) = &s.frame {
                        s.sound.update(
                            f.hardware["devices"]
                                .as_array()
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            s.muted || !f.running,
                        );
                    }
                },
            ));
        }
        bar = bar
            .child(tool(
                "hardware-driver",
                "file-add",
                "Save Ember bindings",
                cx,
                |s, w, cx| s.save_bindings(w, cx),
            ))
            .child(tool(
                "reload-devices",
                "debug-restart",
                "Reset and pause at entry",
                cx,
                |s, w, cx| s.act(Action::Debug, w, cx),
            ))
            .child(tool(
                "board-config",
                "circuit-board",
                "Configure board",
                cx,
                |s, w, cx| s.act(show(Panel::Board), w, cx),
            ));
        let room = (width - rail_w - 32.).max(160.);
        let body = row()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_start()
            .when(!compact, |b| b.child(nav));
        #[cfg(target_family = "wasm")]
        if let Some((idx, offset)) = bank {
            return panel(bar).child(body.child(self.bank_page(
                idx,
                &banks[idx],
                offset,
                room,
                cx,
            )));
        }
        let Some(selected) = selected else {
            return panel(bar);
        };
        let mut header = row()
            .flex_none()
            .w_full()
            .gap_2()
            .flex_wrap()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(14.))
                    .max_w_full()
                    .truncate()
                    .child(name(selected)),
            )
            .child(mono(address(selected), BLUE));
        if let Some(irq) = selected["irq"].as_u64().filter(|n| *n < 256) {
            header = header.child(chip(format!("IRQ {irq}"), GREEN));
        }
        if let Some(status) = selected["status"].as_str().filter(|s| !s.is_empty()) {
            header = header.child(
                div()
                    .text_color(rgb(MUTED))
                    .max_w_full()
                    .truncate()
                    .child(status.to_owned()),
            );
        }
        let mut pane = detail(format!("device-live-{i}")).child(header);
        let preview =
            selected["canvas"].is_object() || selected["controls"]["switches"].is_object();
        let side_by_side = preview && room >= 658.;
        let content_w = if side_by_side { room - 262. } else { room };
        let regs = self.registers(i, selected, if side_by_side { 250. } else { room }, cx);
        let mut front = col().flex_none().w(px(content_w)).gap_2();
        if let Some(canvas) = selected["canvas"].as_object() {
            let dimension = |key: &str| {
                canvas
                    .get(key)
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 4096) as f32
            };
            let width = dimension("width");
            let height = dimension("height");
            let screen = display::view(
                selected,
                self.images.get(&i).cloned(),
                width.min(content_w - 10.),
            );
            let bounds = Rc::new(Cell::new(Bounds::default()));
            let capture = bounds.clone();
            front = front
                .child(
                    div()
                        .flex_none()
                        .p_1()
                        .border_1()
                        .border_color(rgb(0x33483f))
                        .rounded(px(4.))
                        .bg(rgb(0x061512))
                        .on_children_prepainted(move |list, _, _| {
                            if let Some(b) = list.first() {
                                capture.set(*b);
                            }
                        })
                        .child(screen)
                        .id(("screen", i))
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, event: &gpui::ClickEvent, _, _| {
                            let b = bounds.get();
                            if !b.contains(&event.position()) {
                                return;
                            }
                            let pos = event.position() - b.origin;
                            let x = (pos.x / b.size.width * width).min(width - 1.) as u32;
                            let y = (pos.y / b.size.height * height).min(height - 1.) as u32;
                            s.device_input(i, (y << 16) | x);
                        })),
                )
                .child(mono(
                    format!("{} × {} px", width as u32, height as u32),
                    MUTED,
                ));
        }
        if let Some(sw) = selected["controls"]["switches"].as_object() {
            let read = |key: &str| {
                sw.get(key)
                    .and_then(Value::as_str)
                    .and_then(|k| selected["regs"][k].as_u64())
                    .unwrap_or(0) as u32
            };
            let pins = read("pins");
            let direction = read("direction");
            let mut switches = col().w_full().gap_1().flex_none();
            for r in 0..4 {
                let mut line = row().gap_1().w_full();
                for bit in r * 8..r * 8 + 8 {
                    let mask = 1u32 << bit;
                    let out = direction & mask != 0;
                    let high = pins & mask != 0;
                    let mut pin = row()
                        .id(format!("gpio-{i}-{bit}"))
                        .justify_center()
                        .h(px(if compact { 36. } else { 26. }))
                        .min_w_0()
                        .flex_1()
                        .font_family(MONO)
                        .text_size(px(11.))
                        .border_1()
                        .border_color(rgb(if high { 0xffd18b } else { 0x394254 }))
                        .text_color(rgb(if high { 0x241b09 } else { TEXT }))
                        .bg(rgb(if high {
                            0xffbe6b
                        } else if out {
                            FIELD
                        } else {
                            HOVER
                        }))
                        .child(bit.to_string());
                    if out {
                        pin = pin.rounded_full();
                    } else {
                        pin = pin
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(|b| b.border_color(rgb(BLUE)))
                            .on_click(cx.listener(move |s, _, _, _| {
                                s.device_input(i, (pins & !direction) ^ mask)
                            }));
                    }
                    line = line.child(pin);
                }
                switches = switches.child(line);
            }
            front = front
                .child(switches)
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child("Click inputs to toggle. Rounded pins are outputs."),
                )
                .child(
                    row()
                        .gap_2()
                        .child(chip(format!("{} high", pins.count_ones()), ORANGE))
                        .child(chip(format!("{} outputs", direction.count_ones()), BLUE)),
                );
        }
        if side_by_side {
            pane = pane.child(
                row()
                    .w_full()
                    .flex_none()
                    .items_start()
                    .gap_3()
                    .child(front)
                    .child(regs.flex_1().min_w_0()),
            );
        } else {
            if preview {
                pane = pane.child(front);
            }
            pane = pane.child(regs);
        }
        panel(bar).child(body.child(pane))
    }

    #[cfg(target_family = "wasm")]
    fn bank_page(
        &self,
        index: usize,
        bank: &Value,
        offset: usize,
        width: f32,
        cx: &mut Cx,
    ) -> Stateful<Div> {
        const PAGE: usize = 128;
        let len = bank["bytes"].as_u64().unwrap_or_default() as usize;
        let start = offset.min(len.saturating_sub(1)) / PAGE * PAGE;
        let prev = start.saturating_sub(PAGE);
        let next = if start + PAGE < len {
            start + PAGE
        } else {
            start
        };
        let controls = row()
            .flex_none()
            .w_full()
            .gap_1()
            .child(div().flex_1().min_w_0().truncate().child(format!(
                "{} · {}",
                address(bank),
                bytes(bank)
            )))
            .child(
                tool(
                    "bank-prev",
                    "chevron-left",
                    "Previous 128 bytes",
                    cx,
                    move |s, _, _| {
                        s.hardware_ui.live_bank = Some((index, prev));
                    },
                )
                .size(px(34.))
                .when(prev == start, |b| b.opacity(0.4)),
            )
            .child(
                command(
                    "bank-offset",
                    "go-to-file",
                    format!("0x{offset:05X}"),
                    cx,
                    move |s, w, cx| {
                        s.release_keyboard();
                        let field = Field {
                            section: "banks",
                            index,
                            key: "bank_offset",
                        };
                        s.ask(Prompt::Board(field), &format!("0x{offset:X}"), w, cx);
                    },
                )
                .h(px(34.)),
            )
            .child(
                tool(
                    "bank-next",
                    "chevron-right",
                    "Next 128 bytes",
                    cx,
                    move |s, _, _| {
                        s.hardware_ui.live_bank = Some((index, next));
                    },
                )
                .size(px(34.))
                .when(next == start, |b| b.opacity(0.4)),
            );
        let page = host("board-bank", &json!([index, start]).to_string());
        let bytes = serde_json::from_str::<Vec<u8>>(&page).unwrap_or_default();
        let columns = if width >= 440. {
            16
        } else if width >= 250. {
            8
        } else {
            4
        };
        let pane = detail(format!("bank-{index}-{start}")).child(controls);
        if bytes.is_empty() {
            return pane.child(message("database", "Waiting for memory snapshot", MUTED));
        }
        let mut table = group();
        for (r, line) in bytes.chunks(columns).enumerate() {
            let first = start + r * columns;
            let text = line
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            table = table.child(
                row()
                    .h(px(24.))
                    .px_2()
                    .gap_2()
                    .flex_none()
                    .when((first..first + line.len()).contains(&offset), |b| {
                        b.bg(rgb(SELECTED))
                    })
                    .child(mono(format!("+{first:05X}"), BLUE))
                    .child(mono(text, TEXT)),
            );
        }
        pane.child(table)
    }

    fn registers(&self, i: usize, d: &Value, width: f32, cx: &mut Cx) -> Div {
        let base = d["base"].as_u64().unwrap_or(0) as u32;
        let wide = width > 356.;
        let mut sorted: Vec<_> = d["registers"].as_object().into_iter().flatten().collect();
        sorted.sort_by_key(|(_, r)| r["offset"].as_u64());
        if sorted.is_empty() {
            return div();
        }
        let mut regs = group().child(
            row()
                .gap_1()
                .h(px(26.))
                .px_2()
                .bg(rgb(0x202632))
                .child(caption("REGISTER").flex_1())
                .when(wide, |r| r.child(caption("ADDRESS").w(px(87.))))
                .child(caption("VALUE").w(px(74.)))
                .child(caption("MODE").w(px(40.))),
        );
        for (name, r) in sorted {
            let addr = base.saturating_add(r["offset"].as_u64().unwrap_or(0) as u32);
            let value = d["regs"][name.as_str()].as_u64().unwrap_or(0);
            let mode = r["access"].as_str().unwrap_or("");
            let tint = match mode {
                "ro" => BLUE,
                "rw" => GREEN,
                _ => ORANGE,
            };
            regs = regs.child(
                row()
                    .id(format!("reg-{i}-{name}"))
                    .w_full()
                    .gap_1()
                    .px_2()
                    .h(px(28.))
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .cursor_pointer()
                    .hover(|b| b.bg(rgb(HOVER)))
                    .tooltip(tip(format!("Inspect {name} at 0x{addr:05X} in Memory")))
                    .child(mono(name.clone(), TEXT).flex_1().min_w_0().truncate())
                    .when(wide, |r| {
                        r.child(mono(format!("0x{addr:05X}"), MUTED).w(px(87.)))
                    })
                    .child(
                        mono(
                            format!("{value:08X}"),
                            if value > 0 { GREEN } else { MUTED },
                        )
                        .w(px(74.)),
                    )
                    .child(
                        div()
                            .w(px(40.))
                            .child(chip(mode.to_ascii_uppercase(), tint)),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.release_keyboard();
                        s.memory = addr;
                        s.follow_pc = false;
                        s.highlight = addr..addr.saturating_add(4);
                        s.panel = Panel::Memory;
                        cx.notify();
                    })),
            );
        }
        regs
    }

    fn save_bindings(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(text) = self
            .board_data()
            .and_then(|d| d["driver"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        let file = (1..)
            .map(|n| {
                if n == 1 {
                    "hardware.mbr".into()
                } else {
                    format!("hardware-{n}.mbr")
                }
            })
            .find(|name| {
                !self
                    .project
                    .files
                    .keys()
                    .any(|k| k.eq_ignore_ascii_case(name))
            })
            .unwrap();
        #[cfg(target_family = "wasm")]
        if let Err(e) = self.apply_hardware(Files::from([(file.clone(), text)]), w, cx) {
            self.error(e.to_string());
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        self.put(file.clone(), text, w, cx);
        self.open(&file, None, w, cx);
        #[cfg(not(target_family = "wasm"))]
        self.modified(w, cx);
    }
}

fn usb(key: &str) -> Option<u32> {
    let key = key.to_ascii_lowercase();
    if key.len() == 1 {
        let byte = key.as_bytes()[0];
        if byte.is_ascii_lowercase() {
            return Some(4 + (byte - b'a') as u32);
        }
        if let Some(i) = "1234567890".find(&key) {
            return Some(30 + i as u32);
        }
        if let Some(i) = "!@#$%^&*()".find(&key) {
            return Some(30 + i as u32);
        }
    }
    if let Some(n) = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (1..=12).contains(n))
    {
        return Some(57 + n);
    }
    Some(match key.as_str() {
        "enter" | "return" => 40,
        "backspace" => 42,
        "tab" => 43,
        "space" | " " => 44,
        "-" | "_" => 45,
        "=" | "+" => 46,
        "[" | "{" => 47,
        "]" | "}" => 48,
        "\\" | "|" => 49,
        ";" | ":" => 51,
        "'" | "\"" => 52,
        "`" | "~" => 53,
        "," | "<" => 54,
        "." | ">" => 55,
        "/" | "?" => 56,
        "capslock" => 57,
        "printscreen" => 70,
        "scrolllock" => 71,
        "pause" => 72,
        "insert" => 73,
        "home" => 74,
        "pageup" => 75,
        "delete" => 76,
        "end" => 77,
        "pagedown" => 78,
        "right" => 79,
        "left" => 80,
        "down" => 81,
        "up" => 82,
        "numlock" => 83,
        "control" => 224,
        "shift" => 225,
        "alt" => 226,
        "cmd" | "super" => 227,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::usb;
    #[test]
    fn keyboard_uses_web_usb_values() {
        assert_eq!(usb("a"), Some(4));
        assert_eq!(usb("!"), Some(30));
        assert_eq!(usb("f12"), Some(69));
        assert_eq!(usb("left"), Some(80));
        assert_eq!(usb("escape"), None);
    }
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn board_navigation_and_configuration(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut files = hardware::starter();
        let memory = hardware::add(&files, "Memory").unwrap();
        files.extend(memory);
        files.insert("main.mbr".into(), project::WELCOME.into());
        let mut p = Project::from_files("Test", files);
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    for page in [
        Page::Overview,
        Page::Examples,
        Page::Component("nodes", 0),
        Page::Component("nodes", 1),
        Page::Component("banks", 0),
    ] {
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                s.panel = Panel::Board;
                s.hardware_ui.page = page;
                cx.notify();
            });
            w.refresh();
            w.draw(cx).clear(cx);
        });
    }
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.reveal_added_device("Memory");
            assert!(s.hardware_ui.page == Page::Component("banks", 0));
            let clock = Field {
                section: "board",
                index: 0,
                key: "hz",
            };
            s.edit_board(clock, "64000", w, cx).unwrap();
            let config = hardware::board(&s.project.files).unwrap().unwrap();
            assert_eq!(config["hz"], 64000);
            let bank = Field {
                section: "banks",
                index: 0,
                key: "shared_address",
            };
            s.edit_board(bank, "0x80000", w, cx).unwrap();
            let config = hardware::board(&s.project.files).unwrap().unwrap();
            assert_eq!(config["banks"][0]["system"], true);
            assert_eq!(config["banks"][0]["base"], 0x80000);
            s.edit_board(
                Field {
                    key: "device_address",
                    ..bank
                },
                "",
                w,
                cx,
            )
            .unwrap();
            let config = hardware::board(&s.project.files).unwrap().unwrap();
            assert_eq!(config["banks"][0]["system"], false);
            assert!(config["banks"][0]["base"].is_null());
        });
    });
}
