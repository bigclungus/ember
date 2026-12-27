//! Wiring editor, live screens, switches, USB keyboard and register inspector.
use super::*;
use crate::ui::{button, col, row};
use serde_json::{Value, json};
use std::cell::Cell;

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
            "base" if self.section == "banks" => {
                "RAM address · decimal, hex or blank for private memory"
            }
            "base" => "Base address · hex or decimal bytes",
            "bytes" => "Size · bytes, multiple of four",
            "irq" => "Interrupt · 0 to 255, blank for polling",
            "settings" => "Instance settings · JSON object of integer values",
            "ports" => "Wiring · JSON object mapping port names to memory bank names",
            "system" => "Share CPU memory · true or false",
            "policy" => "Arbitration · priority or round-robin",
            "latency" => "Latency · cycles",
            "lanes" => "Parallel lanes · 1 or 2",
            "interval" => "Issue interval · cycles",
            "name" => "Bank name",
            "label" => "Peripheral label",
            _ => "Configure hardware",
        }
    }

    fn control(self, v: &Value, cx: &mut Cx) -> Stateful<Div> {
        let key = self.key;
        let value = match &v[key] {
            Value::Null if matches!(key, "ports" | "settings") => "{}".to_string(),
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Number(n) if key == "base" => format!("0x{:05X}", n.as_u64().unwrap_or(0)),
            other => other.to_string(),
        };
        let label = if key == "irq" && value == "256" {
            "Polling".to_string()
        } else if value.is_empty() || value == "{}" {
            key.to_string()
        } else {
            format!("{key}  {}", value.chars().take(42).collect::<String>())
        };
        button(
            format!("configure-{}-{}-{key}", self.section, self.index),
            label,
            cx,
            move |s, w, cx| s.ask(Prompt::Board(self), &value, w, cx),
        )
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
        "system" => json!(text.parse::<bool>()?),
        _ => json!(
            if let Some(n) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                u32::from_str_radix(n, 16)?
            } else {
                text.parse::<u32>()?
            }
        ),
    })
}

impl Ide {
    pub(crate) fn edit_board(
        &mut self,
        field: Field,
        text: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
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
        self.put("board.toml".into(), toml, w, cx);
        self.modified(w, cx);
        self.panel = Panel::Board;
        Ok(())
    }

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
                        s.panel = Panel::Devices;
                        s.status = "Demo loaded. Run with F5.".into();
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }

    pub(crate) fn board(&self, cx: &mut Cx) -> Div {
        let file = if self.project.files.contains_key("board.toml") {
            "board.toml"
        } else {
            "board.json"
        };
        let mut tools = row()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(button("add-device", "Add device", cx, |s, w, cx| {
                s.act(Action::Ask(Prompt::Device), w, cx)
            }))
            .child(button("open-sdk", "SDK", cx, |s, w, cx| {
                s.act(Action::Open(SDK.into()), w, cx)
            }))
            .child(button("live-devices", "Live devices", cx, |s, w, cx| {
                s.act(Action::Panel(Panel::Devices), w, cx)
            }));
        if self.project.files.contains_key(file) {
            tools = tools
                .child(button("open-board", file, cx, move |s, w, cx| {
                    s.act(Action::Open(file.into()), w, cx)
                }))
                .child(button("check-board", "Validate", cx, |s, _, cx| {
                    match hardware::validate(&s.project.files) {
                        Ok(()) => s.log("Board layout and TypeScript syntax checked"),
                        Err(e) => s.error(e),
                    }
                    cx.notify();
                }));
        } else {
            tools = tools.child(button("new-board", "Empty board", cx, |s, w, cx| {
                s.act(Action::Device("Empty".into()), w, cx)
            }));
        }
        let mut demos = row().gap_2().items_center().flex_wrap().child("Load demo");
        for (kind, label) in [
            ("Starter", "Keyboard + display"),
            ("Counter", "TS counter"),
            ("Text720", "720p video"),
        ] {
            demos = demos.child(button(
                format!("demo-{kind}"),
                label,
                cx,
                move |s, w, cx| s.load_demo(kind, w, cx),
            ));
        }
        let mut root = col().p_3().gap_2().w_full().child(tools).child(demos);
        let board = match hardware::board(&self.project.files) {
            Ok(Some(v)) => v,
            Ok(None) => return root.child("No board attached. The CPU runs without peripherals."),
            Err(e) => return root.child(div().text_color(rgb(0xff9380)).child(e)),
        };
        root = root.child(
            row()
                .items_center()
                .gap_2()
                .child("CPU")
                .child(
                    Field {
                        section: "board",
                        index: 0,
                        key: "hz",
                    }
                    .control(&board, cx),
                )
                .child(
                    Field {
                        section: "board",
                        index: 0,
                        key: "base",
                    }
                    .control(&board, cx),
                )
                .child(
                    div()
                        .text_color(rgb(0x91a2b7))
                        .child("Edits rewrite board.toml. Local changes require Save."),
                ),
        );
        if board["parts"].as_array().is_some_and(|p| !p.is_empty()) {
            root = root.child(button(
                "convert-board",
                "Convert legacy devices to TS",
                cx,
                |s, w, cx| s.act(Action::Device(String::new()), w, cx),
            ));
        }
        for (section, keys) in [
            (
                "nodes",
                &["base", "bytes", "irq", "label", "settings", "ports"][..],
            ),
            (
                "banks",
                &[
                    "name", "base", "bytes", "system", "lanes", "latency", "interval", "policy",
                ][..],
            ),
        ] {
            for (index, item) in board[section].as_array().into_iter().flatten().enumerate() {
                let mut line = row().items_center().flex_wrap().gap_1().py_1();
                if let Some(path) = item["source"].as_str() {
                    let path = path.trim_start_matches('/').to_owned();
                    line = line.child(
                        button(
                            format!("device-file-{index}"),
                            path.clone(),
                            cx,
                            move |s, w, cx| s.act(Action::Open(path.clone()), w, cx),
                        )
                        .text_color(rgb(0x71e5bf)),
                    );
                } else {
                    line = line.child("RAM");
                }
                for &key in keys {
                    line = line.child(
                        Field {
                            section,
                            index,
                            key,
                        }
                        .control(item, cx),
                    );
                }
                line = line.child(
                    button(
                        format!("remove-{section}-{index}"),
                        "Detach",
                        cx,
                        move |s, w, cx| {
                            if let Err(e) = s.edit_board(
                                Field {
                                    section,
                                    index,
                                    key: "detach",
                                },
                                "",
                                w,
                                cx,
                            ) {
                                s.error(e);
                            }
                            cx.notify();
                        },
                    )
                    .text_color(rgb(0xf79781)),
                );
                root = root.child(line);
            }
        }
        root
    }

    pub(crate) fn release_keyboard(&mut self) {
        if let Some(i) = self.keyboard.take() {
            for code in std::mem::take(&mut self.pressed) {
                self.engine.send(Command::Input(i, code | 256));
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
        self.engine.send(Command::Input(
            i,
            code | ((release as u32) << 8)
                | ((m.shift as u32) << 9)
                | ((m.control as u32) << 10)
                | ((m.alt as u32) << 11)
                | ((m.platform as u32) << 12)
                | ((repeat as u32) << 13),
        ));
    }

    pub(crate) fn devices(&self, cx: &mut Cx) -> Div {
        let mut tools = row()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(button("board-config", "Hardware", cx, |s, w, cx| {
                s.act(Action::Panel(Panel::Board), w, cx)
            }))
            .child(button(
                "load-devices",
                "Reset and inspect",
                cx,
                |s, w, cx| s.act(Action::Debug, w, cx),
            ))
            .child(button("run-devices", "Run", cx, |s, w, cx| {
                s.act(Action::Run, w, cx)
            }));
        let Some(frame) = &self.frame else {
            return col()
                .p_3()
                .gap_2()
                .child(tools)
                .child("Review the attached TypeScript before running a shared project.");
        };
        let Some(devices) = frame.hardware["devices"]
            .as_array()
            .filter(|devices| !devices.is_empty())
        else {
            return col()
                .p_3()
                .gap_2()
                .child(tools)
                .child("No devices connected to this program.");
        };
        tools = tools
            .child(button(
                "hardware-driver",
                "Save Ember bindings",
                cx,
                |s, w, cx| {
                    let Some(text) = s
                        .frame
                        .as_ref()
                        .and_then(|f| f.hardware["driver"].as_str())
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
                        .find(|name| !s.project.files.keys().any(|k| k.eq_ignore_ascii_case(name)))
                        .unwrap();
                    s.put(file.clone(), text, w, cx);
                    s.open(&file, None, w, cx);
                    s.modified(w, cx);
                },
            ))
            .child(format!(
                "{} cycles   ·   {} instructions",
                frame.cycles, frame.instructions
            ));
        let mut body = col().w_full().gap_3().p_3().child(tools);
        for (i, d) in devices.iter().enumerate() {
            let controls = &d["controls"];
            let base = d["base"].as_u64().unwrap_or(0) as u32;
            let irq = d["irq"]
                .as_u64()
                .filter(|v| *v < 256)
                .map(|v| format!("   ·   IRQ {v}"))
                .unwrap_or_default();
            let mut head = row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(
                    div()
                        .text_color(rgb(0x71e5bf))
                        .child(d["name"].as_str().unwrap_or("Device").to_owned()),
                )
                .child(format!("0x{base:05X}{irq}"))
                .child(
                    div()
                        .text_color(rgb(0x91a2b7))
                        .child(d["status"].as_str().unwrap_or("").to_owned()),
                );
            if controls["keyboard"].as_bool() == Some(true) {
                head = head.child(button(
                    format!("capture-{i}"),
                    if self.keyboard == Some(i) {
                        "Listening · Esc releases"
                    } else {
                        "Capture keyboard"
                    },
                    cx,
                    move |s, w, cx| {
                        let was = s.keyboard == Some(i);
                        s.release_keyboard();
                        if !was {
                            s.keyboard = Some(i);
                            s.focus.focus(w, cx);
                        }
                        cx.notify();
                    },
                ));
            }
            if controls["tone"].is_object() {
                head = head.child(button(
                    format!("tone-{i}"),
                    if self.muted { "Enable audio" } else { "Mute" },
                    cx,
                    |s, _, cx| {
                        s.muted = !s.muted;
                        if let Some(f) = &s.frame {
                            s.sound.update(
                                f.hardware["devices"]
                                    .as_array()
                                    .map(Vec::as_slice)
                                    .unwrap_or_default(),
                                s.muted || !f.running,
                            );
                        }
                        cx.notify();
                    },
                ));
            }
            let mut panel = col().w_full().gap_2().child(head);
            if let Some(canvas) = d["canvas"].as_object() {
                let width = canvas
                    .get("width")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 4096) as f32;
                let height = canvas
                    .get("height")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .clamp(1, 4096) as f32;
                let screen = display::view(d, self.images.get(&i).cloned(), width.min(585.));
                let bounds = Rc::new(Cell::new(Bounds::default()));
                let capture = bounds.clone();
                panel = panel.child(
                    div()
                        .flex_none()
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
                            s.engine.send(Command::Input(i, (y << 16) | x));
                        })),
                );
            }
            if let Some(sw) = controls["switches"].as_object() {
                let read = |key: &str| {
                    sw.get(key)
                        .and_then(Value::as_str)
                        .and_then(|k| d["regs"][k].as_u64())
                        .unwrap_or(0) as u32
                };
                let pins = read("pins");
                let direction = read("direction");
                let mut switches = row().flex_wrap().gap_1();
                for bit in 0..32 {
                    let mask = 1u32 << bit;
                    let out = direction & mask != 0;
                    let label = format!("{bit}{}", if out { " ·" } else { "" });
                    switches = switches.child(
                        button(format!("gpio-{i}-{bit}"), label, cx, move |s, _, _| {
                            if !out {
                                s.engine.send(Command::Input(i, (pins & !direction) ^ mask));
                            }
                        })
                        .bg(rgb(if pins & mask != 0 {
                            0x287158
                        } else {
                            0x203046
                        })),
                    );
                }
                panel = panel.child(switches);
            }
            let mut regs = row().flex_wrap().gap_1();
            let mut sorted: Vec<_> = d["registers"].as_object().into_iter().flatten().collect();
            sorted.sort_by_key(|(_, r)| r["offset"].as_u64());
            for (name, r) in sorted {
                let addr = base.saturating_add(r["offset"].as_u64().unwrap_or(0) as u32);
                let value = d["regs"][name.as_str()].as_u64().unwrap_or(0);
                let mode = r["access"].as_str().unwrap_or("");
                regs = regs.child(button(
                    format!("reg-{i}-{name}"),
                    format!("{name}  {value:08X}   {mode}"),
                    cx,
                    move |s, _, cx| {
                        s.release_keyboard();
                        s.memory = addr;
                        s.highlight = addr..addr.saturating_add(4);
                        s.panel = Panel::Memory;
                        cx.notify();
                    },
                ));
            }
            body = body.child(panel.child(regs));
        }
        body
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
