use super::*;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Commands,
    Files,
    Open,
    Search,
    Entry,
    Symbols,
    Workspace,
    New,
    NewFolder,
    NewWorkspace,
    Fork,
    Rename,
    RenameFolder,
    Value,
    Address,
    Speed,
    Name,
    Join,
    Line,
    Device,
    Board(crate::devices::Field),
}
impl Prompt {
    pub fn title(self) -> &'static str {
        match self {
            Self::Commands => "Command palette",
            Self::Files => "File and workspace actions",
            Self::Open => "Quick open",
            Self::Search => "Search workspace",
            Self::Entry => "Choose build entry",
            Self::Symbols => "Go to symbol",
            Self::Workspace => "Open saved workspace",
            Self::New => "New file · relative path",
            Self::NewFolder => "New folder · relative path",
            Self::NewWorkspace => "New workspace",
            Self::Fork => "Fork into a named local workspace",
            Self::Rename => "Rename file",
            Self::RenameFolder => "Rename folder",
            Self::Value => "Evaluate on an isolated CPU",
            Self::Address => "Memory · address or label",
            Self::Speed => "Cycles per second · 0 restores default",
            Self::Name => "Display name",
            Self::Join => "Paste trusted Ember share link",
            Self::Line => "Go to line",
            Self::Device => "Attach peripheral or memory",
            Self::Board(field) => field.title(),
        }
    }
    pub fn list(self) -> bool {
        matches!(
            self,
            Self::Commands
                | Self::Files
                | Self::Open
                | Self::Search
                | Self::Entry
                | Self::Symbols
                | Self::Workspace
                | Self::Device
        )
    }
}
#[derive(Clone)]
pub enum Action {
    Ask(Prompt),
    Jump(Location),
    Open(String),
    Entry(String),
    Switch(String),
    Device(String),
    Save,
    SaveAll,
    Folder,
    RefreshFolder,
    ReloadFile,
    History,
    Import,
    Zip,
    Export,
    Delete,
    Close,
    Build,
    Tests,
    Value,
    UpdateDeps,
    Run,
    Debug,
    Pause,
    Stop,
    Step(Step),
    Breakpoint,
    Definition,
    Docs,
    Split,
    CopyAssembly,
    Panel(Panel),
    ToggleActivityBar,
    ToggleExplorer,
    Rtl,
    Software,
    RtlOp(ember_latch::Op),
    Flash,
    Lab,
    Firmware,
    UartFirmware,
    ToggleInspector,
    Preferences,
    CheckUpdate,
    Chat,
    Help,
    Quit,
}
fn palette() -> Vec<(&'static str, Action)> {
    use Action::*;
    vec![
        ("Open local folder", Folder),
        ("Refresh folder from disk", RefreshFolder),
        ("Reload active file from disk", ReloadFile),
        ("Local history", History),
        ("Open workspace ZIP", Import),
        ("Open saved workspace", Ask(Prompt::Workspace)),
        ("Open Starter workspace", Switch("Starter".into())),
        ("New workspace", Ask(Prompt::NewWorkspace)),
        ("Fork current workspace", Ask(Prompt::Fork)),
        ("New file", Ask(Prompt::New)),
        ("New folder", Ask(Prompt::NewFolder)),
        ("Quick open  ·  Ctrl P", Ask(Prompt::Open)),
        ("Search workspace  ·  Ctrl Shift F", Ask(Prompt::Search)),
        ("Go to symbol", Ask(Prompt::Symbols)),
        ("Go to line", Ask(Prompt::Line)),
        ("Choose build entry", Ask(Prompt::Entry)),
        ("Import files", Import),
        ("Export workspace ZIP", Zip),
        ("Export active file", Export),
        ("Save file", Save),
        ("Save all", SaveAll),
        ("Rename file", Ask(Prompt::Rename)),
        ("Delete file", Delete),
        ("Close tab", Close),
        ("Build", Build),
        ("Run tests", Tests),
        ("Evaluate expression", Value),
        ("Refresh dependency pins", UpdateDeps),
        ("Live EmberASM", Split),
        ("Save editable assembly copy", CopyAssembly),
        ("Jump to declaration  ·  F12", Definition),
        ("Show documentation at cursor", Docs),
        ("Run or continue  ·  F5", Run),
        ("Debug from entry", Debug),
        ("Pause", Pause),
        ("Stop", Stop),
        ("Step over  ·  F10", Step(engine::Step::Over)),
        ("Step into  ·  F11", Step(engine::Step::Into)),
        ("Step out  ·  Shift F11", Step(engine::Step::Out)),
        ("Step one instruction", Step(engine::Step::Instruction)),
        ("Toggle breakpoint  ·  F9", Breakpoint),
        ("Set execution speed", Ask(Prompt::Speed)),
        ("Inspect memory", Ask(Prompt::Address)),
        ("Inspect stack", Panel(super::Panel::Stack)),
        ("Inspect compiler stages", Panel(super::Panel::Build)),
        ("Hardware", Panel(super::Panel::Board)),
        ("Switch to RTL · Verilog and SystemVerilog", Rtl),
        ("Switch to software · Ember and ASM", Software),
        ("Build & Flash · FPGA SRAM", Flash),
        ("FPGA lab · Reserve board, flash and UART", Lab),
        ("Export FPGA firmware for RTL · ROM", Firmware),
        ("Send firmware to UART bootloader…", UartFirmware),
        ("Attach device", Ask(Prompt::Device)),
        ("Peripheral SDK", Open(SDK.into())),
        ("Live devices", Panel(super::Panel::Devices)),
        ("Share workspace", Panel(super::Panel::Share)),
        ("Toggle chat", Chat),
        ("Toggle Left Activity Bar", ToggleActivityBar),
        ("Toggle Explorer", ToggleExplorer),
        ("Toggle CPU inspector", ToggleInspector),
        ("Preferences · Color Scheme  ·  Ctrl ,", Preferences),
        ("Manual", Help),
        ("Check for updates", CheckUpdate),
        ("Quit", Quit),
    ]
}
impl Ide {
    pub(crate) fn ask(&mut self, p: Prompt, initial: &str, w: &mut Window, cx: &mut Cx) {
        self.rtl_search.clear();
        if p == Prompt::Search
            && !self.project.rtl_files.is_empty()
            && let Some(root) = &self.project.root
        {
            if let Some(r) = &self.rtl
                && r.read(cx).root() == root
            {
                self.rtl_search = r.read(cx).search_sources(cx);
            }
            // Read other on-disk HDL sources once when opening search, never
            // on every keystroke. Live buffers win over saved versions.
            let mut budget = 16 * 1024 * 1024;
            for p in &self.project.rtl_files {
                if self.rtl_search.contains_key(p) {
                    continue;
                }
                if let Ok(file) = project::destination(root, p, false)
                    && let Ok(meta) = file.symlink_metadata()
                    && meta.is_file()
                    && meta.len() <= budget.min(4 * 1024 * 1024)
                    && let Ok(source) = std::fs::read_to_string(file)
                {
                    budget -= meta.len();
                    self.rtl_search.insert(p.clone(), source);
                }
            }
        }
        self.prompt = Some(p);
        self.select_choice(0);
        self.query.update(cx, |q, cx| {
            q.set_value(initial.to_owned(), w, cx);
            q.focus(w, cx);
            q.set_selected_range(0..initial.len(), cx);
        });
        cx.notify();
    }
    pub fn choices(&self, cx: &App) -> Vec<(String, Action)> {
        let text = self.query.read(cx).value().to_lowercase();
        let mut items = vec![];
        let Some(kind) = self.prompt else {
            return items;
        };
        let mut add = |name: String, action: Action| {
            if matches!(action, Action::RefreshFolder) && self.project.root.is_none() {
                return;
            }
            if matches!(action, Action::ReloadFile)
                && (self.project.root.is_none()
                    || self.session.is_some()
                    || !self.project.files.contains_key(&self.project.active))
            {
                return;
            }
            if name.to_lowercase().contains(&text) && items.len() < 120 {
                items.push((name, action));
            }
        };
        match kind {
            Prompt::Files => {
                for (l, a) in palette() {
                    if matches!(
                        a,
                        Action::Folder
                            | Action::RefreshFolder
                            | Action::ReloadFile
                            | Action::History
                            | Action::Import
                            | Action::Zip
                            | Action::Save
                            | Action::SaveAll
                            | Action::Export
                            | Action::Ask(
                                Prompt::Rename
                                    | Prompt::New
                                    | Prompt::NewFolder
                                    | Prompt::Fork
                                    | Prompt::Workspace
                                    | Prompt::NewWorkspace
                            )
                            | Action::Delete
                            | Action::Close
                    ) {
                        add(l.into(), a)
                    }
                }
            }
            Prompt::Commands => {
                if self.rtl_active {
                    for (name, key, op) in ember_latch::commands() {
                        add(
                            if key.is_empty() {
                                name
                            } else {
                                format!("{name}  ·  {key}")
                            },
                            Action::RtlOp(op),
                        );
                    }
                }
                for (l, a) in palette() {
                    add(l.into(), a)
                }
            }
            Prompt::Workspace => {
                add(
                    "Create workspace…".into(),
                    Action::Ask(Prompt::NewWorkspace),
                );
                add("Open folder…".into(), Action::Folder);
                add("Fork workspace…".into(), Action::Ask(Prompt::Fork));
                let mut saved = project::names().unwrap_or_default();
                if !saved.iter().any(|n| n == "Starter") {
                    saved.push("Starter".into());
                }
                saved.sort();
                for name in saved {
                    add(name.clone(), Action::Switch(name));
                }
            }
            Prompt::Open => {
                for p in self
                    .project
                    .files
                    .keys()
                    .chain(self.project.rtl_files.iter())
                    .chain(self.references.keys())
                {
                    add(p.clone(), Action::Open(p.clone()))
                }
            }
            Prompt::Entry => {
                let members = project::member_entries(&self.project.files);
                for p in &members {
                    add(format!("Project · {p}"), Action::Entry(p.clone()))
                }
                for p in self
                    .project
                    .files
                    .keys()
                    .filter(|p| (ember(p) || asm(p)) && !members.contains(p))
                {
                    add(p.clone(), Action::Entry(p.clone()))
                }
            }
            Prompt::Symbols => {
                for s in self.index.borrow().all() {
                    add(
                        format!("{}   ·   {}", s.qualified, s.at.path),
                        Action::Jump(s.at.clone()),
                    );
                }
            }
            Prompt::Device => {
                for name in hardware::TEMPLATES {
                    add(name.to_string(), Action::Device(name.to_string()));
                }
                for name in self.project.files.keys().filter(|p| p.ends_with(".ts")) {
                    add(name.clone(), Action::Device(format!("/{name}")));
                }
            }
            Prompt::Search if !text.is_empty() => {
                'files: for (p, source) in self.project.files.iter().chain(&self.rtl_search) {
                    for (index, line) in source.lines().enumerate() {
                        if let Some(col) = line.to_lowercase().find(&text) {
                            let at = Location {
                                path: p.clone(),
                                line: index + 1,
                                col: line[..line.floor_char_boundary(col.min(line.len()))]
                                    .chars()
                                    .count()
                                    + 1,
                            };
                            items.push((
                                format!(
                                    "{}:{}   {}",
                                    p,
                                    index + 1,
                                    line.trim().chars().take(150).collect::<String>()
                                ),
                                Action::Jump(at),
                            ));
                            if items.len() == 120 {
                                break 'files;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        items
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Cx) {
        self.prompt = None;
        self.rtl_search.clear();
        self.folders.rename = None;
        self.focus_editor(w, cx);
    }
    pub(crate) fn close_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        self.chat_open = false;
        self.focus_editor(w, cx);
    }
    pub(crate) fn focus_editor(&self, w: &mut Window, cx: &mut Cx) {
        if self.rtl_active
            && let Some(r) = &self.rtl
        {
            if r.read(cx).tabs().next().is_none() {
                self.focus.focus(w, cx);
            }
            r.update(cx, |r, c| r.focus(w, c));
        } else if let Some(ed) = self.current() {
            ed.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(p) = self.prompt else { return };
        let value = self.query.read(cx).value().trim().to_owned();
        let selected = self.choices(cx).into_iter().nth(self.choice);
        if p.list() && selected.is_none() {
            return;
        }
        let rename_folder = self.folders.rename.take();
        self.dismiss(w, cx);
        if let Some((_, action)) = selected {
            self.act(action, w, cx);
            return;
        }
        let result = (|| -> Result<()> {
            match p {
                Prompt::NewFolder => self.create_folder(&value)?,
                Prompt::RenameFolder => {
                    let old = rename_folder.ok_or_else(|| anyhow!("Choose a folder first"))?;
                    self.edit_folder(&old, Some(&value), w, cx)?;
                }
                Prompt::New if ember_latch::supports(std::path::Path::new(&value)) => {
                    self.open_hdl(&value, true, None, w, cx)?
                }
                Prompt::New | Prompt::Rename => {
                    self.project.validate_new_file(&value)?;
                    let text = if p == Prompt::Rename {
                        let old = self.mutable_file()?;
                        if self.project.root.is_some() {
                            self.project.rename_local(&old, &value)?;
                            self.folders.cancel_scan();
                        }
                        let text = self.project.files.remove(&old).unwrap();
                        self.history.rename(&old, &value);
                        if self.project.entry == old {
                            self.project.entry = value.clone();
                        }
                        for tab in &mut self.project.tabs {
                            if *tab == old {
                                *tab = value.clone();
                            }
                        }
                        self.project.breaks = std::mem::take(&mut self.project.breaks)
                            .into_iter()
                            .map(|(k, l)| (if k == old { value.clone() } else { k }, l))
                            .collect();
                        self.editors.remove(&old);
                        self.index.borrow_mut().remove(&old);
                        text
                    } else if value == project::WORKSPACE {
                        project::workspace_template(&self.project.files)
                    } else if value.ends_with("ember.toml") {
                        "[dependencies]\n# std = { git = \"https://github.com/Centronias/ember-std\", rev = \"master\" }\n".into()
                    } else {
                        String::new()
                    };
                    if self.project.root.is_some() && p == Prompt::New {
                        self.project.create_local(&value, &text)?;
                        self.folders.cancel_scan();
                    }
                    self.put(value.clone(), text, w, cx);
                    if value == project::WORKSPACE {
                        self.project.entry = project::primary(&self.project.files);
                    }
                    self.project.normalize();
                    self.open(&value, None, w, cx);
                    self.modified_by(if p == Prompt::New { "Create" } else { "Rename" }, cx);
                    self.breakpoints(cx);
                }
                Prompt::NewWorkspace | Prompt::Fork => {
                    if p == Prompt::NewWorkspace {
                        self.switchable(cx)?;
                    }
                    self.switchable_rtl(cx)?;
                    let next = if p == Prompt::Fork {
                        self.project.fork(&value)?
                    } else {
                        Project::default().fork(&value)?
                    };
                    self.replace(next, w, cx);
                }
                Prompt::Line => self.jump_to(&self.project.active.clone(), value.parse()?, w, cx),
                Prompt::Value => {
                    self.panel = Panel::Output;
                    self.project_command(Command::Value(value), cx)?;
                }
                Prompt::Speed => {
                    let speed: u32 = value.parse()?;
                    self.engine.send(Command::Speed(speed));
                    self.status = format!("Speed · {speed} Hz (0 = default)");
                }
                Prompt::Address => self.jump_address(&value)?,
                Prompt::Board(field) => self.edit_board(field, &value, w, cx)?,
                Prompt::Name => {
                    ensure!(!value.is_empty(), "Enter a name");
                    self.name = value.chars().take(28).collect();
                }
                Prompt::Join => {
                    self.switchable(cx)?;
                    let session =
                        share::Session::join(&self.name, &value).map_err(anyhow::Error::msg)?;
                    self.replace(
                        Project {
                            name: "Shared workspace".into(),
                            guest: true,
                            ..Default::default()
                        },
                        w,
                        cx,
                    );
                    self.session = Some(session);
                    self.share_status = "Connecting…".into();
                    self.panel = Panel::Share;
                }
                _ => {}
            }
            Ok(())
        })();
        self.query.update(cx, |q, cx| q.set_value("", w, cx));
        if let Err(e) = result {
            self.error(e);
        }
        cx.notify();
    }
    fn mutable_file(&self) -> Result<String> {
        let path = &self.project.active;
        ensure!(
            self.project.root.is_none() || self.session.is_none(),
            "Stop sharing before renaming or deleting local files"
        );
        ensure!(self.project.files.contains_key(path), "Read only");
        ensure!(
            !path.ends_with(".ts")
                || !self
                    .project
                    .files
                    .get("board.toml")
                    .is_some_and(|b| b.contains(&format!("/{path}"))),
            "Detach this peripheral in board.toml first"
        );
        Ok(path.clone())
    }
    pub(crate) fn switchable(&self, cx: &App) -> Result<()> {
        self.switchable_rtl(cx)?;
        ensure!(
            !self.project.files.keys().any(|p| self.project.dirty(p)),
            "Save local edits before switching workspaces"
        );
        ensure!(
            !self.project.guest || (self.project.files.is_empty() && self.project.dirs.is_empty()),
            "Fork the temporary workspace before switching"
        );
        self.project.autosave()
    }
    pub(crate) fn save_all(&mut self) -> Result<()> {
        self.flush_history();
        for p in self.project.files.keys().cloned().collect::<Vec<_>>() {
            if self.project.dirty(&p) {
                self.project.save(&p)?;
            }
        }
        self.project.autosave()
    }
    pub fn close_window(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if self.installing {
            self.status = "Installing update…".into();
            cx.notify();
            return false;
        }
        if let Some(rtl) = &self.rtl {
            if self.flash.is_some() || rtl.read(cx).flash_active() {
                self.rtl_notice("Wait for programming to finish before closing", cx);
                return false;
            }
            rtl.read(cx).remember();
        }
        if self.confirm_close || self.switchable(cx).is_ok() {
            self.flush_history();
            return true;
        }
        let answer = w.prompt(
            PromptLevel::Warning,
            "Close without saving?",
            Some("Unsaved local or temporary files will be lost."),
            &["Cancel", "Discard and close"],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, _| {
                        s.flush_history();
                        s.confirm_close = true;
                        w.remove_window();
                    })
                });
            }
        })
        .detach();
        false
    }
    pub fn jump_to(&mut self, path: &str, line: usize, w: &mut Window, cx: &mut Cx) {
        self.open(
            path,
            Some(&Location {
                path: path.into(),
                line,
                col: 1,
            }),
            w,
            cx,
        );
    }
    pub fn close_tab(&mut self, p: &str, w: &mut Window, cx: &mut Cx) {
        self.project.tabs.retain(|t| t != p);
        self.editors.remove(p);
        if self.project.active == p && self.rtl_active {
            self.project.active = self.project.tabs.last().cloned().unwrap_or_default();
        } else if self.project.active == p {
            self.project.active = String::new();
            if let Some(p) = self.project.tabs.last().cloned() {
                self.open(&p, None, w, cx);
            } else {
                self.focus.focus(w, cx);
            }
        }
        cx.notify();
    }
    fn picker(&mut self, folder: bool, w: &mut Window, cx: &mut Cx) {
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: None,
        });
        cx.spawn_in(w, async move |this, cx| {
            let Ok(Ok(Some(paths))) = result.await else {
                return;
            };
            let Some(first) = paths.first().cloned() else {
                return;
            };
            if folder
                || first
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("zip"))
            {
                let result = cx
                    .background_executor()
                    .spawn(async move { Project::open(&first) })
                    .await;
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, cx| {
                        match s.switchable(cx).and(result) {
                            Ok(p) => s.replace(p, w, cx),
                            Err(e) => s.error(e),
                        }
                        cx.notify();
                    })
                });
            } else {
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, cx| {
                        for path in paths {
                            let name = path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .to_string();
                            if let Err(e) = s.project.validate_new_file(&name) {
                                s.error(e);
                                break;
                            }
                            match std::fs::File::open(path)
                                .map_err(anyhow::Error::from)
                                .and_then(project::read)
                            {
                                Ok(text) => {
                                    s.put(name.clone(), text, w, cx);
                                    s.project.normalize();
                                    s.open(&name, None, w, cx);
                                    s.modified(w, cx);
                                }
                                Err(e) => s.error(e),
                            }
                        }
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }
    fn export(&self, zip: bool, w: &mut Window, cx: &mut Cx) {
        let dir = self
            .project
            .root
            .clone()
            .or_else(|| directories::UserDirs::new().map(|u| u.home_dir().into()))
            .unwrap_or_else(|| PathBuf::from("."));
        let name = if zip {
            "Ember.zip"
        } else {
            self.project.active.rsplit('/').next().unwrap_or("")
        };
        // A live folder update can change or close the active tab while
        // the system save dialog is open. Export what the user picked.
        let snapshot = Project {
            active: self.project.active.clone(),
            files: if zip {
                self.project.files.clone()
            } else {
                self.project
                    .files
                    .get_key_value(&self.project.active)
                    .map(|(p, t)| Files::from([(p.clone(), t.clone())]))
                    .unwrap_or_default()
            },
            dirs: if zip {
                self.project.dirs.clone()
            } else {
                Default::default()
            },
            ..Default::default()
        };
        let pick = cx.prompt_for_new_path(&dir, Some(name));
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(path))) = pick.await {
                let _ = cx.update(|_, cx| {
                    this.update(cx, |s, cx| {
                        match snapshot.export(&path, zip) {
                            Ok(()) => s.log("Exported"),
                            Err(e) => s.error(e),
                        }
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }
    pub fn toggle(&mut self, path: String, line: usize, cx: &mut Cx) {
        let point = (path, line);
        let change = if !self.project.breaks.remove(&point) {
            self.project.breaks.insert(point);
            "added"
        } else {
            "removed"
        };
        self.status = format!("Breakpoint {change} on line {line}");
        self.persist = Some(Instant::now());
        self.breakpoints(cx);
        cx.notify();
    }
    pub fn act(&mut self, a: Action, w: &mut Window, cx: &mut Cx) {
        if self.prefs.visible && !matches!(a, Action::Quit) {
            return;
        }
        self.release_keyboard();
        if let Err(e) = self.perform(a, w, cx) {
            if self.rtl_active {
                self.rtl_notice(e, cx)
            } else {
                self.error(e)
            }
        }
        cx.notify();
    }
    fn perform(&mut self, a: Action, w: &mut Window, cx: &mut Cx) -> Result<()> {
        if self.rtl_action(&a, w, cx)? {
            return Ok(());
        }
        let file = self.project.active.clone();
        match a {
            Action::Ask(p) => self.ask(p, if p == Prompt::Rename { &file } else { "" }, w, cx),
            Action::Open(path) => self.open(&path, None, w, cx),
            Action::Jump(at) => self.open(&at.path, Some(&at), w, cx),
            Action::Entry(path) => {
                self.project.entry = path.clone();
                self.open(&path, None, w, cx);
                self.modified(w, cx);
            }
            Action::Switch(name) => {
                self.switchable(cx)?;
                self.replace(Project::load(&name)?, w, cx);
            }
            Action::Save | Action::SaveAll => {
                if matches!(a, Action::SaveAll)
                    && let Some(r) = &self.rtl
                {
                    r.update(cx, |r, c| r.save_all(w, c))?;
                }
                if self.project.guest {
                    self.ask(Prompt::Fork, "", w, cx);
                    return Ok(());
                }
                if matches!(a, Action::SaveAll) {
                    self.save_all()?;
                } else {
                    self.project.save(&file)?;
                    self.flush_history();
                }
                self.status = "Saved".into();
            }
            Action::Folder => self.picker(true, w, cx),
            Action::RefreshFolder => self.refresh_folder(w, cx)?,
            Action::ReloadFile => self.reload_file(w, cx)?,
            Action::History => self.show_history(&file, w, cx),
            Action::Import => self.picker(false, w, cx),
            Action::Export | Action::Zip => self.export(matches!(a, Action::Zip), w, cx),
            Action::Close => self.close_tab(&file, w, cx),
            Action::Delete => {
                let path = self.mutable_file()?;
                let root = self.project.root.clone();
                let original = self.project.files[&path].clone();
                let result = w.prompt(
                    PromptLevel::Warning,
                    &format!("Delete {path}?"),
                    root.as_ref()
                        .map(|_| "This permanently deletes the file from disk."),
                    &["Cancel", "Delete"],
                    cx,
                );
                cx.spawn_in(w, async move |this, cx| {
                    if result.await == Ok(1) {
                        let _ = cx.update(|w, cx| {
                            this.update(cx, |s, cx| {
                                if s.mutable_file().ok().as_ref() != Some(&path) {
                                    return;
                                }
                                if s.project.root != root
                                    || s.project.files.get(&path) != Some(&original)
                                {
                                    s.error("The file changed. Delete cancelled.");
                                    cx.notify();
                                    return;
                                }
                                if root.is_some() {
                                    if let Err(e) = s.project.delete_local(&path) {
                                        s.error(e);
                                        cx.notify();
                                        return;
                                    }
                                    s.folders.cancel_scan();
                                }
                                s.project.files.remove(&path);
                                s.index.borrow_mut().remove(&path);
                                s.project.breaks.retain(|(p, _)| p != &path);
                                s.close_tab(&path, w, cx);
                                s.project.normalize();
                                s.open(&s.project.active.clone(), None, w, cx);
                                s.modified_by("Delete", cx);
                                s.breakpoints(cx);
                            })
                        });
                    }
                })
                .detach();
            }
            Action::Device(name) => {
                let changes =
                    hardware::add(&self.project.files, &name).map_err(anyhow::Error::msg)?;
                for (p, t) in changes {
                    self.put(p, t, w, cx);
                }
                self.open("board.toml", None, w, cx);
                self.modified(w, cx);
                self.reveal_added_device(&name);
                self.panel = Panel::Board;
            }
            Action::Build => {
                self.build(None, cx);
                self.panel = Panel::Problems;
            }
            Action::Tests | Action::UpdateDeps => {
                self.panel = Panel::Output;
                self.project_command(
                    if matches!(a, Action::Tests) {
                        Command::Tests
                    } else {
                        Command::UpdateDependencies
                    },
                    cx,
                )?;
            }
            Action::Value => {
                let v = self
                    .current()
                    .map(|ed| ed.read(cx).selected_value().to_string())
                    .unwrap_or_default();
                self.ask(Prompt::Value, &v, w, cx);
            }
            Action::Debug => {
                if !self.chat_open {
                    self.inspector = true;
                }
                self.invalidate(w, cx);
                self.build(Some(Step::Pause), cx);
            }
            Action::Run | Action::Step(_) => {
                let mode = if let Action::Step(m) = a {
                    m
                } else {
                    Step::Run
                };
                // Continue and step control the loaded image. A fresh Run
                // (after Stop or completion) always reads the edited files.
                if self.frame.as_ref().is_none_or(|f| f.finished) {
                    self.invalidate(w, cx);
                    self.build(Some(mode), cx);
                } else {
                    self.engine.send(Command::Step(mode));
                }
                if !self.chat_open {
                    self.inspector = true;
                }
            }
            Action::Pause => {
                if self.frame.is_some() {
                    self.engine.send(Command::Step(Step::Pause))
                }
            }
            Action::Stop => {
                let check = self.debugging() && self.changed;
                self.invalidate(w, cx);
                self.pending = None;
                if check {
                    self.source_changed();
                }
                self.status = "Stopped".into();
                self.marks(cx);
            }
            Action::Breakpoint => {
                if let Some((path, ed)) = self.focused(w, cx) {
                    self.toggle(path, ed.read(cx).cursor_position().line as usize + 1, cx);
                }
            }
            Action::Definition | Action::Docs => {
                let (path, ed) = self
                    .focused(w, cx)
                    .ok_or_else(|| anyhow!("Open a source file"))?;
                let state = ed.read(cx);
                let line = state.cursor_position().line as usize + 1;
                let word = language::word(state.text(), state.cursor(), false);
                let found = self.index.borrow().lookup(&path, &word, line).cloned();
                if matches!(a, Action::Docs) {
                    let sym = found.ok_or_else(|| anyhow!("No documentation for {word}"))?;
                    self.log(format!(
                        "{}\n{}\n{}:{}",
                        sym.detail, sym.docs, sym.at.path, sym.at.line
                    ));
                    self.panel = Panel::Output;
                } else {
                    let at = self
                        .output
                        .as_ref()
                        .and_then(|out| out.definition(&path, &word))
                        .cloned()
                        .or_else(|| found.map(|s| s.at))
                        .ok_or_else(|| anyhow!("No declaration for {word}"))?;
                    self.open(&at.path, Some(&at), w, cx);
                }
            }
            Action::Split => {
                self.live = !self.live;
                if self.live {
                    if let Some(out) = &self.output {
                        self.listing
                            .update(cx, |ed, cx| ed.set_value(out.assembly.clone(), w, cx));
                    }
                    if self.changed && !self.debugging() && !self.busy() {
                        self.check(cx);
                    }
                }
                self.marks(cx);
            }
            Action::CopyAssembly => {
                let src = self
                    .output
                    .as_ref()
                    .map(|o| o.assembly.clone())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| anyhow!("Build Ember first"))?;
                let name = (1..)
                    .map(|n| format!("generated-{n}.asm"))
                    .find(|n| !self.project.files.contains_key(n))
                    .unwrap();
                self.put(name.clone(), src, w, cx);
                self.live = false;
                self.open(&name, None, w, cx);
                self.modified(w, cx);
            }
            Action::Panel(p) => self.panel = if self.panel == p { Panel::Hidden } else { p },
            Action::ToggleActivityBar => {
                self.activity_bar = !self.activity_bar;
                preferences::save_activity_bar(self.activity_bar)?;
            }
            Action::ToggleExplorer => self.explorer = !self.explorer,
            Action::Software => self.leave_rtl(w, cx),
            Action::Rtl => {
                self.enter_rtl(w, cx)?;
            }
            Action::RtlOp(op) => self.run_rtl(op, w, cx)?,
            Action::Lab => self.run_rtl(ember_latch::Op::Lab, w, cx)?,
            Action::Flash => self.build_and_flash(w, cx)?,
            Action::UartFirmware => {
                let image = self.current_binary()?;
                let label = self.build_target().to_owned();
                self.enter_rtl(w, cx)?.update(cx, |s, c| {
                    s.offer_firmware(image, label, c);
                    s.perform(ember_latch::Op::Lab, w, c)
                });
            }
            Action::Firmware => {
                self.export_firmware()?;
                if self.rtl_active {
                    self.rtl_message = Some(self.status.clone());
                }
            }
            Action::ToggleInspector if self.chat_open => {
                self.close_chat(w, cx);
                self.inspector = true;
            }
            Action::ToggleInspector => self.inspector = !self.inspector,
            Action::Preferences => {
                if self.prompt.is_some() {
                    self.dismiss(w, cx);
                }
                self.dragging = None;
                self.open_preferences(w, cx);
            }
            Action::CheckUpdate => self.check_update(true, cx),
            Action::Chat if self.chat_open => self.close_chat(w, cx),
            Action::Chat => self.start_chat(w, cx),
            Action::Help => self.open(MANUAL, None, w, cx),
            Action::Quit => {
                if self.close_window(w, cx) {
                    w.remove_window();
                }
            }
        }
        Ok(())
    }
}
