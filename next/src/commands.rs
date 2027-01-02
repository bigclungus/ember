use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    Commands,
    Device,
    Board(crate::devices::Field),
    Files,
    Workspace,
    Open,
    RtlFiles,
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
            Self::Board(_)
                | Self::New
                | Self::NewFolder
                | Self::Rename
                | Self::Line
                | Self::Address
                | Self::Speed
        )
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Commands => "Command palette",
            Self::Device => "Attach peripheral or memory",
            Self::Board(field) => field.title(),
            Self::Files => "File and workspace actions",
            Self::Workspace => "Browser workspace",
            Self::Open => "Quick open",
            Self::RtlFiles => "RTL files",
            Self::Search => "Search workspace",
            Self::Symbols => "Go to symbol",
            Self::Entry => "Choose build entry",
            Self::New => "New file · relative path",
            Self::NewFolder => "New folder · relative path",
            Self::Rename => "Rename · relative path",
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
    Rtl,
    Software,
    NewRtl,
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
    ToggleActivityBar,
    Explorer,
    Panel,
    Hardware,
    Device(String),
    Show(crate::Panel),
    Board,
    Share,
    History,
    Recover,
    Local(String),
}
impl Action {
    pub fn icon(&self) -> &'static str {
        use Action::*;
        match self {
            Ask(Prompt::New) | NewRtl => "new-file",
            Rtl | Ask(Prompt::RtlFiles) => "chip",
            Software => "file-code",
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
            ToggleActivityBar => "layout-activitybar-left",
            Explorer => "files",
            Share => "link",
            Hardware | Board | Show(_) | Device(_) | Ask(Prompt::Device) => "circuit-board",
            History | Recover => "history",
            Local(_) => "folder-opened",
            Theme(_) | Ask(Prompt::Theme) => "settings-gear",
            _ => "file",
        }
    }
}

impl Ide {
    pub(crate) fn tree_action(
        &mut self,
        op: crate::ui::TreeAction,
        path: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        use crate::ui::TreeAction::*;
        match op {
            History => self.show_history(path, w, cx),
            Open => self.open(path, None, w, cx),
            Entry => self.act(Action::Entry(path.into()), w, cx),
            Rename => self.ask(Prompt::Rename, path, w, cx),
            Delete => self.delete_path(path, w, cx),
            New | NewFolder => {
                let dir = path.rfind('/').map(|i| &path[..=i]).unwrap_or("");
                self.ask(
                    if matches!(op, New) {
                        Prompt::New
                    } else {
                        Prompt::NewFolder
                    },
                    dir,
                    w,
                    cx,
                )
            }
        }
        cx.notify();
    }

    // The row can be unrelated to the active editor. Keep unaffected
    // buffers and their undo stacks intact across subtree operations.
    fn change_folder(
        &mut self,
        dir: &str,
        new: Option<&str>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> anyhow::Result<()> {
        let old = dir.trim_end_matches('/');
        ensure!(!old.is_empty(), "Choose a folder inside the workspace");
        let prefix = format!("{old}/");
        let files: Vec<_> = self
            .project
            .files
            .keys()
            .filter(|p| p.starts_with(&prefix))
            .cloned()
            .collect();
        let software_changed = files.iter().any(|p| !project::valid_rtl(p));
        self.project.change_folder(old, new)?;
        if let Some(dest) = new {
            self.history.rename(old, dest);
        }
        for path in files {
            self.editors.remove(&path);
            self.pending_symbols.remove(&path);
            self.index.borrow_mut().remove(&path);
            if let Some(dest) = new {
                let target = format!("{dest}{}", &path[old.len()..]);
                self.index
                    .borrow_mut()
                    .add(&target, &self.project.files[&target]);
            }
        }
        self.collapsed.retain(|p| !p.starts_with(&prefix));
        self.project.normalize();
        self.open(&self.project.active.clone(), None, w, cx);
        if let Some(dest) = new {
            self.file_tree
                .reveal(&format!("{dest}/"), &mut self.collapsed);
        }
        self.workspace_edited("Edit", software_changed, cx);
        Ok(())
    }

    fn delete_path(&mut self, path: &str, w: &mut Window, cx: &mut Cx) {
        if path.ends_with('/') {
            let count = self
                .project
                .files
                .keys()
                .filter(|p| p.starts_with(path))
                .count();
            if host(
                "confirm",
                &format!(
                    "Delete {path} and all its contents ({count} files) from this browser workspace?"
                ),
            ) == "yes"
            {
                if let Err(e) = self.change_folder(path, None, w, cx) {
                    self.error(e.to_string());
                }
            }
        } else if self.project.files.contains_key(path)
            && host(
                "confirm",
                &format!("Delete {path} from this browser workspace?"),
            ) == "yes"
        {
            self.project.files.remove(path);
            self.project.breaks.retain(|(p, _)| p != path);
            self.pending_symbols.remove(path);
            self.index.borrow_mut().remove(path);
            self.editors.remove(path);
            self.project.normalize();
            self.open(&self.project.active.clone(), None, w, cx);
            self.workspace_edited("Edit", !project::valid_rtl(path), cx);
        }
    }

    pub fn ask(&mut self, p: Prompt, initial: &str, w: &mut Window, cx: &mut Cx) {
        self.refresh_symbols();
        let mut selection = 0..initial.len();
        let mut initial = initial;
        if p == Prompt::Rename {
            self.rename_from = initial.to_owned();
            let folder = initial.ends_with('/');
            initial = initial.trim_end_matches('/');
            let start = initial.rfind('/').map_or(0, |i| i + 1);
            let end = if folder {
                initial.len()
            } else {
                initial
                    .rfind('.')
                    .filter(|i| *i > start)
                    .unwrap_or(initial.len())
            };
            selection = start..end;
        } else if matches!(p, Prompt::New | Prompt::NewFolder) {
            selection = initial.len()..initial.len();
        }
        self.prompt = Some(p);
        self.select_choice(0);
        self.query.update(cx, |q, cx| {
            q.set_value(initial.to_owned(), w, cx);
            q.focus(w, cx);
            q.set_selected_range(selection, cx);
        });
        cx.notify();
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Cx) {
        self.prompt = None;
        if self.panel_expanded || self.inspector_expanded || self.explorer_expanded {
            self.focus.focus(w, cx);
        } else if let Some(ed) = self.current() {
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
                    ("Open RTL files", Ask(Prompt::RtlFiles)),
                    ("New RTL file", NewRtl),
                    ("New folder", Ask(Prompt::NewFolder)),
                    ("Import folder snapshot", Folder),
                    ("Open workspace ZIP", Import),
                    ("Download workspace ZIP", Zip),
                    ("Save in browser  ·  Ctrl S", Save),
                    ("Rename file", Ask(Prompt::Rename)),
                    ("Local history", History),
                    ("Delete file", Delete),
                    ("Close tab", Close),
                    ("New empty workspace", Empty),
                    ("Open example workspace", Example),
                    ("Share workspace", Share),
                    ("Configure hardware", Hardware),
                    ("Show running board", Board),
                    ("Attach device", Ask(Prompt::Device)),
                ] {
                    add(name.into(), a)
                }
                if self.share_label == "Share" {
                    add("Recover earlier browser workspace".into(), Recover);
                    let saved: Vec<(String, String)> =
                        serde_json::from_str(&host("locals", "")).unwrap_or_default();
                    for (hash, name) in saved {
                        add(format!("Switch to {name}"), Local(hash));
                    }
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
                        ("Toggle Left Activity Bar", ToggleActivityBar),
                        ("Toggle Explorer  ·  Ctrl B", Explorer),
                        ("Toggle output  ·  Ctrl J", Panel),
                    ] {
                        add(name.into(), a)
                    }
                }
            }
            Some(Prompt::Device) => {
                for name in hardware::TEMPLATES {
                    add(name.to_string(), Action::Device(name.to_string()));
                }
                for name in self.project.files.keys().filter(|p| p.ends_with(".ts")) {
                    add(name.clone(), Action::Device(format!("/{name}")));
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
            Some(Prompt::RtlFiles) => {
                add("New RTL file…".into(), NewRtl);
                for path in self.project.files.keys().filter(|p| project::valid_rtl(p)) {
                    add(path.clone(), Open(path.clone()));
                }
                if !self.guest && host("sharing", "") != "yes" {
                    add("Import folder snapshot".into(), Folder);
                    add("Open workspace ZIP".into(), Import);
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
        if let Prompt::Board(field) = p {
            if let Err(e) = self.edit_board(field, &value, w, cx) {
                self.error(e.to_string());
            }
            cx.notify();
            return;
        }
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
            self.inspector_expanded = false;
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
        let old = self.rename_from.clone();
        if p == Prompt::Rename {
            if old.trim_end_matches('/') == path {
                return Ok(());
            }
            if old.ends_with('/') {
                return self.change_folder(&old, Some(path.trim_end_matches('/')), w, cx);
            }
        }
        anyhow::ensure!(
            p != Prompt::Rename || self.project.files.contains_key(&old),
            "Select a workspace file"
        );
        let rtl = project::valid_rtl(&path);
        let rename = p == Prompt::Rename;
        let from_rtl = rename && project::valid_rtl(&old);
        ensure!(
            rename || self.project.files.len() < 1024,
            "Workspace file limit reached"
        );
        if rtl && !from_rtl {
            let files = &self.project.files;
            ensure!(
                files.keys().filter(|p| project::valid_rtl(p)).count() < 300,
                "Workspace limit of 300 RTL files reached"
            );
            ensure!(
                !rename || files[&old].len() <= 4 * 1024 * 1024,
                "RTL files cannot exceed 4 MiB"
            );
        }
        self.project.dirs = self.project.checked_dirs(Some(&path), None)?;
        let text = if p == Prompt::Rename {
            self.history.rename(&old, &path);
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
        } else if path == project::FPGA {
            project::fpga_template(if asm(&self.project.active) {
                &self.project.active
            } else {
                &self.project.entry
            })
        } else if path.ends_with("ember.toml") {
            "[dependencies]\n".into()
        } else {
            String::new()
        };
        self.add_file(path, text, w, cx);
        self.workspace_edited("Edit", !rtl || (rename && !from_rtl), cx);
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
    }

    // Mode follows the active document. Neither side needs to own a second
    // workspace, and switching to a memory image never changes the CPU entry.
    fn switch_source(&mut self, rtl: bool, w: &mut Window, cx: &mut Cx) {
        let files = &self.project.files;
        let path = if rtl {
            files
                .get_key_value(&self.last_rtl)
                .map(|(p, _)| p)
                .or_else(|| {
                    files
                        .keys()
                        .filter(|p| project::valid_rtl(p))
                        .min_by_key(|p| match p.rsplit('/').next() {
                            Some("top.sv" | "top.v") => 0,
                            _ if p.ends_with(".v") || p.ends_with(".sv") => 1,
                            _ => 2,
                        })
                })
        } else {
            files
                .get_key_value(&self.last_software)
                .map(|(p, _)| p)
                .or_else(|| files.get_key_value(&self.project.entry).map(|(p, _)| p))
                .or_else(|| files.keys().find(|p| !project::valid_rtl(p)))
        }
        .cloned();
        if let Some(path) = path
            && path != self.project.active
        {
            self.open(&path, None, w, cx);
        } else if rtl {
            self.ask(Prompt::RtlFiles, "", w, cx);
        } else if self.project.files.keys().all(|p| project::valid_rtl(p)) {
            self.ask(Prompt::New, "main.mbr", w, cx);
        } else {
            self.ask(Prompt::Open, "", w, cx);
        }
    }

    pub fn act(&mut self, a: Action, w: &mut Window, cx: &mut Cx) {
        use Action::*;
        self.release_keyboard();
        let active = self.project.active.clone();
        if matches!(a, Folder | Import | Empty | Example | Recover | Local(_))
            && host("sharing", "") == "yes"
        {
            self.status = "Leave the shared session before switching workspaces".into();
            cx.notify();
            return;
        }
        if matches!(
            a,
            Board
                | Hardware
                | Show(_)
                | History
                | Chat
                | Build
                | Tests
                | Split
                | Explorer
                | ToggleActivityBar
        ) {
            self.inspector_expanded = false;
        }
        if !matches!(a, Explorer | Ask(_) | ToggleActivityBar) {
            self.explorer_expanded = false;
        }
        match a {
            Rtl | Software => self.switch_source(matches!(a, Rtl), w, cx),
            NewRtl => {
                let path = (0..)
                    .map(|n| {
                        if n == 0 {
                            "top.sv".to_string()
                        } else {
                            format!("module{n}.sv")
                        }
                    })
                    .find(|p| !self.project.files.contains_key(p))
                    .unwrap();
                self.ask(Prompt::New, &path, w, cx);
                self.query
                    .update(cx, |q, cx| q.set_selected_range(0..path.len() - 3, cx));
            }
            Ask(p) => self.ask(p, if p == Prompt::Rename { &active } else { "" }, w, cx),
            History => self.show_history(&active, w, cx),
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
                    "Replace this browser workspace? Download a ZIP first to keep a copy.",
                ) == "yes"
                {
                    self.replace_workspace(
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
                self.status = if host("guest", "") == "yes" {
                    "Shared session · Fork locally to keep a copy".into()
                } else {
                    "Saved in this browser".into()
                }
            }
            Close => self.close_tab(&active, w, cx),
            Delete => self.delete_path(&active, w, cx),
            RefreshFolder => {
                self.status =
                    "Folder imports are snapshots. Import again to read disk changes.".into()
            }
            Board => self.panel = crate::Panel::Devices,
            Hardware | Show(crate::Panel::Board) => {
                self.panel = crate::Panel::Board;
                if self.chat_open {
                    self.close_chat(w, cx);
                }
                if !self.panel_expanded && f32::from(w.viewport_size().width) <= 720. {
                    self.toggle_panel_size(w, cx);
                }
            }
            Device(name) => {
                if let Err(e) = self.add_device(&name, w, cx) {
                    self.error(e.to_string());
                }
            }
            Show(panel) => self.panel = panel,
            Share | Recover => {
                let op = match a {
                    Share => "share",
                    _ => "recover",
                };
                let error = host(op, "");
                if !error.is_empty() {
                    self.error(error);
                }
            }
            Local(hash) => {
                host("local", &hash);
            }
            ToggleActivityBar => {
                self.activity_bar = !self.activity_bar;
                host(
                    "activity-bar",
                    if self.activity_bar {
                        "visible"
                    } else {
                        "hidden"
                    },
                );
            }
            Explorer => self.toggle_explorer(w, cx),
            Chat if self.chat_open => self.close_chat(w, cx),
            Chat => {
                self.panel_expanded = false;
                self.start_chat(w, cx);
            }
            Inspector => self.toggle_inspector(w, cx),
            Panel if self.inspector_expanded => {
                self.inspector_expanded = false;
                if self.panel == crate::Panel::Hidden {
                    self.panel = self.last_panel;
                }
            }
            Panel => {
                if self.panel_expanded {
                    self.toggle_panel_size(w, cx);
                }
                self.panel = if self.panel == crate::Panel::Hidden {
                    self.last_panel
                } else {
                    self.last_panel = self.panel;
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
                    self.edited(cx);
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
