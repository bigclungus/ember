#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod chat;
mod commands;
mod devices;
mod display;
mod engine;
mod firmware;
mod folders;
mod hardware;
mod history;
mod icons;
mod inspector;
mod language;
mod local_history;
mod menus;
mod preferences;
mod project;
mod rtl;
mod selection;
mod share;
mod sharing;
mod ui;
mod update;
mod updates;

use anyhow::{Result, anyhow, ensure};
use commands::{Action, Prompt};
use engine::{Command, Engine, Event, Frame, Location, Output, Step};
use gpui::{
    App, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, MouseDownEvent, PathPromptOptions,
    PromptLevel, RenderImage, SharedString, Stateful, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, rgb, rgba, size,
};
use gpui_component::{
    Theme, ThemeMode,
    input::{EditorState, InputEvent, InputState, LineDecoration, RopeExt},
};
use project::{Files, Project, asm, ember};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const LISTING: &str = "<assembly>";
const MANUAL: &str = "docs://Ember";
const MANUAL_TEXT: &str = concat!(
    include_str!("../../README.md"),
    "\n",
    include_str!("../../docs/ide.md"),
    "\n",
    include_str!("../../docs/language.md"),
    "\n",
    include_str!("../../docs/projects.md"),
    "\n",
    include_str!("../../docs/assembly.md"),
    "\n",
    include_str!("../../docs/cpu.md"),
    "\n",
    include_str!("../../docs/hardware.md"),
    "\n",
    include_str!("../../docs/interop.md"),
    "\n\nIcons by Microsoft, VS Code Codicons (https://github.com/microsoft/vscode-codicons), used unmodified under CC BY 4.0.\n",
    include_str!("../../node_modules/@vscode/codicons/LICENSE")
);
const SDK: &str = "docs://sdk.ts";

#[derive(PartialEq, Eq, Clone, Copy)]
enum Panel {
    Output,
    Problems,
    Tests,
    Memory,
    Stack,
    Devices,
    Board,
    Build,
    Share,
    Hidden,
}
// A background check is silent and replaceable. User commands own the
// compiler through their last reply, including the handoff to the debugger.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Idle,
    Check,
    Tests,
    Build,
    Start,
    Prepare,
    Followup,
}

struct Ide {
    // The account lives for the window. Chat buffers and the RTL view are
    // project-specific and can be replaced without starting another login.
    account: Entity<ember_latch::Account>,
    rtl: Option<Entity<ember_latch::Latch>>,
    rtl_root: std::path::PathBuf,
    rtl_search: std::collections::BTreeMap<String, String>,
    rtl_active: bool,
    rtl_message: Option<String>,
    rtl_tab: Option<(usize, String)>,
    flash: Option<firmware::Flash>,
    project: Project,
    history: history::History,
    history_store: local_history::Store,
    folders: folders::FolderSync,
    references: Files,
    editors: BTreeMap<String, Entity<EditorState>>,
    index: language::Shared,
    pending_symbols: BTreeSet<String>,
    listing: Entity<EditorState>,
    live: bool,
    source_line: usize,
    source_col: usize,
    asm_line: usize,
    engine: Engine,
    output: Option<Arc<Output>>,
    frame: Option<Frame>,
    pending: Option<Instant>,
    persist: Option<Instant>,
    status: String,
    logs: VecDeque<String>,
    tests: ui::testing::TestPanel,
    panel: Panel,
    file_tree: ui::FileTree,
    tab_scroll: gpui::ScrollHandle,
    previous_panel: Panel,
    hardware_ui: devices::HardwareUi,
    activity_bar: bool,
    explorer: bool,
    inspector: bool,
    chat_open: bool,
    expanded: BTreeMap<String, usize>,
    collapsed: BTreeSet<String>,
    call: usize,
    memory: u32,
    unit: u32,
    format: usize,
    highlight: std::ops::Range<u32>,
    stage: usize,
    page: usize,
    query: Entity<InputState>,
    prompt: Option<Prompt>,
    prefs: preferences::Preferences,
    choice: usize,
    palette_scroll: gpui::ScrollHandle,
    update: Option<update::Update>,
    installing: bool,
    package_command: Option<String>,
    images: BTreeMap<usize, Arc<RenderImage>>,
    sound: display::Sound,
    muted: bool,
    keyboard: Option<usize>,
    focus: FocusHandle,
    pressed: BTreeSet<u32>,
    session: Option<share::Session>,
    name: String,
    peers: Vec<share::Peer>,
    share_status: String,
    chat: chat::Chat,
    confirm_close: bool,
    changed: bool,
    work: Work,
    stack_page: Option<u32>,
    follow_pc: bool,
    drawing: bool,
    dragging: Option<ui::Divider>,
    explorer_width: f32,
    cpu_width: f32,
    chat_width: f32,
    panel_height: Option<f32>,
}
type Cx<'a> = Context<'a, Ide>;
impl Ide {
    fn new(recovery: Option<update::handoff::Recovery>, w: &mut Window, cx: &mut Cx) -> Self {
        let mut args = std::env::args_os().skip(1);
        let project = if let Some(report) = &recovery {
            report.resume.open()
        } else {
            match args.next() {
                Some(flag) if flag == "--workspace" => {
                    Project::load(&args.next().unwrap_or_default().to_string_lossy())
                }
                Some(path) => Project::open(std::path::Path::new(&path)),
                None => Project::load(Project::DEFAULT_NAME),
            }
        };
        let (project, status) = match project {
            Ok(p) => (p, "Ready".to_string()),
            Err(e) => (
                Project {
                    guest: true,
                    ..Default::default()
                },
                e.to_string(),
            ),
        };
        let mut ide = Self::with_project(project, status, w, cx);
        if let Some(report) = recovery {
            ide.error(report.error);
            if let Some(command) = report.manual {
                ide.package_command = Some(command.clone());
                ide.log(format!("Manual installation is available. Review this command before running it.\n{command}"));
            }
        }
        ide
    }
    fn with_project(project: Project, status: String, w: &mut Window, cx: &mut Cx) -> Self {
        let account = cx.new(ember_latch::Account::new);
        cx.observe_in(&account, w, |s, _, w, cx| {
            s.sync_account(w, cx);
            cx.notify();
        })
        .detach();
        let index = Rc::new(RefCell::new(language::Index::default()));
        let listing = cx.new(|cx| language::editor(LISTING, "", &index, w, cx));
        let query = cx.new(|cx| InputState::new(w, cx));
        // The window capture handler owns Enter. A second PressEnter handler
        // would also submit any prompt the selected command just opened.
        cx.subscribe_in(&query, w, |s, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                s.select_choice(0);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let mut s = Self {
            account,
            project,
            history: Default::default(),
            history_store: Default::default(),
            folders: Default::default(),
            references: Files::new(),
            editors: BTreeMap::new(),
            index,
            pending_symbols: BTreeSet::new(),
            listing,
            live: false,
            source_line: 0,
            source_col: 0,
            asm_line: 0,
            engine: Engine::new(),
            output: None,
            frame: None,
            pending: None,
            persist: None,
            status,
            logs: VecDeque::new(),
            tests: Default::default(),
            panel: Panel::Output,
            file_tree: Default::default(),
            tab_scroll: gpui::ScrollHandle::new(),
            rtl: None,
            rtl_root: Default::default(),
            rtl_search: Default::default(),
            rtl_active: false,
            rtl_message: None,
            rtl_tab: None,
            flash: None,
            previous_panel: Panel::Output,
            hardware_ui: Default::default(),
            activity_bar: preferences::activity_bar(),
            explorer: true,
            inspector: true,
            chat_open: false,
            expanded: BTreeMap::new(),
            collapsed: BTreeSet::from(["std:/".to_owned()]),
            call: 0,
            memory: 0,
            unit: 4,
            format: 0,
            highlight: 0..0,
            stage: 0,
            page: 0,
            query,
            prompt: None,
            prefs: preferences::Preferences::default(),
            choice: 0,
            palette_scroll: Default::default(),
            update: None,
            installing: false,
            package_command: None,
            images: BTreeMap::new(),
            sound: Default::default(),
            muted: true,
            keyboard: None,
            focus: cx.focus_handle(),
            pressed: BTreeSet::new(),
            session: None,
            name: "Guest".into(),
            peers: vec![],
            share_status: String::new(),
            chat: chat::Chat::new(w, cx),
            confirm_close: false,
            stack_page: None,
            follow_pc: false,
            changed: true,
            work: Work::Idle,
            drawing: false,
            dragging: None,
            explorer_width: 216.,
            cpu_width: 266.,
            chat_width: 370.,
            panel_height: None,
        };
        s.initialize(w, cx);
        if !cfg!(test) {
            s.check_update(false, cx);
        }
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            weak.update(cx, |s, cx| s.close_window(w, cx))
                .unwrap_or(true)
        });
        cx.spawn_in(w, async move |this, cx| {
            let mut delay = 40;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                let Ok(Ok(ms)) = cx.update(|w, cx| this.update(cx, |s, cx| s.poll(w, cx))) else {
                    break;
                };
                delay = ms;
            }
        })
        .detach();
        s
    }
    fn initialize(&mut self, w: &mut Window, cx: &mut Cx) {
        self.load_history();
        self.watch_folder(w, cx);
        for name in [MANUAL, SDK] {
            self.references.insert(
                name.into(),
                if name == SDK {
                    include_str!("../../web/sdk.ts")
                } else {
                    MANUAL_TEXT
                }
                .into(),
            );
        }
        for &(path, text) in project::STD {
            self.references.insert(path.into(), text.into());
        }
        for (p, t) in self.project.files.iter().chain(&self.references) {
            self.index.borrow_mut().add(p, t);
        }
        if self.project.files.is_empty() {
            self.inspector = false;
            self.panel = Panel::Hidden;
            self.previous_panel = Panel::Output;
            w.set_window_title(&format!("{}   ·   Ember", self.project.name));
        }
        self.open(&self.project.active.clone(), None, w, cx);
        if self.project.files.is_empty() && !self.project.rtl_files.is_empty() {
            self.act(Action::Rtl, w, cx);
        }
        self.breakpoints(cx);
        if !self.project.guest && self.should_check_entry() {
            self.pending = Some(Instant::now());
        }
    }
    fn replace(&mut self, p: Project, w: &mut Window, cx: &mut Cx) {
        self.cancel_firmware(cx);
        if let Some(rtl) = self.rtl.take() {
            rtl.update(cx, |s, c| {
                s.cancel_flash(c);
                s.remember()
            });
        }
        self.rtl_active = false;
        self.rtl_message = None;
        self.flush_history();
        self.release_keyboard();
        self.clear_frame(w);
        self.engine = Engine::new();
        self.drawing = false;
        if self.project.files.is_empty() && !p.files.is_empty() {
            self.inspector = true;
        }
        self.project = p;
        self.editors.clear();
        self.references.clear();
        *self.index.borrow_mut() = Default::default();
        self.pending_symbols.clear();
        self.page = 0;
        self.output = None;
        self.listing.update(cx, |ed, cx| ed.set_value("", w, cx));
        self.session = None;
        self.peers.clear();
        self.share_status.clear();
        self.chat = chat::Chat::new(w, cx);
        self.chat_open = false;
        self.logs.clear();
        self.tests = Default::default();
        self.expanded.clear();
        self.file_tree = Default::default();
        self.collapsed = BTreeSet::from(["std:/".to_owned()]);
        self.call = 0;
        self.memory = 0;
        self.status = "Ready".into();
        self.live = false;
        self.changed = true;
        self.pending = None;
        self.persist = None;
        self.work = Work::Idle;
        self.panel = Panel::Output;
        self.hardware_ui = Default::default();
        self.initialize(w, cx);
    }
    fn log(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        self.status = msg
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(180)
            .collect();
        self.logs.push_front(msg);
        self.logs.truncate(200);
    }
    fn error(&mut self, msg: impl ToString) {
        if self.rtl_active {
            self.rtl_message = Some(msg.to_string());
        }
        self.log(msg.to_string());
        self.panel = Panel::Output;
    }
    fn current(&self) -> Option<&Entity<EditorState>> {
        self.editors.get(&self.project.active)
    }
    fn focused(&self, w: &Window, cx: &App) -> Option<(String, Entity<EditorState>)> {
        if self.live && self.listing.focus_handle(cx).is_focused(w) {
            Some((LISTING.into(), self.listing.clone()))
        } else {
            Some((self.project.active.clone(), self.current()?.clone()))
        }
    }
    fn open(&mut self, path: &str, at: Option<&Location>, w: &mut Window, cx: &mut Cx) {
        if self.project.rtl_files.contains(path) {
            if let Err(e) = self.open_hdl(path, false, at.map(|loc| loc.line), w, cx) {
                self.rtl_notice(e, cx);
            }
            return;
        }
        self.leave_rtl(w, cx);
        let ed = if path == LISTING {
            if !self.live
                && let Some(out) = &self.output
            {
                self.listing
                    .update(cx, |ed, cx| ed.set_value(out.assembly.clone(), w, cx));
            }
            self.live = true;
            self.listing.clone()
        } else {
            let Some(text) = self
                .project
                .files
                .get(path)
                .or_else(|| self.references.get(path))
            else {
                self.focus.focus(w, cx);
                return;
            };
            let name = path.to_owned();
            if !self.editors.contains_key(path) {
                let ed = cx.new(|cx| language::editor(path, text, &self.index, w, cx));
                if let Some(out) = &self.output {
                    ed.update(cx, |ed, _| language::diagnostics(ed, path, out));
                }
                let p = name.clone();
                cx.subscribe_in(&ed, w, move |s, e, event: &InputEvent, w, cx| {
                    if matches!(event, InputEvent::Change)
                        && s.project.files.contains_key(&p)
                        && s.editors.get(&p) == Some(e)
                    {
                        let text = e.read(cx).value().to_string();
                        if s.project.files.get(&p) != Some(&text) {
                            s.project.files.insert(p.clone(), text);
                            s.pending_symbols.insert(p.clone());
                            s.modified(w, cx);
                        }
                    }
                })
                .detach();
                self.editors.insert(name.clone(), ed);
            }
            if !self.project.tabs.contains(&name) {
                self.project.tabs.push(name.clone());
            }
            let changed = asm(path) || asm(&self.project.active);
            let switch_target = changed && self.project.active != name && at.is_none();
            if let Some(i) = self.project.tabs.iter().position(|tab| tab == &name) {
                self.tab_scroll.scroll_to_item(i);
            }
            self.file_tree.reveal(&name, &mut self.collapsed);
            self.project.active = name;
            if switch_target {
                self.source_changed();
            }
            self.source_line = 0;
            w.set_window_title(&format!("{}   ·   {}   ·   Ember", path, self.project.name));
            self.editors[path].clone()
        };
        ed.update(cx, |ed, cx| {
            if let Some(at) = at {
                ed.set_cursor_position(language::position(at), w, cx)
            } else {
                ed.focus(w, cx)
            }
        });
        cx.notify();
    }
    fn invalidate(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.frame.is_some() || self.work != Work::Idle {
            self.engine.send(Command::Stop);
            self.release_keyboard();
            self.clear_frame(w);
            self.work = Work::Idle;
            self.marks(cx);
        }
        self.changed = true;
    }
    // Let a new file stay blank until the first edit. An explicit Build
    // still runs, and clearing previously compiled source invalidates it.
    fn build_target(&self) -> &str {
        if asm(&self.project.active) {
            &self.project.active
        } else {
            &self.project.entry
        }
    }
    fn should_check_entry(&self) -> bool {
        self.project
            .files
            .get(self.build_target())
            .is_some_and(|t| self.output.is_some() || !t.trim().is_empty())
    }
    fn busy(&self) -> bool {
        !matches!(self.work, Work::Idle | Work::Check)
    }
    fn debugging(&self) -> bool {
        self.work == Work::Start || self.frame.as_ref().is_some_and(|f| !f.finished)
    }
    fn source_changed(&mut self) {
        self.tests.stale = true;
        // Keep the CPU, breakpoints, hardware and source map on the image
        // that actually started. Continue and Step still use that image.
        self.changed = true;
        self.pending = (!self.debugging()
            && self.session.is_none()
            && !self.project.guest
            && self.should_check_entry())
        .then(|| Instant::now() + Duration::from_millis(if self.live { 800 } else { 1500 }));
    }
    fn modified(&mut self, _w: &mut Window, cx: &mut Cx) {
        self.modified_by("Edit", cx);
    }
    fn modified_by(&mut self, reason: &str, cx: &mut Cx) {
        self.cancel_firmware(cx);
        self.record_history(reason);
        let hide_location = !self.changed && self.frame.is_some();
        self.source_changed();
        if hide_location {
            self.marks(cx);
        }
        self.persist = Some(Instant::now() + Duration::from_millis(600));
        if let Some(session) = &mut self.session {
            if let Err(e) = session.sync(&self.project.files, &self.project.entry) {
                self.error(e);
            }
        }
        if !self.debugging() && !self.busy() {
            self.status = "Edited".into();
        }
        cx.notify();
    }
    fn put(&mut self, p: String, t: String, w: &mut Window, cx: &mut Cx) {
        if let Some(ed) = self.editors.get(&p) {
            ed.update(cx, |ed, cx| {
                let range = ed.selected_range();
                ed.set_value(t.clone(), w, cx);
                if range.end <= t.len()
                    && t.is_char_boundary(range.start)
                    && t.is_char_boundary(range.end)
                {
                    ed.set_selected_range(range, cx);
                }
            });
        }
        self.index.borrow_mut().add(&p, &t);
        self.pending_symbols.remove(&p);
        self.project.files.insert(p, t);
    }
    fn build(&mut self, step: Option<Step>, cx: &mut Cx) {
        let work = if step.is_some() {
            Work::Start
        } else {
            Work::Build
        };
        self.compile(self.build_target().to_owned(), step, work, cx);
    }
    fn check(&mut self, cx: &mut Cx) {
        if self.debugging() || self.session.is_some() || self.project.guest {
            self.pending = None;
            return;
        }
        if self.work != Work::Idle {
            return;
        }
        self.compile(self.build_target().to_owned(), None, Work::Check, cx);
    }
    fn project_command(&mut self, command: Command, cx: &mut Cx) -> Result<()> {
        ensure!(
            ember(&self.project.entry),
            "Select an Ember entry file first"
        );
        self.compile(self.project.entry.clone(), None, Work::Prepare, cx);
        self.engine.send(command);
        Ok(())
    }
    // Reuse the edit debounce. Guests and empty buffers do not always trigger
    // a build, and unchanged open tabs do not need to be lexed again.
    fn refresh_symbols(&mut self) {
        for path in std::mem::take(&mut self.pending_symbols) {
            if let Some(text) = self.project.files.get(&path) {
                self.index.borrow_mut().add(&path, text);
            }
        }
    }
    fn compile(&mut self, entry: String, step: Option<Step>, work: Work, cx: &mut Cx) {
        self.pending = None;
        self.refresh_symbols();
        if entry.is_empty() {
            if work != Work::Check {
                self.status = "Select an entry file".into();
            }
            return;
        }
        if !self.debugging() {
            self.changed = false;
        }
        self.work = work;
        if work != Work::Check {
            self.status = "Building…".into();
        }
        self.engine.send(Command::Build {
            files: self.project.files.clone(),
            entry,
            run: step,
        });
        cx.notify();
    }
    fn breakpoints(&self, cx: &mut Cx) {
        self.engine
            .send(Command::Breakpoints(self.project.breaks.clone()));
        self.marks(cx);
    }
    fn marks(&self, cx: &mut Cx) {
        let mut index = self.index.borrow_mut();
        let marks = &mut index.marks;
        marks.clear();
        let mut mark =
            |p: &str, line: usize, bg: Option<u32>, icon: Option<(&'static str, u32)>| {
                let row = line.saturating_sub(1);
                let map = marks.entry(p.into()).or_default();
                let mut d = map.remove(&row).unwrap_or_else(|| LineDecoration::new(row));
                if let Some(bg) = bg {
                    d = d.with_background(rgb(bg).into());
                }
                if let Some((path, color)) = icon {
                    d = d.with_gutter_icon(path, rgb(color).into());
                }
                map.insert(row, d);
            };
        if self.live
            && !self.changed
            && let Some(out) = &self.output
        {
            for (i, loc) in out.lines.iter().enumerate() {
                if let Some(at) = loc
                    && at.path == self.project.active
                    && at.line == self.source_line
                {
                    mark(LISTING, i + 1, Some(0x23464b), None);
                }
            }
            if let Some(Some(loc)) = out.lines.get(self.asm_line.wrapping_sub(1)) {
                mark(&loc.path, loc.line, Some(0x23464b), None);
            }
        }
        for peer in &self.peers {
            if let Some(ed) = self.editors.get(&peer.path) {
                let ed = ed.read(cx);
                let text = ed.text();
                mark(
                    &peer.path,
                    text.offset_to_position(text.offset_utf16_to_offset(peer.offset))
                        .line as usize
                        + 1,
                    Some(0x3e355f),
                    None,
                );
            }
        }
        for (p, line) in &self.project.breaks {
            mark(
                p,
                *line,
                None,
                Some((icons::path("debug-breakpoint"), 0xff756e)),
            );
        }
        if !self.changed
            && let Some(f) = &self.frame
            && !f.running
        {
            let icon = Some((icons::path("arrow-right"), 0xffc271));
            if let Some(l) = &f.location {
                mark(&l.path, l.line, Some(0x4e4228), icon);
            }
            if let Some(line) = f.asm_line {
                mark(LISTING, line, Some(0x4e4228), icon);
            }
        }
        drop(index);
        for ed in self.editors.values().chain([&self.listing]) {
            ed.update(cx, |_, cx| cx.notify());
        }
    }
    fn clear_frame(&mut self, w: &mut Window) {
        self.frame = None;
        self.stack_page = None;
        self.follow_pc = false;
        self.sound.update(&[], true);
        for (_, im) in std::mem::take(&mut self.images) {
            let _ = w.drop_image(im);
        }
    }
    fn receive(&mut self, event: Event, w: &mut Window, cx: &mut Cx) {
        match event {
            Event::Built(out) => {
                let quiet = self.work == Work::Check;
                self.work = match self.work {
                    Work::Start if out.build.program.is_some() => Work::Start,
                    Work::Prepare => Work::Followup,
                    _ => Work::Idle,
                };
                // A slow dependency fetch may have finished after more edits.
                if quiet && self.changed {
                    return;
                }
                if !quiet {
                    self.status = if out.diagnostics.is_empty() {
                        format!("Built {}", out.entry)
                    } else {
                        self.panel = Panel::Problems;
                        match out.diagnostics.len() {
                            1 => "1 problem".into(),
                            n => format!("{n} problems"),
                        }
                    };
                }
                for (path, ed) in &self.editors {
                    ed.update(cx, |ed, cx| {
                        language::diagnostics(ed, path, &out);
                        cx.notify()
                    });
                }
                if self.live {
                    self.listing
                        .update(cx, |ed, cx| ed.set_value(out.assembly.clone(), w, cx));
                }
                self.page = 0;
                self.index.borrow_mut().output = Arc::downgrade(&out);
                self.output = Some(out);
                self.marks(cx);
            }
            Event::Files(files) => {
                for (path, text) in files {
                    if path.starts_with("https://") {
                        self.index.borrow_mut().add(&path, &text);
                        if self.references.get(&path) != Some(&text)
                            && let Some(editor) = self.editors.get(&path)
                        {
                            editor.update(cx, |ed, cx| ed.set_value(text.clone(), w, cx));
                        }
                        self.references.insert(path, text);
                    } else if project::valid(&path)
                        && path.ends_with("ember.lock")
                        && !(self.work == Work::Check && self.changed)
                        && self.project.files.get(&path) != Some(&text)
                    {
                        self.put(path, text, w, cx);
                        self.record_history("Dependencies");
                        self.persist = Some(Instant::now());
                    }
                }
            }
            Event::Frame(mut frame) => {
                if self.work == Work::Start {
                    self.work = Work::Idle;
                }
                self.status = frame.status.clone();
                for (_, im) in std::mem::take(&mut self.images) {
                    let _ = w.drop_image(im);
                }
                if self.panel == Panel::Devices || !frame.running {
                    for pic in frame.pictures.drain(..) {
                        let index = pic.index;
                        if let Some(im) = display::image(pic) {
                            self.images.insert(index, im);
                        }
                    }
                }
                self.sound.update(
                    frame.hardware["devices"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    self.muted || !frame.running,
                );
                if !frame.running {
                    self.call = 0;
                    self.log(format!(
                        "{}  ·  PC 0x{:05X}  ·  {} cycles",
                        frame.status, frame.pc, frame.cycles
                    ));
                    if let Some(loc) = &frame.location
                        && !self.changed
                        && !self.rtl_active
                        && self.keyboard.is_none()
                        && self.prompt.is_none()
                        && !self.prefs.visible
                        && !self.chat_open
                    {
                        self.open(&loc.path, Some(loc), w, cx);
                    }
                }
                let redraw = !frame.running || self.frame.as_ref().is_none_or(|old| !old.running);
                let finished =
                    frame.finished && self.frame.as_ref().is_none_or(|old| !old.finished);
                self.frame = Some(frame);
                if finished && self.changed {
                    self.source_changed();
                }
                if redraw {
                    self.marks(cx);
                }
            }
            Event::Tests(results) => {
                self.work = Work::Idle;
                self.log(results.log());
                self.tests.finish(results);
            }
            Event::Message(m) => {
                self.work = Work::Idle;
                self.log(m);
            }
            Event::SimulationError(m) => {
                if self.work == Work::Start {
                    self.work = Work::Idle;
                }
                self.release_keyboard();
                self.clear_frame(w);
                self.marks(cx);
                self.error(m);
            }
            Event::Error(m) if self.work == Work::Tests => {
                self.work = Work::Idle;
                self.log(&m);
                self.tests.error = Some(m);
            }
            Event::Error(m) => {
                let quiet = self.work == Work::Check;
                self.work = Work::Idle;
                if !quiet {
                    self.error(m);
                } else if !self.changed && self.logs.front() != Some(&m) {
                    self.log(m);
                }
                self.changed = true;
            }
        }
        cx.notify();
    }
    fn poll(&mut self, w: &mut Window, cx: &mut Cx) -> u64 {
        if self.drawing != (self.panel == Panel::Devices) {
            self.drawing = !self.drawing;
            self.engine.send(Command::RenderDevices(self.drawing));
        }
        let now = Instant::now();
        self.poll_folder(now, w, cx);
        let save = self.persist.is_some_and(|t| now >= t);
        let compile = self.pending.is_some_and(|t| now >= t);
        if (save || compile) && !self.pending_symbols.is_empty() {
            self.refresh_symbols();
            cx.notify();
        }
        if save {
            self.persist = None;
            self.flush_history();
            if let Err(e) = self.project.autosave() {
                self.error(e);
                cx.notify();
            }
        }
        for _ in 0..6 {
            if let Some(event) = self.engine.poll() {
                self.receive(event, w, cx);
            } else {
                break;
            }
        }
        if self.pending.is_some_and(|t| now >= t) {
            self.check(cx);
        }
        self.poll_share(w, cx);
        self.poll_flash(w, cx);
        if self.poll_chat(w, cx) {
            cx.notify();
        }
        if let Some(ed) = self.current() {
            let editor = ed.read(cx);
            let cursor = editor.cursor_position();
            let line = cursor.line as usize + 1;
            let column = cursor.character as usize + 1;
            if self.source_col != column {
                self.source_col = column;
                cx.notify();
            }
            let asm_line = if self.live {
                self.listing.read(cx).cursor_position().line as usize + 1
            } else {
                0
            };
            if line != self.source_line || self.asm_line != asm_line {
                self.source_line = line;
                self.asm_line = asm_line;
                if self.live {
                    if !self.changed
                        && let Some(out) = &self.output
                    {
                        if self.listing.focus_handle(cx).is_focused(w) {
                            if let Some(Some(at)) = out.lines.get(asm_line.saturating_sub(1)) {
                                let at = at.clone();
                                if at.path != self.project.active {
                                    self.open(&at.path, Some(&at), w, cx);
                                    self.listing.focus_handle(cx).focus(w, cx);
                                } else if let Some(ed) = self.current() {
                                    reveal(ed, at.line, cx);
                                }
                            }
                        } else if let Some(row) = out.lines.iter().position(|l| {
                            l.as_ref()
                                .is_some_and(|l| l.path == self.project.active && l.line == line)
                        }) {
                            reveal(&self.listing, row + 1, cx);
                        }
                    }
                    self.marks(cx);
                }
                cx.notify();
            }
        }
        if self.frame.as_ref().is_some_and(|f| f.running) {
            16
        } else if self.work != Work::Idle || self.pending.is_some() {
            45
        } else {
            110
        }
    }
}
fn reveal(editor: &Entity<EditorState>, line: usize, cx: &mut Cx) {
    let row = line.saturating_sub(1);
    if editor
        .read(cx)
        .visible_row_range()
        .is_none_or(|range| !range.contains(&row))
    {
        editor.update(cx, |ed, cx| {
            ed.set_scroll_y_f64(-21. * row.saturating_sub(3) as f64, cx)
        });
    }
}
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--pi-license")
    {
        print!("{}", include_str!("../assets/pi-rs-LICENSE"));
        return;
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--check-icons")
    {
        icons::check().expect("Packaged icon check");
        return;
    }
    if matches!(
        std::env::args_os()
            .nth(1)
            .as_deref()
            .and_then(|s| s.to_str()),
        Some("--version" | "-V")
    ) {
        println!("ember-ide {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let recovery = update::handoff::startup();
    gpui_kit::application()
        .with_assets(icons::Assets)
        .run(move |cx| {
            #[cfg(target_os = "linux")]
            cx.set_app_identity("us.clung.ember.ide", "Ember");
            gpui_kit::init(cx);
            cx.bind_keys([gpui::KeyBinding::new(
                "ctrl-space",
                gpui_component::input::ShowCompletions,
                Some("Input && mode == editor"),
            )]);
            menus::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            preferences::initialize(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    ember_latch::clear_cache();
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1410.), px(900.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    #[cfg(target_os = "linux")]
                    app_id: Some("us.clung.ember.ide".into()),
                    #[cfg(target_os = "linux")]
                    icon: image::load_from_memory(include_bytes!("../assets/ember-app.png"))
                        .ok()
                        .map(|i| Arc::new(i.to_rgba8())),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(950.), px(590.))),
                    titlebar: Some(gpui::TitlebarOptions {
                        traffic_light_position: Some(gpui::point(px(12.), px(16.))),
                        ..gpui_component::TitleBar::title_bar_options()
                    }),
                    #[cfg(target_os = "linux")]
                    window_decorations: Some(gpui::WindowDecorations::Client),
                    #[cfg(target_os = "linux")]
                    window_background: gpui::WindowBackgroundAppearance::Transparent,
                    ..gpui_component::TitleBar::window_options()
                },
                cx,
                move |w, cx| cx.new(|cx| Ide::new(recovery, w, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn empty_workspace_has_no_scheduled_build_and_accepts_first_file(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|window, cx| {
        let mut project = Project::from_files("Blank", Files::new());
        project.guest = true;
        Ide::with_project(project, "Ready".into(), window, cx)
    });
    cx.read(|cx| {
        let s = ide.read(cx);
        assert!(s.current().is_none() && s.pending.is_none() && s.output.is_none());
        assert!(s.project.tabs.is_empty() && s.panel == Panel::Hidden && !s.inspector);
    });
    cx.simulate_keystrokes("f1");
    cx.simulate_input("New workspace");
    cx.simulate_keystrokes("enter");
    cx.read(|cx| assert!(ide.read(cx).prompt == Some(Prompt::NewWorkspace)));
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("ctrl-n");
    cx.simulate_input("first.mbr");
    cx.simulate_keystrokes("enter");
    cx.read(|cx| {
        let p = &ide.read(cx).project;
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.entry, "first.mbr");
        assert_eq!(p.active, p.entry);
        assert!(ide.read(cx).pending.is_none());
    });
}
#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn editing_and_navigation(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|window, cx| {
        let mut project = Project::from_files(
            "Test",
            [
                ("main.mbr".to_owned(), "fn main() {}".to_owned()),
                ("second.mbr".to_owned(), "fn second() = 2".to_owned()),
            ]
            .into(),
        );
        project.guest = true;
        Ide::with_project(project, "Ready".into(), window, cx)
    });
    cx.simulate_keystrokes("f9");
    cx.read(|cx| {
        assert!(
            ide.read(cx)
                .project
                .breaks
                .contains(&("main.mbr".to_owned(), 1))
        );
        let index = ide.read(cx).index.borrow();
        let mark = &index.marks["main.mbr"][&0];
        assert_eq!(mark.background(), None);
        assert_eq!(
            mark.gutter_icon().unwrap().0.as_ref(),
            icons::path("debug-breakpoint")
        );
    });
    cx.simulate_keystrokes("f9");
    cx.read(|cx| assert!(ide.read(cx).project.breaks.is_empty()));
    cx.simulate_keystrokes("ctrl-p");
    cx.simulate_input("second");
    cx.simulate_keystrokes("enter");
    cx.read(|cx| assert_eq!(ide.read(cx).project.active, "second.mbr"));
    cx.simulate_keystrokes("ctrl-j");
    cx.read(|cx| assert!(ide.read(cx).panel == Panel::Hidden));
    cx.simulate_keystrokes("ctrl-j");
    cx.read(|cx| assert!(ide.read(cx).panel == Panel::Output));
    cx.simulate_input("// edited ");
    cx.read(|cx| assert!(ide.read(cx).project.files["second.mbr"].contains("// edited ")));
    for panel in [
        Panel::Output,
        Panel::Problems,
        Panel::Tests,
        Panel::Share,
        Panel::Stack,
        Panel::Memory,
        Panel::Board,
        Panel::Devices,
        Panel::Build,
    ] {
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                s.panel = panel;
                cx.notify();
            });
            w.refresh();
            w.draw(cx).clear(cx);
        });
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn typing_keeps_the_loaded_program_and_checks_quietly_after_stop(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.asm"), "again: jmp again").unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, cx)
    });
    let wait = |cx: &mut gpui::VisualTestContext, ready: fn(&Ide) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let done = cx.update(|w, cx| {
                ide.update(cx, |s, cx| {
                    s.poll(w, cx);
                    assert!(Instant::now() < end, "{}", s.status);
                    ready(s)
                })
            });
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.engine.send(Command::Speed(1000));
            s.act(Action::Run, w, cx);
            // Even an edit between the command and the very first frame
            // must leave the load intact.
            s.modified(w, cx);
            assert!(s.work == Work::Start && s.pending.is_none());
        })
    });
    wait(cx, |s| s.frame.as_ref().is_some_and(|f| f.running));
    cx.simulate_input("bad instruction ");
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            assert!(s.project.files["main.asm"].contains("bad instruction"));
            assert!(s.frame.as_ref().unwrap().running && s.pending.is_none());
            assert!(s.changed && s.work == Work::Idle);
            s.act(Action::Pause, w, cx);
        })
    });
    wait(cx, |s| s.frame.as_ref().is_some_and(|f| !f.running));
    cx.simulate_input("more ");
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            assert!(s.frame.is_some() && s.pending.is_none());
            s.act(Action::Run, w, cx);
        })
    });
    wait(cx, |s| s.frame.as_ref().is_some_and(|f| f.running));
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.act(Action::Stop, w, cx);
            s.panel = Panel::Memory;
        })
    });
    let start = Instant::now();
    cx.simulate_input("edited ");
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            assert!(s.pending.unwrap() >= start + Duration::from_millis(1500));
            s.pending = Some(Instant::now());
            s.poll(w, cx);
            assert!(s.work == Work::Check && !s.busy());
            assert_eq!(s.status, "Edited");
        })
    });
    wait(cx, |s| s.work == Work::Idle);
    cx.read(|cx| {
        let s = ide.read(cx);
        assert!(!s.output.as_ref().unwrap().diagnostics.is_empty());
        assert!(s.panel == Panel::Memory && s.frame.is_none());
        assert_eq!(s.status, "Edited");
    });
    // Explicit commands still surface problems immediately.
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.act(Action::Build, w, cx);
            assert!(s.busy() && s.panel == Panel::Problems);
        })
    });
    wait(cx, |s| s.work == Work::Idle);
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn run_starter_and_inspect_real_frames(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|window, cx| {
        let mut files = hardware::starter();
        files.insert("main.mbr".into(), project::WELCOME.into());
        let mut p = Project::from_files("Test", files);
        p.guest = true;
        Ide::with_project(p, "Ready".into(), window, cx)
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.act(Action::Split, w, cx);
            s.act(Action::Debug, w, cx);
        })
    });
    for finished in [false, true] {
        if finished {
            cx.simulate_keystrokes("f5");
        }
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            let ready = cx.update(|w, cx| {
                ide.update(cx, |s, cx| {
                    s.poll(w, cx);
                    assert!(Instant::now() < end, "{}", s.status);
                    s.frame
                        .as_ref()
                        .is_some_and(|f| !f.running && f.finished == finished)
                })
            });
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        for panel in [
            Panel::Stack,
            Panel::Memory,
            Panel::Board,
            Panel::Devices,
            Panel::Build,
        ] {
            cx.update(|w, cx| {
                ide.update(cx, |s, cx| {
                    s.panel = panel;
                    if panel == Panel::Memory {
                        s.jump_address("0x100").unwrap();
                    }
                    cx.notify();
                });
                w.refresh();
                w.draw(cx).clear(cx);
            });
        }
    }
    cx.read(|cx| {
        assert_eq!(
            ide.read(cx).frame.as_ref().unwrap().hardware["devices"][2]["regs"]["pins"],
            1
        )
    });
    cx.simulate_keystrokes("shift-f5");
    cx.read(|cx| assert!(ide.read(cx).frame.is_none() && !ide.read(cx).busy()));
}
