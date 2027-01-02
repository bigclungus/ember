use super::*;
use fpga::{Action as HardwareAction, Pick as HardwarePick};
#[derive(Clone)]
pub enum Op {
    Open,
    NewFile,
    NewBench,
    Hw(HardwareAction),
    NewProject,
    Save,
    SaveAll,
    SaveAs,
    Import,
    Export,
    Reveal,
    Example,
    Probe,
    Load(PathBuf),
    Tab(usize),
    CloseTab,
    Line(usize, usize),
    Break(usize, usize),
    Folder(String),
    Scope(String),
    Run,
    Back,
    Step,
    Restart,
    Loop,
    Format,
    Definition,
    History(bool),
    Tests,
    Lab,
    RunTests(bool),
    AutoTest,
    ChooseBench(Option<String>),
    CopyTests,
    Lint,
    Build,
    Target(usize, String),
    Release,
    Drive(String, u64),
    Right,
    Dock,
    Focus,
    Find,
    ShowConsole(bool),
    Memory(Option<String>),
    MemoryPage(usize),
    MemoryFormat(MemoryFormat),
    Inspect(bool),
    Signal(usize),
    Pin(usize),
    Track(usize),
    ZoomIn,
    ZoomOut,
    Fit,
    Radix,
    Copy,
    Modal(Popup),
    Dismiss,
    Help,
    Jump,
    ToggleBreak,
}
#[derive(Clone)]
pub enum Popup {
    Commands,
    Hardware(HardwarePick),
    Project,
    Targets,
    Memories,
    MemoryAddress,
    Benches,
    Files,
    Cycles,
    Value(String, usize),
    Jump,
    Time,
    Board,
}
pub type Entry = (String, String, Op);
pub fn commands() -> Vec<Entry> {
    use Op::*;
    vec![
        ("Run / pause", "⌘R", Run),
        ("Build simulation", "⌘B", Build),
        ("Lint project", "⌘L", Lint),
        ("Step one edge", "F10", Step),
        ("Previous edge", "⇧F10", Back),
        ("Restart with inputs", "⇧⌘R", Restart),
        ("Toggle loop playback", "⌥⌘R", Loop),
        ("Show testbenches", "", Tests),
        ("Run testbench", "⌘U", RunTests(false)),
        ("Run all testbenches", "⇧⌘U", RunTests(true)),
        ("Select testbench…", "", Modal(Popup::Benches)),
        ("Toggle auto-run tests", "", AutoTest),
        ("Format document", "⇧⌘I", Format),
        ("Go to definition", "F12", Definition),
        ("Navigate back", "⌥⌘←", History(false)),
        ("Navigate forward", "⌥⌘→", History(true)),
        ("Show RTL memory", "", Memory(None)),
        ("Go to time…", "", Modal(Popup::Time)),
        ("Select top module…", "", Modal(Popup::Targets)),
        ("Set simulation length…", "", Modal(Popup::Cycles)),
        ("Release input overrides", "", Release),
        ("FPGA lab and UART console", "", Lab),
        (
            "Pack routed design for FPGA lab",
            "",
            Hw(HardwareAction::PackLab),
        ),
        ("Show hardware", "⌘3", Hw(HardwareAction::Show)),
        (
            "Synthesize hardware",
            "⌥⌘B",
            Hw(HardwareAction::Build(false)),
        ),
        (
            "Synthesize, place and route",
            "⇧⌘B",
            Hw(HardwareAction::Build(true)),
        ),
        ("Pack and save bitstream…", "", Hw(HardwareAction::Pack)),
        (
            "Choose FPGA device…",
            "",
            Modal(Popup::Hardware(HardwarePick::Device)),
        ),
        (
            "Choose board profile…",
            "",
            Modal(Popup::Hardware(HardwarePick::Board)),
        ),
        (
            "Save board profile…",
            "",
            Modal(Popup::Hardware(HardwarePick::Store)),
        ),
        (
            "Import pin constraints…",
            "",
            Hw(HardwareAction::Import(false)),
        ),
        (
            "Toggle automatic hardware builds",
            "",
            Hw(HardwareAction::Auto),
        ),
        ("Toggle breakpoint", "F9", ToggleBreak),
        ("Open file or folder…", "⌘O", Open),
        ("New file…", "⌘N", NewFile),
        ("New testbench…", "", NewBench),
        ("New project…", "⇧⌘N", NewProject),
        ("Quick open…", "⌘P", Modal(Popup::Files)),
        ("Save", "⌘S", Save),
        ("Save all", "⌥⌘S", SaveAll),
        ("Save as…", "", SaveAs),
        ("Reveal project folder", "", Reveal),
        ("Find in file", "⌘F", Find),
        ("Go to line…", "⌃G", Jump),
        ("Import VCD…", "", Import),
        ("Export VCD…", "", Export),
        ("Focus editor", "", Focus),
        ("Toggle inspector", "⌘2", Right),
        ("Toggle bottom panel", "⌘J", Dock),
        ("Open counter example", "", Example),
        ("Open Tang Nano 20K UART probe example", "", Probe),
        ("Keyboard shortcuts & controls", "", Help),
    ]
    .into_iter()
    .map(|(n, k, a)| {
        (
            n.into(),
            if cfg!(target_os = "macos") {
                k.into()
            } else {
                k.replace("⌘", "Ctrl+")
                    .replace("⇧", "Shift+")
                    .replace("⌥", "Alt+")
            },
            a,
        )
    })
    .collect()
}

impl Latch {
    // Scope these bindings to the RTL editor, so F10 in the software
    // debugger never advances a waveform (and vice versa).
    pub fn shortcut(&self, key: &Keystroke) -> Option<Op> {
        use Op::*;
        let m = key.modifiers;
        let cmd = m.platform || (m.control && !cfg!(target_os = "macos"));
        let k = key.key.as_str();
        Some(match k {
            "f1" => Modal(Popup::Commands),
            "f9" => ToggleBreak,
            "f10" if m.shift => Back,
            "f10" => Step,
            "f12" => Definition,
            "g" if m.control => Jump,
            _ if !cmd => return None,
            "k" => Modal(Popup::Commands),
            "p" => Modal(Popup::Files),
            "n" if m.shift => NewProject,
            "n" => NewFile,
            "s" if m.alt => SaveAll,
            "s" if m.shift => SaveAs,
            "s" => Save,
            "o" => Open,
            "w" => CloseTab,
            "b" if m.alt => Hw(HardwareAction::Build(false)),
            "b" if m.shift => Hw(HardwareAction::Build(true)),
            "b" => Build,
            "l" => Lint,
            "r" if m.shift => Restart,
            "r" if m.alt => Loop,
            "r" => Run,
            "u" => RunTests(m.shift),
            "left" if m.alt => History(false),
            "right" if m.alt => History(true),
            "i" if m.shift => Format,
            "f" if m.shift => Focus,
            "j" => Dock,
            "2" => Right,
            "3" => Hw(HardwareAction::Show),
            "4" => Lab,
            "0" => Fit,
            _ => return None,
        })
    }
    pub fn entries(&self, c: &App) -> Vec<Entry> {
        let mut all = match &self.modal {
            Some(Popup::Commands) => commands(),
            Some(Popup::Hardware(pick)) => self.hardware_choices(pick),
            Some(Popup::Project) if self.memory_only || self.sharing => vec![
                ("Go to file…".into(), "⌘P".into(), Op::Modal(Popup::Files)),
                ("New file…".into(), "⌘N".into(), Op::NewFile),
                ("New testbench…".into(), "".into(), Op::NewBench),
            ],
            Some(Popup::Project) => vec![
                ("Open file or folder…".into(), "⌘O".into(), Op::Open),
                ("New project…".into(), "⇧⌘N".into(), Op::NewProject),
                ("New file…".into(), "⌘N".into(), Op::NewFile),
                ("Reveal project folder".into(), "".into(), Op::Reveal),
                ("Counter".into(), "Example".into(), Op::Example),
                (
                    "Tang Nano 20K UART probe".into(),
                    "Example".into(),
                    Op::Probe,
                ),
            ],
            Some(Popup::Files) => self
                .docs
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    (
                        label(&d.path),
                        d.path
                            .strip_prefix(&self.root)
                            .unwrap_or(&d.path)
                            .display()
                            .to_string(),
                        Op::Tab(i),
                    )
                })
                .collect(),
            Some(Popup::Targets) => self
                .docs
                .iter()
                .enumerate()
                .flat_map(|(i, d)| {
                    d.modules
                        .iter()
                        .map(move |m| (m.clone(), label(&d.path), Op::Target(i, m.clone())))
                })
                .collect(),
            Some(Popup::Memories) => self
                .browser
                .memories(&self.trace)
                .iter()
                .map(|m| (m.path.clone(), m.shape(), Op::Memory(Some(m.path.clone()))))
                .collect(),
            Some(Popup::Benches) => self.bench_choices(),
            Some(Popup::Board) => self
                .trace
                .signals
                .iter()
                .enumerate()
                .map(|(i, v)| (v.path.clone(), format!("{} bit", v.width), Op::Pin(i)))
                .collect(),
            _ => vec![],
        };
        if self.memory_only || self.sharing {
            all.retain(|(_, _, op)| {
                !matches!(
                    op,
                    Op::Open
                        | Op::Import
                        | Op::Example
                        | Op::Probe
                        | Op::Load(_)
                        | Op::NewProject
                        | Op::SaveAs
                        | Op::Export
                        | Op::AutoTest
                        | Op::Hw(HardwareAction::Auto)
                )
            });
        }
        let q = self.query.read(c).value().to_lowercase();
        if !q.is_empty() {
            all.retain(|(a, b, _)| format!("{a} {b}").to_lowercase().contains(&q))
        }
        all
    }
    pub fn confirm(&mut self, w: &mut Window, c: &mut Context<Self>) {
        let Some(kind) = self.modal.clone() else {
            return;
        };
        let value = self.query.read(c).value();
        let n = value.trim().parse::<usize>().ok();
        let action = match kind {
            Popup::Hardware(ref pick) if pick.freeform() => {
                match self.fpga.confirm(pick, value.trim()) {
                    Ok(action) => Op::Hw(action),
                    Err(msg) => {
                        self.message = msg;
                        c.notify();
                        return;
                    }
                }
            }
            Popup::Cycles => {
                if let Some(n @ 1..=10000) = n {
                    self.cycles = n;
                    self.stale = true;
                    self.revision += 1;
                    self.source_changed(w, c);
                    Op::Build
                } else {
                    self.message = "Enter 1 to 10,000 cycles.".into();
                    c.notify();
                    return;
                }
            }
            Popup::Value(name, width) => match project::parse_value(&value, width) {
                Ok(v) => Op::Drive(name, v),
                Err(e) => {
                    self.message = e.to_string();
                    c.notify();
                    return;
                }
            },
            Popup::Jump => {
                if let Some(n) = n.filter(|n| *n > 0) {
                    Op::Line(self.active, n)
                } else {
                    self.message = "Enter a positive line number.".into();
                    c.notify();
                    return;
                }
            }
            Popup::MemoryAddress => {
                if !self.jump_memory(value.trim()) {
                    self.message = "Index not found. Use decimal, 0x hex or [row][column].".into();
                    c.notify();
                    return;
                }
                Op::Dismiss
            }
            Popup::Time => {
                if let Some(n) = n
                    && n as u64 <= self.trace.duration_ns
                {
                    self.pause();
                    self.seek(n as u64, c);
                    Op::Dismiss
                } else {
                    self.message = format!("Enter a time up to {} ns.", self.trace.duration_ns);
                    c.notify();
                    return;
                }
            }
            _ => {
                if let Some((_, _, a)) = self.entries(c).get(self.selected) {
                    a.clone()
                } else {
                    return;
                }
            }
        };
        self.perform(action, w, c)
    }
    pub fn perform(&mut self, op: Op, w: &mut Window, c: &mut Context<Self>) {
        use Op::*;
        if !matches!(op, Drive(..) | Dismiss) {
            self.resume_drive = false;
        }
        if self.modal.take().is_some() {
            self.focus(w, c)
        }
        match op {
            Lab => {
                self.zoomed = false;
                self.show_dock(c);
                self.tab = DockTab::Lab;
                self.start_lab(w, c);
            }
            Hw(action) => self.hardware_action(action, w, c),
            Modal(Popup::Hardware(_)) if self.memory_only => self.error(LOCAL_TOOLS.into(), c),
            Modal(kind) => {
                self.resume_drive = self.playing && matches!(&kind, Popup::Value(..));
                if !matches!(&kind, Popup::Benches | Popup::Hardware(_)) {
                    self.pause();
                }
                if matches!(&kind, Popup::Benches) {
                    self.discover(c);
                }
                if let Popup::Hardware(pick) = &kind {
                    self.prepare_hardware_picker(pick, c);
                }
                self.message.clear();
                self.selected = 0;
                self.choice_scroll.set_offset(point(px(0.), px(0.)));
                let placeholder = match &kind {
                    Popup::Hardware(pick) => pick.prompt(),
                    Popup::Cycles => "Clock cycles (1–10,000)",
                    Popup::MemoryAddress => "Word index, e.g. 42, 0x2a or [2][7]",
                    Popup::Time => "Time in ns",
                    Popup::Value(..) => "Decimal, 0x hex or 0b binary",
                    Popup::Jump => "Line number",
                    _ => "Type to filter…",
                };
                let previous = if let Popup::Hardware(pick) = &kind {
                    self.fpga.picker_value(pick)
                } else {
                    String::new()
                };
                self.modal = Some(kind);
                self.query.update(c, |q, c| {
                    q.set_placeholder(placeholder, w, c);
                    q.set_value(previous.clone(), w, c);
                    q.focus(w, c)
                });
                if !previous.is_empty() {
                    w.dispatch_action(Box::new(gpui_component::input::SelectAll), c);
                }
            }
            Dismiss => {
                if std::mem::take(&mut self.resume_drive) && !self.playing {
                    self.play(w, c)
                }
            }
            Open | Import => self.pick(op, w, c),
            Load(_) | Example | Probe => self.leave(op, w, c),
            NewFile | NewBench | NewProject | SaveAs | Export => self.output(op, w, c),
            Save | SaveAll if self.memory_only => c.emit(SaveWorkspace),
            Save | SaveAll => {
                let r = if matches!(op, Save) {
                    self.save_one(self.active, w, c)
                } else {
                    self.save_all(w, c)
                };
                if let Err(e) = r {
                    self.error(format!("{e:#}"), c)
                }
            }
            Reveal if self.memory_only => self.error("This workspace is in memory.".into(), c),
            Reveal => {
                if let Some(d) = self.docs.get(self.active) {
                    c.reveal_path(&d.path)
                } else {
                    c.reveal_path(&self.root)
                }
            }
            Right => {
                self.right = self.zoomed || !self.right;
                self.zoomed = false;
            }
            Dock => {
                if self.zoomed || !self.dock || self.share_open {
                    self.show_dock(c);
                } else {
                    self.dock = false;
                }
                self.zoomed = false;
                if self.dock && self.tab == DockTab::Lab {
                    self.start_lab(w, c);
                }
            }
            Focus => self.zoomed = !self.zoomed,
            Inspect(b) => {
                self.zoomed = false;
                self.right = true;
                self.inspect = b;
                if !b {
                    self.watched = None;
                    self.sync_editor(c)
                }
            }
            Memory(path) => {
                self.tab = DockTab::Memory;
                self.show_dock(c);
                self.zoomed = false;
                if let Some(path) = path {
                    self.memory.select(path);
                }
            }
            MemoryPage(pos) => self.memory.page(pos),
            MemoryFormat(format) => self.memory.format = format,
            ShowConsole(b) => {
                self.tab = if b { DockTab::Console } else { DockTab::Waves };
                self.show_dock(c);
                self.zoomed = false
            }
            Tab(i) => self.activate(i, None, w, c),
            Line(i, n) => self.navigate(i, n, 1, w, c),
            Break(i, n) => self.breakpoint(i, n, c),
            ToggleBreak => {
                if let Some(doc) = self.docs.get(self.active) {
                    let n = doc.editor.read(c).position(c).0;
                    self.breakpoint(self.active, n, c)
                }
            }
            CloseTab => self.close_document(self.active, w, c),
            Scope(scope) => {
                self.zoomed = false;
                self.right = true;
                self.inspect = true;
                self.watched = None;
                self.search.update(c, |v, c| v.set_value(scope + ".", w, c));
                self.sync_editor(c)
            }
            Folder(name) => {
                if !self.collapsed.remove(&name) {
                    self.collapsed.insert(name);
                }
            }
            Find => {
                if let Some(d) = self.docs.get(self.active) {
                    d.editor.update(c, |e, c| e.find(w, c))
                }
            }
            Run => self.play(w, c),
            Back => self.step(false, c),
            Step => self.step(true, c),
            Restart => self.rewind(w, c),
            Loop => self.looped = !self.looped,
            Format | Definition => {
                if let Some(d) = self.docs.get(self.active)
                    && matches!(
                        d.path.extension().and_then(|s| s.to_str()),
                        Some("v" | "sv" | "vh" | "svh")
                    )
                {
                    d.editor.update(c, |e, c| {
                        if matches!(op, Format) {
                            e.format(c);
                        } else {
                            e.go_to_definition(w, c);
                        }
                    });
                }
            }
            History(f) => self.history(f, w, c),
            Tests => self.show_tests(c),
            RunTests(all) => {
                self.show_tests(c);
                self.run_tests(all, w, c);
            }
            AutoTest => self.toggle_auto(w, c),
            ChooseBench(name) => self.select_bench(name, w, c),
            CopyTests => self.copy_tests(c),
            Lint => self.build(true, false, w, c),
            Build => self.build(false, false, w, c),
            Target(i, name) => {
                if !self.busy {
                    let Some(line) = self
                        .docs
                        .get(i)
                        .and_then(|d| d.lines.iter().find(|(m, _)| m == &name))
                        .map(|p| p.1)
                    else {
                        return;
                    };
                    self.navigate(i, line, 1, w, c);
                    if self.top == name && !self.imported && !self.stale {
                        return;
                    }
                    self.top = name;
                    self.changed_top(w, c);
                    self.drives.clear();
                    self.board = None;
                    self.watched = None;
                    self.stale = true;
                    self.now = 0;
                    self.build(false, false, w, c)
                }
            }
            Release => {
                if !self.busy && !self.imported && !self.drives.is_empty() {
                    self.drives.clear();
                    self.build(false, self.playing, w, c)
                }
            }
            Drive(name, v) => self.drive(name, v, w, c),
            Pin(i) => {
                self.board = Some(i);
                self.perform(Inspect(false), w, c)
            }
            Signal(i) => {
                self.watched = Some(i);
                self.sync_editor(c);
                self.inspect = true;
                self.waves.update(c, |v, c| v.show_signal(i, c));
                self.show_dock(c);
                self.tab = DockTab::Waves
            }
            Track(i) => self.waves.update(c, |v, c| v.toggle_signal(i, c)),
            ZoomIn | ZoomOut | Fit | Radix => {
                self.show_dock(c);
                self.tab = DockTab::Waves;
                self.waves.update(c, |v, c| match op {
                    ZoomIn => v.zoom_in(c),
                    ZoomOut => v.zoom_out(c),
                    Fit => v.fit(c),
                    _ => v.cycle_radix(c),
                })
            }
            Copy => c.write_to_clipboard(ClipboardItem::new_string(self.log.clone())),
            Jump => self.perform(Modal(Popup::Jump), w, c),
            Help => {
                drop(w.prompt(PromptLevel::Info,"Ember · RTL controls",Some("⌘K   Commands        ⌘P   Open file in project\n⌘B   Save and build        ⌘R   Run or pause\nF10   Next edge        ⇧F10   Previous edge\nF9   Toggle breakpoint on a covered line\n⌥⌘R   Loop playback        ⌘U   Run testbench\n⌘Click or F12   Definition        ⌥⌘←   Go back\n⇧⌘I   Format document\nCtrl Space   Complete identifier        ⌘/   Comment lines\n\nSelect an RTL top to drive inputs, or a testbench to run its own stimulus. Drag across waveforms to seek. Option-click places a time reference. Use Inspect to choose traces and pin a bus to the board.\n\nOnly run trusted HDL. Builds use the local Verilator toolchain."),&["Done"],c));
            }
        }
        c.notify()
    }
}
