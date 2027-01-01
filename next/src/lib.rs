//! The browser runs the same GPUI document, Explorer and language services
//! as native Ember. A worker owns the compiler and CPU, the tab owns storage.
mod browser;
#[path = "../../ide/src/chat.rs"]
mod chat;
mod commands;
#[path = "../../ide/src/devices.rs"]
mod devices;
#[path = "../../ide/src/display.rs"]
mod display;
mod frame;
mod hardware;
#[path = "../../ide/src/history.rs"]
mod history;
#[path = "../../ide/src/inspector.rs"]
mod inspector;
#[path = "../../ide/src/selection.rs"]
mod selection;
use anyhow::{anyhow, ensure};
use frame::Frame;
use gpui::ClipboardItem;
#[derive(PartialEq, Eq, Copy, Clone)]
enum Panel {
    Hidden,
    Board,
    Devices,
    Output,
    Problems,
    Memory,
    Stack,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Divider {
    Chat,
    Files,
    Cpu,
    Panel,
}
#[path = "../../ide/src/icons.rs"]
#[allow(dead_code)]
mod icons;
mod language;
#[path = "../../ide/src/preferences.rs"]
mod preferences;
#[path = "../../ide/src/project/model.rs"]
mod project;
#[path = "../../ide/src/ui.rs"]
mod ui;

use commands::{Action, Prompt};
use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, SharedString, Stateful, Window, WindowOptions, div, prelude::*, px, rgb, rgba,
};
use gpui_component::{
    Theme, ThemeMode,
    input::{EditorState, InputEvent, InputState, LineDecoration, RopeExt},
};
use language::{Location, engine};
use project::{Files, Project, asm, ember};
use serde::Deserialize;
use serde_json::json;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use wasm_bindgen::prelude::*;
use web_time::Instant;

const SDK: &str = "docs://sdk.ts";
const LISTING: &str = "<assembly>";
type Cx<'a> = Context<'a, Ide>;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = EmberNext)]
    fn host(command: &str, data: &str) -> String;
    #[wasm_bindgen(js_namespace = EmberNext, js_name = boardPicture)]
    fn board_picture(index: usize) -> Vec<u8>;
    #[wasm_bindgen(js_namespace = EmberNext)]
    fn bind_editor(replace: JsValue, flush: JsValue);
}

#[derive(Deserialize)]
struct Diagnostic {
    #[serde(flatten)]
    at: Location,
    message: String,
}
#[derive(Deserialize)]
struct Reply {
    id: u32,
    ok: bool,
    output: String,
    assembly: Option<String>,
    #[serde(default)]
    diagnostics: Vec<Diagnostic>,
    #[serde(flatten)]
    symbols: language::Resolution,
    #[serde(flatten)]
    frame: Frame,
    #[serde(default)]
    paused: bool,
    location: Option<Location>,
    asm_line: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Message {
    Result(Reply),
    Progress(Reply),
    Page(frame::Page),
    Board(bool),
    BoardChecked(String),
    EditHistory(bool),
    HistoryWarning(String),
    Reveal(String),
    Import(Project),
    Restore(Project),
    Shared(Project),
    Peers(Vec<browser::Peer>),
    Sharing(String),
    Run(bool),
    Error(String),
}

#[derive(Default)]
struct BrowserFolders {
    // Folder imports are snapshots. Only the native host watches disk changes.
    conflicts: BTreeSet<String>,
}

struct Ide {
    project: Project,
    history: history::History,
    history_due: Option<Instant>,
    folders: BrowserFolders,
    references: Files,
    editors: BTreeMap<String, Entity<EditorState>>,
    index: language::Shared,
    pending_symbols: BTreeSet<String>,
    resolved: Option<Arc<engine::Output>>,
    listing: Entity<EditorState>,
    live: bool,
    source_line: usize,
    source_col: usize,
    activity_bar: bool,
    explorer: bool,
    explorer_expanded: bool,
    last_software: String,
    last_rtl: String,
    explorer_width: f32,
    panel_height: f32,
    panel_expanded: bool,
    dragging: Option<Divider>,
    inspector: bool,
    inspector_expanded: bool,
    chat_open: bool,
    chat: chat::Chat,
    chat_width: f32,
    hardware_ui: devices::HardwareUi,
    keyboard: Option<usize>,
    pressed: BTreeSet<u32>,
    muted: bool,
    images: BTreeMap<usize, Arc<gpui::RenderImage>>,
    live_hardware: serde_json::Value,
    selection: Option<(String, std::ops::Range<usize>)>,
    cpu_width: f32,
    speed: u32,
    expanded: BTreeMap<String, usize>,
    call: usize,
    memory: u32,
    stack_page: Option<u32>,
    unit: u32,
    format: usize,
    follow_pc: bool,
    highlight: std::ops::Range<u32>,
    collapsed: BTreeSet<String>,
    file_tree: ui::FileTree,
    tab_scroll: gpui::ScrollHandle,
    focus: FocusHandle,
    prompt: Option<Prompt>,
    rename_from: String,
    query: Entity<InputState>,
    choice: usize,
    palette_scroll: gpui::ScrollHandle,
    generation: u32,
    session_entry: String,
    session_edited: bool,
    job: Option<&'static str>,
    pending: Option<Instant>,
    paused: bool,
    pc: Option<Location>,
    asm_line: Option<usize>,
    frame: Option<Frame>,
    output: String,
    errors: Vec<(Location, String)>,
    panel: Panel,
    last_panel: Panel,
    board_active: bool,
    status: String,
    storage_error: String,
    guest: bool,
    share_label: String,
    peers: Vec<browser::Peer>,
}

impl Ide {
    fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let index = language::Shared::default();
        let listing = cx.new(|cx| language::editor(LISTING, "", &index, w, cx));
        let query = cx.new(|cx| InputState::new(w, cx));
        cx.subscribe_in(&query, w, |s, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                s.select_choice(0);
                cx.notify();
            }
        })
        .detach();
        let mut references: Files =
            serde_json::from_str(&host("references", "")).unwrap_or_default();
        references.insert(
            "docs://sdk.ts".into(),
            include_str!("../../web/sdk.ts").into(),
        );
        let mut s = Self {
            project: Project::default(),
            history: history::History::default(),
            history_due: None,
            folders: Default::default(),
            references,
            editors: Default::default(),
            index,
            pending_symbols: Default::default(),
            resolved: None,
            listing,
            live: false,
            source_line: 1,
            source_col: 1,
            activity_bar: host("activity-bar", "") != "hidden",
            explorer: true,
            explorer_expanded: false,
            last_software: String::new(),
            last_rtl: String::new(),
            explorer_width: 224.,
            panel_height: 165.,
            panel_expanded: false,
            dragging: None,
            inspector: true,
            inspector_expanded: false,
            chat_open: false,
            chat: chat::Chat::new(w, cx),
            chat_width: 380.,
            hardware_ui: Default::default(),
            keyboard: None,
            pressed: Default::default(),
            muted: true,
            images: Default::default(),
            live_hardware: Default::default(),
            selection: None,
            cpu_width: 266.,
            speed: 0,
            expanded: Default::default(),
            call: 0,
            memory: 0,
            stack_page: None,
            unit: 4,
            format: 0,
            follow_pc: true,
            highlight: 0..0,
            collapsed: Default::default(),
            file_tree: Default::default(),
            tab_scroll: Default::default(),
            focus: cx.focus_handle(),
            prompt: None,
            rename_from: String::new(),
            query,
            choice: 0,
            palette_scroll: Default::default(),
            generation: 0,
            session_entry: String::new(),
            session_edited: false,
            job: None,
            pending: None,
            paused: false,
            pc: None,
            asm_line: None,
            frame: None,
            output: String::new(),
            errors: vec![],
            panel: Panel::Output,
            last_panel: Panel::Output,
            board_active: false,
            status: String::new(),
            storage_error: String::new(),
            guest: host("guest", "") == "yes",
            share_label: "Share".into(),
            peers: vec![],
        };
        let restored = host("load", "");
        let p = if s.guest {
            Project::default()
        } else if restored.is_empty() {
            Self::example()
        } else {
            serde_json::from_str(&restored).unwrap_or_default()
        };
        if !s.guest && !restored.is_empty() {
            s.history = history::History::decode(&host("history-load", ""));
        }
        s.replace(p, w, cx);
        s.record_history("Reopened");
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if !matches!(
                    cx.update(|w, cx| this.update(cx, |s, cx| s.poll(w, cx))),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        })
        .detach();
        Self::bind_editor_events(w, cx);
        host("ready", "");
        s
    }

    fn bind_editor_events(w: &Window, cx: &Cx) {
        // beforeinput must know synchronously whether it should cancel the
        // browser edit. Only take over if the mirror still matches the editor.
        let mut window = w.to_async(cx);
        let ide = cx.weak_entity();
        let replace = Closure::<dyn FnMut(String, String) -> bool>::new(
            move |selected: String, text: String| {
                window
                    .update(|w, cx| {
                        let ide = ide.upgrade()?;
                        let s = ide.read(cx);
                        let ed = s.current()?.clone();
                        let original = s.project.files.get(&s.project.active)?;
                        if s.history.visible()
                            || !ed.focus_handle(cx).is_focused(w)
                            || original.get(ed.read(cx).selected_range())? != selected
                        {
                            return None;
                        }
                        ed.update(cx, |ed, cx| ed.replace(text, w, cx));
                        w.notify_text_input_changed(&ed.focus_handle(cx));
                        Some(())
                    })
                    .ok()
                    .flatten()
                    .is_some()
            },
        );
        let mut window = w.to_async(cx);
        let ide = cx.weak_entity();
        let flush = Closure::<dyn FnMut()>::new(move || {
            let _ = window.update(|_, cx| {
                let _ = ide.update(cx, |s, _| {
                    if s.history_due.is_some() {
                        s.flush_history();
                    }
                });
            });
        });
        bind_editor(replace.into_js_value(), flush.into_js_value());
    }
    fn example() -> Project {
        Project::from_files(
            "Browser",
            Files::from([
                ("main.mbr".into(), include_str!("../example.mbr").into()),
                ("sum.asm".into(), include_str!("../sum.asm").into()),
            ]),
        )
    }

    fn replace_workspace(&mut self, p: Project, w: &mut Window, cx: &mut Cx) {
        self.history = history::History::default();
        self.history_due = None;
        self.replace(p, w, cx);
        if self.storage_error.is_empty() {
            host("history-reset", "");
        }
        self.record_history("Initial");
    }
    fn replace(&mut self, mut p: Project, w: &mut Window, cx: &mut Cx) {
        self.stop(cx);
        self.prompt = None;
        self.panel_expanded = false;
        self.last_panel = Panel::Output;
        if self.panel == Panel::Board {
            self.panel = Panel::Output;
        }
        self.rename_from.clear();
        self.clear_board_devices(w);
        self.hardware_ui = Default::default();
        self.muted = true;
        host("reset-chat", "");
        self.chat = chat::Chat::new(w, cx);
        self.chat_open = false;
        self.selection = None;
        self.last_software.clear();
        self.last_rtl.clear();
        self.editors.clear();
        self.errors.clear();
        self.output.clear();
        self.listing.update(cx, |ed, cx| ed.set_value("", w, cx));
        self.live = false;
        self.file_tree = Default::default();
        self.collapsed = BTreeSet::from(["std:/".into()]);
        self.index = Default::default();
        self.pending_symbols.clear();
        self.resolved = None;
        p.name = "Browser".into();
        p.normalize();
        self.project = p;
        for (path, text) in self.references.iter().chain(&self.project.files) {
            self.index.borrow_mut().add(path, text);
        }
        self.open(&self.project.active.clone(), None, w, cx);
        self.save();
        self.pending = Some(Instant::now());
    }

    fn save(&mut self) {
        self.storage_error = host("save", &serde_json::to_string(&self.project).unwrap());
    }
    fn record_history(&mut self, reason: &str) {
        if self.history.record(&self.project.files, reason)
            && !self.guest
            && self.storage_error.is_empty()
        {
            // Avoid serializing a large log for each keystroke.
            if self.history.small() {
                self.flush_history();
            } else {
                self.history_due
                    .get_or_insert(Instant::now() + Duration::from_millis(500));
            }
        }
    }
    fn flush_history(&mut self) {
        self.history_due = None;
        if !self.guest && self.storage_error.is_empty() {
            host("history-write", &self.history.encode());
        }
    }
    fn edited(&mut self, cx: &mut Cx) {
        self.workspace_edited("Edit", true, cx)
    }
    fn workspace_edited(&mut self, reason: &str, software_changed: bool, cx: &mut Cx) {
        self.save();
        self.record_history(reason);
        self.selection = None;
        // HDL and ROM edits do not invalidate the software debugger or
        // request an unrelated background Ember build.
        if !software_changed {
            cx.notify();
            return;
        }
        // Text changes do not own the debugger. Keep its image, event IDs
        // and memory alive. Source positions refer to the previous revision.
        if self.has_session() && !self.session_edited {
            self.session_edited = true;
            self.marks(cx);
        }
        let idle = if self.live { 800 } else { 1500 };
        self.pending = Some(Instant::now() + Duration::from_millis(idle));
        cx.notify();
    }
    fn has_session(&self) -> bool {
        self.paused
            || matches!(
                self.job,
                Some("run" | "continue" | "debug" | "step" | "over" | "into" | "out")
            )
    }
    fn current(&self) -> Option<&Entity<EditorState>> {
        self.editors.get(&self.project.active)
    }
    fn open(&mut self, path: &str, at: Option<&Location>, w: &mut Window, cx: &mut Cx) {
        self.inspector_expanded = false;
        self.explorer_expanded = false;
        self.open_tab(path, at, true, w, cx);
    }
    // A peer rename or an agent creating a file must leave focus in the
    // current input (especially the chat composer or a credential field).
    fn open_background(&mut self, path: &str, w: &mut Window, cx: &mut Cx) {
        let focus = self
            .editors
            .values()
            .any(|ed| ed.focus_handle(cx).is_focused(w));
        self.open_tab(path, None, focus, w, cx);
    }
    fn open_tab(
        &mut self,
        path: &str,
        at: Option<&Location>,
        focus: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if path.is_empty() {
            if focus {
                self.focus.focus(w, cx);
            }
            return;
        }
        let ed = if path == LISTING {
            self.live = true;
            self.listing.clone()
        } else {
            let Some(text) = self
                .project
                .files
                .get(path)
                .or_else(|| self.references.get(path))
            else {
                self.status = format!("Source unavailable for {path}");
                return;
            };
            if !self.editors.contains_key(path) {
                let ed = cx.new(|cx| language::editor(path, text, &self.index, w, cx));
                ed.update(cx, |ed, _| {
                    language::set_diagnostics(ed, path, &self.errors)
                });
                let p = path.to_owned();
                cx.subscribe_in(&ed, w, move |s, e, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change)
                        && s.editors.get(&p) == Some(e)
                        && s.project.files.contains_key(&p)
                    {
                        let text = e.read(cx).value().to_string();
                        if s.project.files[&p] != text {
                            s.pending_symbols.insert(p.clone());
                            s.project.files.insert(p.clone(), text);
                            s.workspace_edited("Edit", !project::valid_rtl(&p), cx);
                        }
                    }
                })
                .detach();
                self.editors.insert(path.into(), ed);
            }
            if self.project.active != path
                && (asm(path) || asm(&self.project.active))
                && !self.paused
                && self.job.is_none_or(|job| job == "check")
            {
                self.pending = Some(Instant::now() + Duration::from_millis(150));
            }
            if project::valid_rtl(path) {
                self.last_rtl = path.to_owned();
            } else if ember(path) || asm(path) {
                self.last_software = path.to_owned();
            }
            self.project.active = path.to_owned();
            if !self.project.tabs.contains(&self.project.active) {
                self.project.tabs.push(path.into())
            }
            if let Some(i) = self.project.tabs.iter().position(|p| p == path) {
                self.tab_scroll.scroll_to_item(i)
            }
            self.file_tree.reveal(path, &mut self.collapsed);
            self.editors[path].clone()
        };
        if focus {
            self.panel_expanded = false;
        }
        ed.update(cx, |ed, cx| {
            if let Some(at) = at {
                ed.set_cursor_position(language::position(at), w, cx)
            }
            if focus {
                ed.focus(w, cx);
            }
        });
        self.save();
        cx.notify();
    }
    fn restore_revision(&mut self, path: &str, text: String, w: &mut Window, cx: &mut Cx) {
        self.history.close();
        if let Err(e) = self.apply_revision(path, text, w, cx) {
            self.error(e.to_string());
        }
        cx.notify();
    }
    fn apply_revision(
        &mut self,
        path: &str,
        text: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> anyhow::Result<()> {
        let rtl = project::valid_rtl(path);
        ensure!(
            project::valid(path) && (!rtl || text.len() <= 4 * 1024 * 1024),
            "Invalid file path or size"
        );
        let files = &self.project.files;
        ensure!(
            files.contains_key(path)
                || (files.len() < 1024
                    && (!rtl || files.keys().filter(|p| project::valid_rtl(p)).count() < 300)),
            "Too many files to restore"
        );
        ensure!(
            files.values().map(String::len).sum::<usize>() - files.get(path).map_or(0, String::len)
                + text.len()
                <= 16_000_000,
            "Not enough space to restore this file"
        );
        if !files.contains_key(path) {
            self.project.dirs = self.project.checked_dirs(Some(path), None)?;
            self.project.files.insert(path.into(), String::new());
            self.project.normalize();
        }
        self.open(path, None, w, cx);
        let old = &self.project.files[path];
        let ed = &self.editors[path];
        ensure!(
            ed.read(cx).value().to_string() == *old,
            "The file changed. Reopen history."
        );
        let (start, end, suffix) = selection::changed_span(old, &text);
        ed.update(cx, |ed, cx| {
            ed.begin_undo_group();
            ed.set_selected_range(start..end, cx);
            ed.replace(text[start..text.len() - suffix].to_owned(), w, cx);
            ed.end_undo_group();
        });
        self.project.files.insert(path.into(), text);
        self.pending_symbols.insert(path.into());
        self.workspace_edited("Restore", !rtl, cx);
        self.marks(cx);
        self.status = format!("Restored {path}");
        Ok(())
    }
    fn close_tab(&mut self, path: &str, w: &mut Window, cx: &mut Cx) {
        self.project.tabs.retain(|p| p != path);
        self.editors.remove(path);
        if self.project.active == path {
            self.project.active.clear();
            self.open(
                &self.project.tabs.last().cloned().unwrap_or_default(),
                None,
                w,
                cx,
            );
        }
        self.save();
        cx.notify();
    }
    fn stop(&mut self, cx: &mut Cx) {
        self.release_keyboard();
        self.generation = self.generation.wrapping_add(1);
        self.pending = self.session_edited.then(Instant::now);
        self.session_edited = false;
        if self.job.take().is_some() || self.paused || self.board_active {
            host("stop", "");
            self.status = "Stopped".into();
        }
        self.frame = None;
        self.expanded.clear();
        self.call = 0;
        self.paused = false;
        self.pc = None;
        self.asm_line = None;
        self.marks(cx);
    }
    fn refresh_symbols(&mut self) {
        for p in std::mem::take(&mut self.pending_symbols) {
            if let Some(text) = self.project.files.get(&p) {
                self.index.borrow_mut().add(&p, text);
            }
        }
    }
    fn send(&mut self, action: &'static str, cx: &mut Cx) {
        if matches!(
            self.job,
            Some("run" | "debug" | "step" | "continue" | "over" | "into" | "out")
        ) {
            return;
        }
        self.refresh_symbols();
        if !self.paused || !self.session_edited || matches!(action, "run" | "debug") {
            self.pending = None;
        }
        if !self.paused {
            self.session_edited = false;
        }
        if action != "check" {
            if !matches!(self.panel, Panel::Stack | Panel::Memory | Panel::Devices) || !self.paused
            {
                self.panel = Panel::Output;
            }
        }
        let resume = matches!(action, "continue" | "step" | "over" | "into" | "out") && self.paused;
        let entry = if resume {
            &self.session_entry
        } else if asm(&self.project.active) {
            &self.project.active
        } else {
            &self.project.entry
        };
        if entry.is_empty() {
            self.pending = None;
            if action != "check" {
                self.status = if project::valid_rtl(&self.project.active) {
                    "Open this workspace in Ember desktop to build RTL.".into()
                } else {
                    "Select an entry file".into()
                };
                self.output = self.status.clone();
            }
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let breakpoints: Vec<_> = self
            .project
            .breaks
            .iter()
            .map(|(path, line)| json!({"path":path,"line":line}))
            .collect();
        // Resuming needs only control data. The worker owns the loaded image.
        let mut req = json!({"id":self.generation,"action":action,"entry":entry,"speed":self.speed,"files":{},"breakpoints":breakpoints});
        if !resume {
            let files: BTreeMap<_, _> = self
                .project
                .files
                .iter()
                .filter(|(path, _)| !project::valid_rtl(path))
                .collect();
            req["files"] = json!(files);
        }
        if matches!(action, "run" | "debug") {
            self.session_edited = false;
            self.session_entry = entry.clone();
            self.frame = None;
            self.expanded.clear();
            self.stack_page = None;
            self.highlight = 0..0;
            self.follow_pc = true;
        }
        if !matches!(action, "build" | "check" | "test") {
            self.inspector = true;
            self.frame.get_or_insert_with(Default::default).running = true;
        }
        self.job = Some(action);
        if action != "check" {
            self.status = match action {
                "run" | "continue" => "Running…",
                "test" => "Running tests…",
                "step" | "debug" | "into" | "over" | "out" => "Debugging…",
                _ => "Building…",
            }
            .into();
        }
        host("send", &req.to_string());
        cx.notify();
    }
    fn receive(&mut self, r: Reply, w: &mut Window, cx: &mut Cx) {
        if r.id != self.generation {
            return;
        }
        let job = self.job.take();
        let check = job == Some("check");
        // Do not flash stale diagnostics or navigate to an old program
        // counter when the user has edited since the request was made.
        let current = self.pending.is_none();
        if check && !current {
            return;
        }
        if current {
            if let Some(asm) = r.assembly {
                self.listing.update(cx, |ed, cx| ed.set_value(asm, w, cx));
            } else if !r.ok && matches!(job, Some("check" | "build")) {
                self.listing.update(cx, |ed, cx| ed.set_value("", w, cx));
            }
            self.selection = None;
            self.errors = r
                .diagnostics
                .into_iter()
                .map(|d| (d.at, d.message))
                .collect();
            if !matches!(
                job,
                Some("step" | "continue" | "test" | "into" | "over" | "out")
            ) {
                self.resolved = Some(r.symbols.install(&self.index));
            }
            for (p, e) in &self.editors {
                e.update(cx, |ed, cx| {
                    language::set_diagnostics(ed, p, &self.errors);
                    cx.notify()
                });
            }
        }
        if check && !self.output.is_empty() {
            cx.notify();
            return;
        }
        if matches!(
            job,
            Some("run" | "debug" | "step" | "continue" | "over" | "into" | "out")
        ) {
            self.paused = r.paused;
            self.pc = r.location;
            self.asm_line = r.asm_line;
            self.frame = r.frame.prepare(r.id, r.paused, self.frame.take());
            self.call = 0;
        }
        self.output = r.output;
        self.status = self
            .output
            .lines()
            .next()
            .unwrap_or("Ready")
            .chars()
            .take(130)
            .collect();
        if !check && current && self.panel != Panel::Hidden {
            if !self.errors.is_empty() {
                self.inspector_expanded = false;
                self.panel = Panel::Problems
            } else if self.panel == Panel::Problems {
                self.panel = Panel::Output
            }
        }
        if r.paused
            && !self.session_edited
            && let Some(at) = self.pc.clone()
        {
            // Follow each step in the source without pulling focus out of the inspector.
            self.open_tab(&at.path, Some(&at), !self.inspector_expanded, w, cx)
        }
        self.marks(cx);
        cx.notify();
    }
    fn toggle(&mut self, path: String, line: usize, cx: &mut Cx) {
        let point = (path, line);
        if !self.project.breaks.remove(&point) {
            self.project.breaks.insert(point);
        }
        self.save();
        self.marks(cx);
        cx.notify();
    }
    fn marks(&self, cx: &mut Cx) {
        let mut index = self.index.borrow_mut();
        index.marks.clear();
        for (p, l) in &self.project.breaks {
            let row = l.saturating_sub(1);
            index.marks.entry(p.clone()).or_default().insert(
                row,
                LineDecoration::new(row)
                    .with_gutter_icon(icons::path("circle-filled"), rgb(ui::RED).into()),
            );
        }
        for peer in &self.peers {
            if let Some(ed) = self.editors.get(&peer.path) {
                let text = ed.read(cx).text();
                let offset = text.offset_utf16_to_offset(peer.end);
                let row = text.offset_to_position(offset).line as usize;
                let d = index
                    .marks
                    .entry(peer.path.clone())
                    .or_default()
                    .entry(row)
                    .or_insert_with(|| LineDecoration::new(row));
                *d = d.clone().with_background(rgb(0x3e355f).into());
            }
        }
        if self.paused && !self.session_edited {
            for (p, l) in self
                .pc
                .iter()
                .map(|at| (&*at.path, at.line))
                .chain(self.asm_line.map(|l| (LISTING, l)))
            {
                let row = l.saturating_sub(1);
                let d = index
                    .marks
                    .entry(p.into())
                    .or_default()
                    .entry(row)
                    .or_insert_with(|| LineDecoration::new(row));
                *d = d.clone().with_background(rgb(0x4e4228).into());
            }
        }
        drop(index);
        for e in self.editors.values().chain([&self.listing]) {
            e.update(cx, |_, cx| cx.notify());
        }
    }
    fn poll(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.poll_chat(w, cx) {
            cx.notify();
        }
        if self.board_active {
            self.board_frame(w, cx);
        }
        if self.history_due.is_some_and(|t| Instant::now() >= t) {
            self.flush_history();
        }
        // Symbol completion is local. It shouldn't wait for a compiler pass.
        if !self.pending_symbols.is_empty() {
            self.refresh_symbols();
        }
        if !self.paused && self.job.is_none() && self.pending.is_some_and(|at| Instant::now() >= at)
        {
            self.send("check", cx);
        }
        if let Some(ed) = self.current() {
            let pos = ed.read(cx).cursor_position();
            let next = (pos.line as usize + 1, pos.character as usize + 1);
            if next != (self.source_line, self.source_col) {
                (self.source_line, self.source_col) = next;
                cx.notify();
            }
        }
        self.sync_selection(cx);
        let msg = host("next", "");
        if msg.is_empty() {
            return;
        }
        match serde_json::from_str(&msg) {
            Ok(Message::Progress(r)) => {
                if self.generation == r.id && self.job.is_some() {
                    self.frame = r.frame.prepare(r.id, false, self.frame.take());
                    if let Some(f) = &mut self.frame {
                        f.running = true;
                        f.finished = false;
                    }
                }
            }
            Ok(Message::Board(active)) => {
                self.board_active = active;
                if active && self.panel == Panel::Output {
                    self.panel = Panel::Devices;
                } else if !active {
                    self.clear_board_devices(w);
                    if self.panel == Panel::Devices {
                        self.panel = Panel::Output;
                    }
                }
            }
            Ok(Message::BoardChecked(message)) => {
                if message.is_empty() {
                    self.status = "Board validation passed".into();
                } else {
                    self.error(message);
                }
            }
            Ok(Message::Reveal(path)) => self.open(path.trim_start_matches('/'), None, w, cx),
            Ok(Message::EditHistory(redo)) => self.edit_history(redo, w, cx),
            Ok(Message::HistoryWarning(message)) => self.history.warning = message,
            Ok(Message::Page(page)) => {
                if let Some(frame) = &mut self.frame {
                    frame.accept(page)
                }
            }
            Ok(Message::Result(r)) => self.receive(r, w, cx),
            Ok(Message::Import(mut p)) => {
                p.entry = project::primary(&p.files);
                if !p.entry.is_empty() {
                    p.active = p.entry.clone()
                }
                self.replace_workspace(p, w, cx)
            }
            Ok(Message::Restore(p)) => self.replace_workspace(p, w, cx),
            Ok(Message::Shared(p)) => self.merge_workspace(p, w, cx),
            Ok(Message::Run(true)) => self.act(Action::Run, w, cx),
            Ok(Message::Run(false)) => (),
            Ok(Message::Sharing(label)) => {
                self.share_label = label;
                self.selection = None;
            }
            Ok(Message::Peers(peers)) => {
                self.peers = peers;
                self.marks(cx);
            }
            Ok(Message::Error(e)) => self.error(e),
            Err(e) => self.error(format!("Invalid browser response. {e}")),
        }
        cx.notify();
    }
    fn error(&mut self, message: String) {
        self.status = message.clone();
        self.output = message;
        self.panel = Panel::Output;
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    gpui_platform::single_threaded_web()
        .with_assets(icons::Assets)
        .run(|cx| {
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!("../fonts/DejaVuSans.ttf")),
                    Cow::Borrowed(include_bytes!("../fonts/DejaVuSans-Bold.ttf")),
                    Cow::Borrowed(include_bytes!("../fonts/DejaVuSansMono.ttf")),
                ])
                .expect("bundled fonts");
            gpui_kit::init(cx);
            cx.bind_keys([gpui::KeyBinding::new(
                "ctrl-space",
                gpui_component::input::ShowCompletions,
                Some("Input && mode == editor"),
            )]);
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::update(cx, |theme| {
                theme.font_family = "DejaVu Sans".into();
                theme.mono_font_family = ui::MONO.into();
            });
            preferences::apply(&host("theme", ""), cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |w, cx| {
                cx.new(|cx| Ide::new(w, cx))
            })
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
