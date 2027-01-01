//! Browser bindings for the shared GPUI board editor and live devices.
//! Device code runs in the board worker, never while configuring the board.
use super::*;
use serde_json::Value;

pub const TEMPLATES: &[&str] = &[
    "Keyboard", "Display", "GPIO", "Timer", "Speaker", "RTC", "Counter", "Text720", "Memory",
];

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub(super) fn board(files: &Files) -> Result<Option<Value>, String> {
    let Some(text) = files.get("board.toml").or_else(|| files.get("board.json")) else {
        return Ok(None);
    };
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with('{') {
        serde_json::from_str(text)
            .map(Some)
            .map_err(|e| e.to_string())
    } else {
        toml::from_str(text).map(Some).map_err(|e| e.to_string())
    }
}

fn prepare(files: &Files, raw: Option<Value>, template: &str) -> Result<(Value, Files), String> {
    let paths: Vec<_> = files.keys().map(|p| format!("/{p}")).collect();
    let reply = host("board-prepare", &json!([raw, paths, template]).to_string());
    let (value, generated): (Value, Files) =
        serde_json::from_str(&reply).map_err(|_| reply.clone())?;
    let generated = generated
        .into_iter()
        .map(|(path, text)| (path.trim_start_matches('/').to_owned(), text))
        .collect();
    Ok((value, generated))
}

fn encode(mut value: Value) -> Result<String, String> {
    // TOML represents a private memory bank by omitting the base address.
    if let Some(banks) = value["banks"].as_array_mut() {
        for bank in banks {
            if bank["base"].is_null() {
                bank.as_object_mut()
                    .ok_or("Invalid memory bank")?
                    .remove("base");
            }
        }
    }
    toml::to_string_pretty(&value).map_err(|e| e.to_string())
}

pub(super) fn configure(files: &Files, value: Value) -> Result<String, String> {
    prepare(files, Some(value.clone()), "")?;
    encode(value)
}

pub(super) fn validate(files: &Files) -> Result<(), String> {
    let raw = board(files)?.ok_or("No board.toml in this workspace")?;
    let error = host("board-validate", &json!([raw, files]).to_string());
    if error.is_empty() { Ok(()) } else { Err(error) }
}

fn add(files: &Files, template: &str) -> anyhow::Result<Files> {
    let raw = match template {
        "Starter" | "Empty" => None,
        _ => board(files).map_err(anyhow::Error::msg)?,
    };
    let (value, mut changes) = prepare(files, raw, template).map_err(anyhow::Error::msg)?;
    changes.insert(
        "board.toml".into(),
        encode(value).map_err(anyhow::Error::msg)?,
    );
    Ok(changes)
}

impl Ide {
    // Validate the entire set before touching any open buffers. Reuse the
    // workspace merge path to preserve tabs, selection and local history.
    pub(super) fn apply_hardware(
        &mut self,
        changes: Files,
        w: &mut Window,
        cx: &mut Cx,
    ) -> anyhow::Result<()> {
        let mut next = Project {
            files: self.project.files.clone(),
            dirs: self.project.dirs.clone(),
            breaks: self.project.breaks.clone(),
            entry: self.project.entry.clone(),
            tabs: self.project.tabs.clone(),
            active: self.project.active.clone(),
            ..Default::default()
        };
        for (path, source) in changes {
            ensure!(
                path == "board.toml" || !next.files.contains_key(&path),
                "File already exists: {path}"
            );
            ensure!(
                path.split('/').count() <= 32 && source.len() <= 1_000_000,
                "File too large or deeply nested: {path}"
            );
            next.files.insert(path, source);
        }
        ensure!(
            next.files.len() <= 1024
                && next.files.values().map(String::len).sum::<usize>() <= 16_000_000,
            "This board exceeds the browser workspace limit."
        );
        next.dirs = next.checked_dirs(None, None)?;
        self.merge_workspace(next, w, cx);
        Ok(())
    }

    pub(super) fn add_device(
        &mut self,
        template: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> anyhow::Result<()> {
        let changes = add(&self.project.files, template)?;
        let expanded = self.panel_expanded;
        self.apply_hardware(changes, w, cx)?;
        self.open("board.toml", None, w, cx);
        self.reveal_added_device(template);
        self.panel = Panel::Board;
        self.panel_expanded = expanded;
        if expanded {
            self.focus.focus(w, cx);
        }
        Ok(())
    }

    pub(super) fn load_demo(&mut self, kind: &'static str, w: &mut Window, cx: &mut Cx) {
        if host(
            "confirm",
            "Replace board.toml and create the demo files? Existing source files will stay in this workspace.",
        ) != "yes"
        {
            return;
        }
        let result = (|| -> anyhow::Result<()> {
            let mut available = Files::new();
            for path in self.project.files.keys().filter(|p| p.ends_with(".ts")) {
                available.insert(path.clone(), String::new());
            }
            let mut changes = add(&available, kind)?;
            let source = host("board-example", kind);
            ensure!(!source.is_empty(), "Missing board demo");
            let ext = if kind == "Starter" { "asm" } else { "mbr" };
            let path = (1..)
                .map(|n| format!("demo-{n}.{ext}"))
                .find(|p| !self.project.files.keys().any(|k| k.eq_ignore_ascii_case(p)))
                .unwrap();
            changes.insert(path.clone(), source);
            self.apply_hardware(changes, w, cx)?;
            if ext == "mbr" {
                self.project.entry = path.clone();
            }
            self.open(&path, None, w, cx);
            self.hardware_ui = Default::default();
            self.panel = Panel::Devices;
            self.status = "Demo loaded. Run with F5.".into();
            Ok(())
        })();
        if let Err(e) = result {
            self.error(e.to_string());
        }
    }

    pub(super) fn clear_board_devices(&mut self, w: &mut Window) {
        self.release_keyboard();
        self.muted = true;
        self.hardware_ui.live_bank = None;
        self.live_hardware = Value::Null;
        for (_, old) in std::mem::take(&mut self.images) {
            let _ = w.drop_image(old);
        }
    }

    pub(super) fn board_frame(&mut self, w: &mut Window, cx: &mut Cx) {
        // The worker retains the latest snapshot. Leave it there when hidden,
        // so we never transfer or upload screen pixels for off-screen panels.
        if self.panel != Panel::Devices {
            return;
        }
        let raw = host("board-frame", "");
        if raw.is_empty() {
            return;
        }
        let Ok(frame) = serde_json::from_str::<Value>(&raw) else {
            self.error("Invalid board snapshot".into());
            return;
        };
        for (index, device) in frame["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let canvas = &device["canvas"];
            let (Some(width), Some(height)) = (canvas["width"].as_u64(), canvas["height"].as_u64())
            else {
                continue;
            };
            // A device sends pixels only when its canvas changes. Leave
            // untouched textures in place across CPU and register updates.
            let rgba = board_picture(index);
            if !(1..=4096).contains(&width)
                || !(1..=4096).contains(&height)
                || rgba.len() as u64 != width * height * 4
            {
                continue;
            }
            let picture = Picture {
                width: width as u32,
                height: height as u32,
                rgba,
            };
            if let Some(image) = display::image(picture)
                && let Some(old) = self.images.insert(index, image)
            {
                let _ = w.drop_image(old);
            }
        }
        self.live_hardware = frame;
        cx.notify();
    }
}
