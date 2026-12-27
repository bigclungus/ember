use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Commands,
    Files,
    Workspace,
    Open,
    Search,
    Symbols,
    Entry,
    New,
    NewFolder,
    Address,
    Speed,
    Rename,
    Theme,
    Line,
}
impl Prompt {
    pub fn list(self) -> bool {
        !matches!(
            self,
            Self::New | Self::NewFolder | Self::Rename | Self::Line | Self::Address | Self::Speed
        )
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Commands => "Command palette",
            Self::Files => "File and workspace actions",
            Self::Workspace => "Browser workspace",
            Self::Open => "Quick open",
            Self::Search => "Search workspace",
            Self::Symbols => "Go to symbol",
            Self::Entry => "Choose build entry",
            Self::New => "New file · relative path",
            Self::NewFolder => "New folder · relative path",
            Self::Rename => "Rename file",
            Self::Theme => "Editor colors",
            Self::Speed => "Cycles per second · 0 restores default",
            Self::Address => "Go to memory address or label",
            Self::Line => "Go to line",
        }
    }
}
#[derive(Clone)]
pub enum Action {
    Ask(Prompt),
    Open(String),
    Jump(Location),
    Entry(String),
    Theme(String),
    Folder,
    RefreshFolder,
    Zip,
    Import,
    Empty,
    Example,
    Close,
    Delete,
    Save,
    Build,
    Tests,
    Debug,
    Run,
    Step,
    StepOver,
    StepInto,
    StepOut,
    Breakpoint,
    Chat,
    Inspector,
    Stop,
    Definition,
    Docs,
    Split,
    CopyAssembly,
    Explorer,
    Panel,
    Original,
}
impl Action {
    pub fn icon(&self) -> &'static str {
        use Action::*;
        match self {
            Ask(Prompt::New) => "new-file",
            Ask(Prompt::NewFolder) => "new-folder",
            Ask(Prompt::Rename) => "edit",
            Ask(Prompt::Search | Prompt::Open | Prompt::Symbols) => "search",
            Folder => "folder-opened",
            RefreshFolder => "refresh",
            Import | Zip => "file-zip",
            Example => "sparkle",
            Delete => "trash",
            Close => "close",
            Save => "save",
            Build => "tools",
            Tests => "beaker",
            Run => "play",
            Debug => "debug-alt",
            Step => "debug-stackframe",
            StepOver => "debug-step-over",
            StepOut => "debug-step-out",
            StepInto => "debug-step-into",
            Breakpoint => "debug-breakpoint",
            Chat => "sparkle",
            Inspector => "layout-sidebar-right",
            Stop => "debug-stop",
            Definition => "go-to-file",
            Docs => "book",
            Split => "split-horizontal",
            CopyAssembly => "copy",
            Panel => "layout-panel",
            Explorer => "files",
            Original => "link",
            Theme(_) | Ask(Prompt::Theme) => "settings-gear",
            _ => "file",
        }
    }
}

impl Ide {
    pub fn ask(&mut self, p: Prompt, initial: &str, w: &mut Window, cx: &mut Cx) {
        self.refresh_symbols();
        self.prompt = Some(p);
        self.choice = 0;
        self.query.update(cx, |q, cx| {
            q.set_value(initial.to_owned(), w, cx);
            q.focus(w, cx);
            q.set_selected_range(0..initial.len(), cx);
        });
        cx.notify();
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Cx) {
        self.prompt = None;
        if let Some(ed) = self.current() {
            ed.focus_handle(cx).focus(w, cx)
        } else {
            self.focus.focus(w, cx)
        }
        cx.notify();
    }
    pub fn choices(&self, cx: &App) -> Vec<(String, Action)> {
        use Action::*;
        let query = self.query.read(cx).value().to_lowercase();
        let mut items = vec![];
        let mut add = |label: String, action| {
            if items.len() < 120 && label.to_lowercase().contains(&query) {
                items.push((label, action))
            }
        };
        match self.prompt {
            Some(Prompt::Commands | Prompt::Files | Prompt::Workspace) => {
                for (name, a) in [
                    ("New file", Ask(Prompt::New)),
                    ("New folder", Ask(Prompt::NewFolder)),
                    ("Import folder snapshot", Folder),
                    ("Open workspace ZIP", Import),
                    ("Download workspace ZIP", Zip),
                    ("Save in browser  ·  Ctrl S", Save),
                    ("Rename file", Ask(Prompt::Rename)),
                    ("Delete file", Delete),
                    ("Close tab", Close),
                    ("New empty workspace", Empty),
                    ("Open example workspace", Example),
                    ("Open original IDE", Original),
                ] {
                    add(name.into(), a)
                }
                if self.prompt == Some(Prompt::Commands) {
                    for (name, a) in [
                        ("Quick open  ·  Ctrl P", Ask(Prompt::Open)),
                        ("Search workspace  ·  Ctrl Shift F", Ask(Prompt::Search)),
                        ("Choose build entry", Ask(Prompt::Entry)),
                        ("Go to symbol", Ask(Prompt::Symbols)),
                        ("Go to line  ·  Ctrl G", Ask(Prompt::Line)),
                        ("Build  ·  Ctrl Shift B", Build),
                        ("Run or continue  ·  F5", Run),
                        ("Debug from entry", Debug),
                        ("Step over  ·  F10", StepOver),
                        ("Step into  ·  F11", StepInto),
                        ("Step out  ·  Shift F11", StepOut),
                        ("Step instruction", Step),
                        ("Toggle breakpoint  ·  F9", Breakpoint),
                        ("Open assistant  ·  Ctrl I", Chat),
                        ("Toggle CPU inspector", Inspector),
                        ("Set execution speed", Ask(Prompt::Speed)),
                        ("Go to memory address", Ask(Prompt::Address)),
                        ("Stop  ·  Shift F5", Stop),
                        ("Run tests", Tests),
                        ("Live assembly", Split),
                        ("Copy assembly into a new file", CopyAssembly),
                        ("Go to definition  ·  F12", Definition),
                        ("Show documentation", Docs),
                        ("Peripheral SDK", Open("docs://sdk.ts".into())),
                        ("Color scheme", Ask(Prompt::Theme)),
                        ("Toggle Explorer  ·  Ctrl B", Explorer),
                        ("Toggle output  ·  Ctrl J", Panel),
                    ] {
                        add(name.into(), a)
                    }
                }
            }
            Some(Prompt::Entry) => {
                let members = project::member_entries(&self.project.files);
                for p in &members {
                    add(format!("Project · {p}"), Entry(p.clone()))
                }
                for p in self
                    .project
                    .files
                    .keys()
                    .filter(|p| (ember(p) || asm(p)) && !members.contains(p))
                {
                    add(p.clone(), Entry(p.clone()))
                }
            }
            Some(Prompt::Open) => {
                for p in self.project.files.keys().chain(self.references.keys()) {
                    add(p.clone(), Open(p.clone()))
                }
            }
            Some(Prompt::Symbols) => {
                for s in self.index.borrow().all() {
                    add(
                        format!("{}   {}", s.qualified, s.at.path),
                        Jump(s.at.clone()),
                    )
                }
            }
            Some(Prompt::Search) if !query.is_empty() => {
                'files: for (path, text) in &self.project.files {
                    for (i, line) in text.lines().enumerate() {
                        if let Some(start) = line.to_lowercase().find(&query) {
                            let col = line[..line.floor_char_boundary(start.min(line.len()))]
                                .encode_utf16()
                                .count()
                                + 1;
                            let at = Location {
                                path: path.clone(),
                                line: i + 1,
                                col,
                            };
                            items.push((
                                format!(
                                    "{}:{}   {}",
                                    path,
                                    i + 1,
                                    line.trim().chars().take(150).collect::<String>()
                                ),
                                Jump(at),
                            ));
                            if items.len() == 120 {
                                break 'files;
                            }
                        }
                    }
                }
            }
            Some(Prompt::Theme) => {
                for name in preferences::names() {
                    add(name.into(), Theme(name.into()))
                }
            }
            _ => {}
        }
        items
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(p) = self.prompt else { return };
        let value = self.query.read(cx).value().trim().to_owned();
        if p.list() {
            if let Some((_, a)) = self.choices(cx).into_iter().nth(self.choice) {
                self.dismiss(w, cx);
                self.act(a, w, cx);
            }
            return;
        }
        self.dismiss(w, cx);
        if p == Prompt::Speed {
            if let Ok(speed) = value.parse::<u32>() {
                self.speed = speed;
                host("speed", &speed.to_string());
                self.status = if speed == 0 {
                    "Default CPU speed".into()
                } else {
                    format!("CPU speed · {speed} Hz")
                };
            } else {
                self.status = "Enter a whole number of cycles per second".into();
            }
            cx.notify();
            return;
        }
        if p == Prompt::Address {
            if let Err(e) = self.jump_address(&value) {
                self.status = e.to_string()
            }
            cx.notify();
            return;
        }
        if p == Prompt::Line {
            if let Ok(line) = value.parse() {
                self.act(
                    Action::Jump(Location {
                        path: self.project.active.clone(),
                        line,
                        col: 1,
                    }),
                    w,
                    cx,
                );
            }
            return;
        }
        if let Err(e) = self.create(p, value, w, cx) {
            self.error(e.to_string())
        }
        cx.notify();
    }
    fn create(
        &mut self,
        p: Prompt,
        path: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(path.split('/').count() <= 32, "Path is too deep");
        if p == Prompt::NewFolder {
            let folder = path.strip_suffix('/').unwrap_or(&path);
            self.project.dirs = self.project.checked_dirs(None, Some(folder))?;
            self.file_tree
                .reveal(&format!("{folder}/"), &mut self.collapsed);
            self.explorer = true;
            self.save();
            return Ok(());
        }
        let old = self.project.active.clone();
        anyhow::ensure!(
            p != Prompt::Rename || self.project.files.contains_key(&old),
            "Select a workspace file"
        );
        self.project.dirs = self.project.checked_dirs(Some(&path), None)?;
        let text = if p == Prompt::Rename {
            self.editors.remove(&old);
            self.index.borrow_mut().remove(&old);
            for t in &mut self.project.tabs {
                if *t == old {
                    *t = path.clone()
                }
            }
            if self.project.entry == old {
                self.project.entry = path.clone()
            }
            self.project.breaks = std::mem::take(&mut self.project.breaks)
                .into_iter()
                .map(|(f, n)| (if f == old { path.clone() } else { f }, n))
                .collect();
            self.project.files.remove(&old).unwrap()
        } else if path == project::WORKSPACE {
            project::workspace_template(&self.project.files)
        } else if path.ends_with("ember.toml") {
            "[dependencies]\n".into()
        } else {
            String::new()
        };
        self.add_file(path, text, w, cx);
        Ok(())
    }
    fn add_file(&mut self, path: String, text: String, w: &mut Window, cx: &mut Cx) {
        self.index.borrow_mut().add(&path, &text);
        self.project.files.insert(path.clone(), text);
        if path == project::WORKSPACE {
            self.project.entry = project::primary(&self.project.files)
        }
        self.project.normalize();
        self.open(&path, None, w, cx);
        self.edited(cx);
    }

    pub fn act(&mut self, a: Action, w: &mut Window, cx: &mut Cx) {
        use Action::*;
        let active = self.project.active.clone();
        match a {
            Ask(p) => self.ask(p, if p == Prompt::Rename { &active } else { "" }, w, cx),
            Open(path) => self.open(&path, None, w, cx),
            Jump(at) => self.open(&at.path, Some(&at), w, cx),
            Entry(p) => {
                self.project.entry = p.clone();
                self.open(&p, None, w, cx);
                self.edited(cx)
            }
            Theme(name) => {
                preferences::apply(&name, cx);
                host("theme", &name);
            }
            Empty | Example => {
                if host(
                    "confirm",
                    "Replace this preview workspace? Download a ZIP first to keep a copy.",
                ) == "yes"
                {
                    self.replace(
                        if matches!(a, Empty) {
                            Project::default()
                        } else {
                            Self::example()
                        },
                        w,
                        cx,
                    )
                }
            }
            Folder | Import => {
                host(if matches!(a, Folder) { "folder" } else { "zip" }, "");
            }
            Zip => {
                let err = host("download", &serde_json::to_string(&self.project).unwrap());
                if !err.is_empty() {
                    self.error(err)
                }
            }
            Save => {
                self.save();
                self.status = "Saved in this browser".into()
            }
            Close => self.close_tab(&active, w, cx),
            Delete => {
                if self.project.files.contains_key(&active)
                    && host(
                        "confirm",
                        &format!("Delete {active} from this preview workspace?"),
                    ) == "yes"
                {
                    self.project.files.remove(&active);
                    self.project.breaks.retain(|(p, _)| p != &active);
                    self.index.borrow_mut().remove(&active);
                    self.close_tab(&active, w, cx);
                    self.project.normalize();
                    self.open(&self.project.active.clone(), None, w, cx);
                    self.edited(cx);
                }
            }
            RefreshFolder => {
                self.status =
                    "Folder imports are snapshots. Import again to read disk changes.".into()
            }
            Original => {
                host("original", "");
            }
            Explorer => self.explorer = !self.explorer,
            Chat => self.set_chat(!self.chat_open, cx),
            Inspector if self.chat_open => {
                self.set_chat(false, cx);
                self.inspector = true;
            }
            Inspector => self.inspector = !self.inspector,
            Panel => {
                self.panel = if self.panel == crate::Panel::Hidden {
                    crate::Panel::Output
                } else {
                    crate::Panel::Hidden
                }
            }
            Split => {
                self.live = !self.live;
                if self.live && !self.paused {
                    self.send("build", cx)
                }
            }
            CopyAssembly => {
                let src = self.listing.read(cx).value().to_string();
                if src.is_empty() {
                    self.status = "Build an Ember file first".into()
                } else if let Some(p) = (1..1000)
                    .map(|i| format!("listing-{i}.asm"))
                    .find(|p| self.project.checked_dirs(Some(p), None).is_ok())
                {
                    self.live = false;
                    self.add_file(p, src, w, cx);
                }
            }
            Definition | Docs => {
                let target = self.current().and_then(|e| {
                    let ed = e.read(cx);
                    let word = language::word(ed.text(), ed.cursor(), false);
                    self.index
                        .borrow()
                        .lookup(&active, &word, ed.cursor_position().line as usize + 1)
                        .cloned()
                });
                if let Some(s) = target {
                    if matches!(a, Definition) {
                        self.open(&s.at.path, Some(&s.at), w, cx)
                    } else {
                        self.output = format!("{}\n{}", s.detail, s.docs);
                        self.panel = crate::Panel::Output;
                    }
                } else {
                    self.status = "Place the cursor on a symbol first".into()
                }
            }
            Stop => self.stop(cx),
            Breakpoint => {
                if !active.is_empty() {
                    self.toggle(active, self.source_line, cx)
                }
            }
            Run if matches!(self.job, Some("run" | "continue")) => {
                host("pause", "");
                self.status = "Pausing…".into();
            }
            Run => self.send(if self.paused { "continue" } else { "run" }, cx),
            StepOver => self.send(if self.paused { "over" } else { "debug" }, cx),
            StepInto => self.send(if self.paused { "into" } else { "debug" }, cx),
            StepOut => self.send(if self.paused { "out" } else { "debug" }, cx),
            Step => self.send(if self.paused { "step" } else { "debug" }, cx),
            Debug => self.send("debug", cx),
            Tests => self.send("test", cx),
            Build => self.send("build", cx),
        }
        cx.notify();
    }
}
