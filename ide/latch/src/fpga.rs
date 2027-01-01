//! Native hardware workbench. Board profiles describe reusable wiring.
//! Project constraints are kept independently for each top module.
use super::*;
use crate::device::{Assignment, Device, Port};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
mod deployment;
mod files;
mod view;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Setup,
    Board,
    Pins,
    Summary,
    Issues,
    Timing,
    Logs,
    Files,
}

#[derive(Clone)]
pub enum Pick {
    Device,
    Board,
    Top,
    Frequency,
    Pin(String),
    Standard(String),
    Label(String),
    Store,
}

impl Pick {
    pub fn title(&self) -> String {
        match self {
            Self::Device => "FPGA device".into(),
            Self::Board => "Board library".into(),
            Self::Top => "Hardware top · Independent of simulation".into(),
            Self::Frequency => "Target clock frequency · MHz".into(),
            Self::Pin(name) => format!("Package pin for {name}"),
            Self::Standard(name) => format!("I/O standard for {name}"),
            Self::Label(pin) => format!("Board label for pin {pin}"),
            Self::Store => "Save board profile · New name or update existing".into(),
        }
    }
    pub fn freeform(&self) -> bool {
        matches!(self, Self::Frequency | Self::Label(_) | Self::Store)
    }
    pub fn prompt(&self) -> &'static str {
        match self {
            Self::Frequency => "MHz",
            Self::Store => "Profile name",
            Self::Label(_) => "Pin label · Leave empty to clear",
            _ => "Type to filter…",
        }
    }
}
#[derive(Clone)]
pub enum Action {
    Show,
    Enable,
    Page(Page),
    Auto,
    Build(bool),
    Pack,
    PackLab,
    Route,
    Device(usize),
    Board(Option<usize>),
    Top(String),
    Frequency(f64),
    Pin(String, String),
    Standard(String, String),
    Label(String, String),
    Store(String),
    Import(bool),
    Apply,
    ExportCst,
    Library,
    Reveal(&'static str),
    Save(&'static str),
    CopyLog,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct Profile {
    name: String,
    device: String,
    clock_mhz: f64,
    labels: BTreeMap<String, String>,
    cst: String,
    notes: String,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    project: PathBuf,
    enabled: bool,
    top: String,
    route: bool,
    board: Profile,
    constraints: BTreeMap<String, String>,
}
struct Run {
    build: Arc<hardware::Build>,
    report: reports::Report,
    ports: Vec<Port>,
    version: u64,
    elapsed: f64,
    firmware: Option<String>,
}

/// Actual pipeline stage, not a time estimate. The active stage is one-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareProgress {
    pub label: &'static str,
    pub step: usize,
    pub total: usize,
}

impl HardwareProgress {
    pub const fn firmware() -> Self {
        Self::flash("Building firmware…", 0, true)
    }

    const fn programming(software: bool) -> Self {
        Self::flash("Programming FPGA…", 4, software)
    }

    const fn flash(label: &'static str, hardware_step: usize, software: bool) -> Self {
        let offset = software as usize;
        Self {
            label,
            step: hardware_step + offset,
            total: 4 + offset,
        }
    }
}

// The requested route option belongs to this job. The user can change
// the setting for a queued build while the current synthesis is running.
enum Running {
    Build { route: bool, routing: AtomicBool },
    Pack,
}

impl Running {
    fn build(route: bool) -> Self {
        Self::Build {
            route,
            routing: AtomicBool::new(false),
        }
    }

    fn advance(&self, stage: hardware::Stage) {
        if let Self::Build { routing, .. } = self {
            routing.store(stage == hardware::Stage::Route, Ordering::Relaxed);
        }
    }

    fn progress(&self, flash: Option<bool>) -> HardwareProgress {
        let (label, step, total) = match self {
            Self::Build { routing, .. } if routing.load(Ordering::Relaxed) => {
                ("Place & route…", 2, 2)
            }
            Self::Build { route, .. } => ("Synthesizing…", 1, if *route { 2 } else { 1 }),
            Self::Pack => ("Packing…", if flash.is_some() { 3 } else { 1 }, 1),
        };
        match flash {
            Some(software) => HardwareProgress::flash(label, step, software),
            None => HardwareProgress { label, step, total },
        }
    }
}

pub(super) struct Panel {
    pub board_fraction: f32,
    page: Page,
    config: Settings,
    boards: Vec<Profile>,
    field: Entity<gpui_component::input::TextareaState>,
    tools: hardware::Tools,
    last: Option<Run>,
    firmware_stamp: rom::Stamp,
    firmware_watch: Option<Task<()>>,
    aborted: Option<reports::Report>,
    pub issue_list: ListState,
    version: u64,
    running: Option<Arc<Running>>,
    flight: Option<Arc<deployment::Plan>>,
    auto: bool,
    queued: bool,
    waiting: bool,
    error: Option<String>,
    notice: Option<String>,
}

pub(super) const DEFAULT_BOARD_FRACTION: f32 = 0.38;
pub(super) fn board_split(width: f32, requested: f32) -> f32 {
    // Leave room for the profile actions and the pin label / function columns.
    requested.clamp(320., (width - 440.).max(320.))
}

fn device_for(part: &str) -> Option<&'static Device> {
    device::DEVICES.iter().find(|d| d.part == part)
}
fn valid_clock(n: f64) -> bool {
    n.is_finite() && n > 0. && n <= 100000.
}

impl Panel {
    pub(super) fn stop_auto(&mut self) {
        self.auto = false;
        self.queued = false;
        self.waiting = false;
    }
    pub fn new(w: &mut Window, c: &mut Context<Latch>) -> Self {
        let field = c.new(|c| {
            gpui_component::input::TextareaState::new(w, c)
                .rows(10)
                .placeholder("Paste Gowin CST constraints here or assign pins in the table.")
        });
        c.subscribe_in(&field, w, |s, q, ev, w, c| {
            if matches!(ev, InputEvent::Change) && s.fpga.field == *q {
                let text = q.read(c).value().to_string();
                if s.fpga.text() != text {
                    s.fpga
                        .config
                        .constraints
                        .insert(s.fpga.config.top.clone(), text);
                    s.hardware_setting_changed(w, c);
                }
            }
        })
        .detach();
        Self {
            board_fraction: DEFAULT_BOARD_FRACTION,
            page: Page::Setup,
            config: Settings::default(),
            boards: vec![],
            field,
            tools: Default::default(),
            last: None,
            firmware_stamp: Default::default(),
            firmware_watch: None,
            aborted: None,
            issue_list: ListState::new(0, ListAlignment::Top, px(100.)),
            version: 0,
            running: None,
            flight: None,
            auto: false,
            queued: false,
            waiting: false,
            error: None,
            notice: None,
        }
    }
    fn dev(&self) -> &'static Device {
        device_for(&self.config.board.device).unwrap_or(&device::DEVICES[0])
    }
    fn text(&self) -> &str {
        self.config
            .constraints
            .get(&self.config.top)
            .map(String::as_str)
            .unwrap_or_default()
    }
    fn ports(&self) -> &[Port] {
        self.last
            .as_ref()
            .filter(|r| r.build.top == self.config.top)
            .map(|r| &r.ports[..])
            .unwrap_or_default()
    }
    fn problems(&self) -> Vec<String> {
        if self.ports().is_empty() {
            return vec![];
        }
        device::validate(self.dev(), self.ports(), self.text())
    }
    fn change_text(&mut self, text: String, w: &mut Window, c: &mut Context<Latch>) {
        self.config
            .constraints
            .insert(self.config.top.clone(), text);
        self.sync_field(w, c);
    }
    fn sync_field(&self, w: &mut Window, c: &mut Context<Latch>) {
        let text = self.text().to_owned();
        self.field.update(c, |q, c| q.set_value(text, w, c));
    }
    pub fn report(&self) -> Option<&reports::Report> {
        self.last
            .as_ref()
            .map(|r| &r.report)
            .or(self.aborted.as_ref())
    }
    fn abort_build(&mut self, error: String, reveal: bool) {
        self.last = None;
        self.aborted = Some(reports::Report::aborted(error));
        self.issue_list.reset(1);
        if reveal && self.page == Page::Summary {
            self.page = Page::Issues;
        }
    }
    pub(crate) fn ready(&self) -> bool {
        self.config.enabled
            && self.running.is_none()
            && self.last.as_ref().is_some_and(|r| {
                r.version == self.version
                    && r.build.success
                    && r.build.routed
                    && r.build.pack_blocker.is_none()
                    && r.report.timing_met() != Some(false)
            })
    }
    fn stale(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|r| r.version != self.version)
    }
    fn status(&self) -> String {
        if let Some(stage) = &self.running {
            return stage.progress(None).label.into();
        }
        if self.waiting {
            return "Waiting for edits…".into();
        }
        if self.stale() {
            return "Out of date".into();
        }
        self.report()
            .map_or_else(|| "Ready".into(), reports::Report::summary)
    }
    pub fn indicator(&self, t: Palette) -> Option<Hsla> {
        if !self.config.enabled {
            return None;
        }
        if self.running.is_some() || self.waiting {
            return Some(t.accent);
        }
        if self.error.is_some() || self.aborted.is_some() {
            return Some(t.red);
        }
        if self.stale() {
            return Some(t.amber);
        }
        self.last
            .as_ref()
            .map(|r| if r.build.success { t.green } else { t.red })
    }
    pub fn picker_value(&self, pick: &Pick) -> String {
        match pick {
            Pick::Label(pin) => self
                .config
                .board
                .labels
                .get(pin)
                .cloned()
                .unwrap_or_default(),
            Pick::Store => self.config.board.name.clone(),
            Pick::Frequency => self.config.board.clock_mhz.to_string(),
            _ => String::new(),
        }
    }
    pub fn confirm(&self, pick: &Pick, input: &str) -> Result<Action, String> {
        match pick {
            Pick::Frequency => input
                .parse::<f64>()
                .ok()
                .filter(|n| valid_clock(*n))
                .map(Action::Frequency)
                .ok_or_else(|| "Enter a positive frequency in MHz.".into()),
            Pick::Store if !input.is_empty() && input.len() <= 100 => {
                Ok(Action::Store(input.into()))
            }
            Pick::Store => Err("Enter a profile name up to 100 bytes.".into()),
            Pick::Label(pin) if input.len() <= 80 => Ok(Action::Label(pin.clone(), input.into())),
            _ => Err("Enter a shorter label.".into()),
        }
    }
}
impl Latch {
    pub fn open_hardware(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only {
            return;
        }
        let mut panel = Panel::new(w, c);
        panel.tools = hardware::tools();
        panel.version = self.fpga.version + 1;
        panel.load(&self.source);
        if panel.config.top.is_empty()
            || !self
                .docs
                .iter()
                .any(|d| d.modules.contains(&panel.config.top))
        {
            panel.config.top = self.top.clone();
        }
        panel.sync_field(w, c);
        panel.firmware_stamp = rom::stamp(&self.root);
        panel.firmware_watch = Some(c.spawn_in(w, async move |view, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(750))
                    .await;
                if view
                    .update_in(c, |s, w, c| s.refresh_firmware(w, c))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.cancel_flash(c);
        self.lab.invalidate();
        self.fpga = panel;
    }
    // Exporting a new image is a source edit even though the HDL didn't
    // change. Invalidate playback, tests and pack/flash in the same revision.
    pub(crate) fn refresh_firmware(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only {
            return;
        }
        let stamp = rom::stamp(&self.root);
        if self.fpga.firmware_stamp != stamp {
            self.fpga.firmware_stamp = stamp;
            self.revision += 1;
            if !self.imported {
                self.stale = true;
                self.pause();
                self.paused_at = None;
            }
            self.lab.invalidate();
            self.source_changed(w, c);
            c.notify();
        }
    }
    pub(crate) fn firmware_current(&self) -> bool {
        self.fpga
            .last
            .as_ref()
            .is_some_and(|run| rom::current(&self.root, run.firmware.as_deref()))
    }
    pub fn prepare_hardware_picker(&mut self, pick: &Pick, c: &mut Context<Self>) {
        if matches!(pick, Pick::Board) {
            self.fpga.refresh_library();
        }
        self.show_dock(c);
        self.zoomed = false;
        self.tab = DockTab::Hardware;
        c.notify()
    }
    pub fn hardware_choices(&self, pick: &Pick) -> Vec<controls::Entry> {
        let p = &self.fpga;
        let mut rows = vec![];
        let mut add =
            |name: String, detail: String, a: Action| rows.push((name, detail, Op::Hw(a)));
        match pick {
            Pick::Device => {
                for (i, d) in device::DEVICES.iter().enumerate() {
                    add(
                        d.part.into(),
                        format!("{} · {}", d.family, d.package),
                        Action::Device(i),
                    );
                }
            }
            Pick::Board => {
                add(
                    "Generic device".into(),
                    "No board labels".into(),
                    Action::Board(None),
                );
                for (i, b) in p.boards.iter().enumerate() {
                    add(b.name.clone(), b.device.clone(), Action::Board(Some(i)))
                }
                add(
                    "Import board profile…".into(),
                    "JSON".into(),
                    Action::Import(true),
                );
            }
            Pick::Top => {
                for d in &self.docs {
                    for m in &d.modules {
                        add(m.clone(), label(&d.path), Action::Top(m.clone()))
                    }
                }
            }
            Pick::Pin(name) => {
                add(
                    "Unassigned".into(),
                    "Release pin".into(),
                    Action::Pin(name.clone(), String::new()),
                );
                let occupied = device::parse_cst(p.text());
                let mut pins = device::pins(p.dev()).iter().collect::<Vec<_>>();
                pins.sort_by_key(|pin| {
                    (
                        !p.config.board.labels.contains_key(pin.name),
                        pin.name.parse::<usize>().unwrap_or(0),
                    )
                });
                for pin in pins {
                    let alias = p
                        .config
                        .board
                        .labels
                        .get(pin.name)
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default();
                    let note = occupied
                        .iter()
                        .find(|a| a.pin == pin.name && &a.port != name)
                        .map(|a| format!("Used by {}", a.port))
                        .unwrap_or_else(|| {
                            format!(
                                "Bank {}  {} {}",
                                pin.bank,
                                if pin.clock { "GCLK" } else { "" },
                                pin.function
                            )
                        });
                    add(
                        format!("{}{}", pin.name, alias),
                        note,
                        Action::Pin(name.clone(), pin.name.into()),
                    )
                }
            }
            Pick::Standard(name) => {
                add(
                    "Unset".into(),
                    "Remove IO_TYPE".into(),
                    Action::Standard(name.clone(), String::new()),
                );
                for standard in device::standards(p.dev()) {
                    add(
                        (*standard).into(),
                        "".into(),
                        Action::Standard(name.clone(), (*standard).into()),
                    )
                }
            }
            _ => {}
        }
        rows
    }
    pub fn hardware_changed(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.lab.invalidate();
        self.cancel_flash(c);
        let p = &mut self.fpga;
        p.version += 1;
        p.aborted = None;
        p.error = None;
        p.notice = None;
        p.queued = false;
        p.waiting = false;
        if !p.config.enabled || !p.auto {
            return;
        }
        p.waiting = true;
        let version = p.version;
        c.spawn_in(w, async move |view, c| {
            c.background_executor()
                .timer(Duration::from_millis(1100))
                .await;
            let _ = view.update_in(c, |s, w, c| {
                if s.fpga.version == version && s.fpga.auto && s.fpga.waiting {
                    s.build_hardware(false, w, c)
                }
            });
        })
        .detach()
    }
    fn hardware_setting_changed(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.hardware_changed(w, c);
        self.fpga.persist();
        c.notify()
    }
    pub fn hardware_action(&mut self, a: Action, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only {
            return self.error(LOCAL_TOOLS.into(), c);
        }
        if self.sharing && matches!(a, Action::Auto) {
            return self.error(AUTO_DISABLED.into(), c);
        }
        self.show_dock(c);
        self.zoomed = false;
        self.tab = DockTab::Hardware;
        let p = &mut self.fpga;
        if p.flight.is_some()
            && matches!(
                a,
                Action::Build(_) | Action::Auto | Action::Pack | Action::PackLab
            )
        {
            p.notice = Some(
                "Build & Flash is already running. Cancel it in Lab before starting a new build."
                    .into(),
            );
            c.notify();
            return;
        }
        p.error = None;
        p.notice = None;
        if !p.config.enabled
            && p.config.constraints.is_empty()
            && matches!(
                a,
                Action::Show | Action::Enable | Action::Build(_) | Action::Auto
            )
            && !self.top.is_empty()
            && !self.tests.benches.iter().any(|b| b.top == self.top)
        {
            p.config.top = self.top.clone();
        }
        let mut changed = false;
        match a {
            Action::Show => {
                p.tools = hardware::tools();
            }
            Action::Enable => {
                p.config.enabled = !p.config.enabled;
                if !p.config.enabled {
                    p.auto = false;
                    p.page = Page::Setup;
                }
                changed = true;
            }
            Action::Page(page) => p.page = page,
            Action::Auto => {
                p.config.enabled = true;
                p.auto = !p.auto;
                p.waiting = false;
                p.queued = false;
                p.persist();
                if p.auto {
                    self.build_hardware(false, w, c)
                }
            }
            Action::Build(route) => {
                p.config.enabled = true;
                p.config.route = route;
                p.persist();
                self.build_hardware(true, w, c)
            }
            Action::Route => {
                p.config.route = !p.config.route;
                changed = true
            }
            Action::Top(top) => {
                p.config.top = top;
                p.sync_field(w, c);
                p.last = None;
                changed = true;
            }
            Action::Device(i) => {
                if let Some(d) = device::DEVICES.get(i)
                    && p.config.board.device != d.part
                {
                    p.config.board = Profile {
                        device: d.part.into(),
                        clock_mhz: p.config.board.clock_mhz,
                        ..Default::default()
                    };
                    changed = true;
                }
            }
            Action::Frequency(freq) => {
                p.config.board.clock_mhz = freq;
                changed = true
            }
            Action::Board(i) => {
                let profile = i
                    .and_then(|idx| p.boards.get(idx))
                    .cloned()
                    .unwrap_or_else(|| Profile {
                        device: p.dev().part.into(),
                        clock_mhz: p.config.board.clock_mhz,
                        ..Default::default()
                    });
                p.config.board = profile;
                p.config.enabled = true;
                p.page = Page::Setup;
                changed = true;
            }
            Action::Label(pin, value) => {
                if value.is_empty() {
                    p.config.board.labels.remove(&pin);
                } else {
                    p.config.board.labels.insert(pin, value);
                }
                p.persist();
                p.notice =
                    Some("Label saved for this project. Save the profile to reuse it.".into())
            }
            Action::Pin(ref name, _) | Action::Standard(ref name, _) => {
                let mut item = device::parse_cst(p.text())
                    .into_iter()
                    .find(|a| a.port == *name)
                    .unwrap_or_else(|| Assignment {
                        port: name.clone(),
                        pin: String::new(),
                        standard: String::new(),
                    });
                match a {
                    Action::Pin(_, ref pin) => {
                        if let Some(other) = device::parse_cst(p.text())
                            .iter()
                            .find(|a| !pin.is_empty() && a.pin == *pin && a.port != *name)
                        {
                            p.error = Some(format!(
                                "Pin {pin} is in use by {}. Release it first.",
                                other.port
                            ));
                            return;
                        }
                        if pin.is_empty() {
                            item.standard.clear()
                        }
                        // Board-supplied I/O standards may fill an empty choice.
                        // A user's explicit selection always takes precedence.
                        if !pin.is_empty()
                            && item.standard.is_empty()
                            && let Some(default) = device::parse_cst(&p.config.board.cst)
                                .into_iter()
                                .find(|a| a.pin == *pin)
                        {
                            item.standard = default.standard;
                        }
                        item.pin = pin.clone();
                    }
                    Action::Standard(_, std) => item.standard = std,
                    _ => unreachable!(),
                }
                p.change_text(device::set_assignment(p.text(), &item), w, c);
                changed = true;
            }
            Action::Apply => {
                let (text, count) = device::apply_profile(p.text(), &p.config.board.cst, p.ports());
                p.change_text(text, w, c);
                self.hardware_setting_changed(w, c);
                self.fpga.notice = Some(format!(
                    "Applied {count} matching assignments. Existing assignments were kept."
                ));
            }
            Action::Store(name) => self.save_board(name, w, c),
            Action::Library => p.reveal_library(c),
            Action::Import(profile) => self.import_hardware(profile, w, c),
            Action::ExportCst => self.export_hw("pins.cst", w, c),
            Action::Save(name) => self.export_hw(name, w, c),
            Action::PackLab => self.pack_to(None, w, c),
            Action::Pack => self.export_hw("design.fs", w, c),
            Action::Reveal(name) => {
                if let Some(run) = &p.last {
                    c.reveal_path(&run.build.path(name))
                }
            }
            Action::CopyLog => c.write_to_clipboard(ClipboardItem::new_string(p.log())),
        }
        if changed {
            self.hardware_setting_changed(w, c)
        }
        c.notify();
    }

    fn build_hardware(&mut self, reveal: bool, w: &mut Window, c: &mut Context<Self>) {
        self.lab.invalidate();
        self.refresh_firmware(w, c);
        let p = &mut self.fpga;
        p.waiting = false;
        if reveal {
            p.page = Page::Summary;
        }
        if p.running.is_some() {
            p.queued = true;
            return;
        }
        if !p.config.enabled {
            return;
        }
        if p.config.top.is_empty() {
            p.config.top = self.top.clone();
            p.sync_field(w, c);
        }
        if p.config.top.is_empty() {
            p.abort_build("Choose a hardware top module first.".into(), reveal);
            return;
        }
        p.error = None;
        p.notice = p
            .flight
            .as_ref()
            .map(|_| "Build & Flash · Preparing a temporary SRAM load. Cancel in Lab.".to_owned());
        let version = p.version;
        let marker = Arc::new(Running::build(p.config.route));
        p.running = Some(marker.clone());
        let watch = marker.clone();
        c.spawn_in(w, async move |view, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let keep = view
                    .update_in(c, |s, _, c| {
                        if s.fpga.active(&watch) {
                            c.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        let mut request = hardware::Request {
            root: None,
            top: p.config.top.clone(),
            device: p.dev().part.into(),
            route: p.config.route,
            cst: Some(p.text().into()),
            freq_mhz: p.config.board.clock_mhz,
            files: vec![],
        };
        let root = self.root.clone();
        let buffers = self.buffers(c);
        c.spawn_in(w, async move |view, c| {
            let progress = marker.clone();
            let result: Result<Run> = c
                .background_executor()
                .spawn(async move {
                    let begin = std::time::Instant::now();
                    let dir = tempfile::tempdir()?;
                    let base = dir.path().canonicalize()?;
                    let (staged, firmware) = project::stage_buffers(&base, &root, buffers)?;
                    request.root = Some(base.clone());
                    request.files = staged.into_iter().map(|(path, _)| path).collect();
                    let mut build = hardware::build(request, |step| progress.advance(step))
                        .map_err(anyhow::Error::msg)?;
                    build.root = root.join(build.root.strip_prefix(&base).unwrap_or(Path::new("")));
                    let report = reports::Report::parse(&build);
                    let ports = fs::File::open(build.path("synth.json"))
                        .ok()
                        .and_then(|f| serde_json::from_reader(std::io::BufReader::new(f)).ok())
                        .map(|j| device::ports(&j, &build.top))
                        .unwrap_or_default();
                    Ok(Run {
                        build: Arc::new(build),
                        report,
                        ports,
                        version,
                        elapsed: begin.elapsed().as_secs_f64(),
                        firmware,
                    })
                })
                .await;
            let _ = view.update_in(c, |s, w, c| {
                if !s.fpga.active(&marker) {
                    return;
                }
                s.refresh_firmware(w, c);
                let p = &mut s.fpga;
                p.running = None;
                if p.version == version {
                    match result {
                        Ok(run) => {
                            if reveal && !run.build.success && p.page == Page::Summary {
                                p.page = if !run.build.routed
                                    && !run.ports.is_empty()
                                    && !device::validate(p.dev(), &run.ports, p.text()).is_empty()
                                {
                                    Page::Pins
                                } else {
                                    Page::Issues
                                };
                            }
                            p.aborted = None;
                            p.issue_list.reset(run.report.issue_count());
                            p.last = Some(run)
                        }
                        Err(e) => p.abort_build(format!("{e:#}"), reveal),
                    }
                }
                if std::mem::take(&mut p.queued) {
                    s.cancel_flash(c);
                    s.build_hardware(false, w, c)
                } else if p.flight.is_some() {
                    s.route_for_flash_finished(w, c)
                }
                c.notify()
            });
        })
        .detach();
        c.notify()
    }
}
impl Panel {
    fn active(&self, marker: &Arc<Running>) -> bool {
        self.running
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, marker))
    }
    fn log(&self) -> String {
        let Some(run) = &self.last else {
            return String::new();
        };
        let mut log = run.build.log.clone();
        if let Ok(pack) = fs::read_to_string(run.build.path("pack.log")) {
            log.push_str("\nPacking\n");
            log.push_str(&pack);
        }
        log
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_BOARD_FRACTION, HardwareProgress, Running, board_split, hardware::Stage};

    #[test]
    fn progress_tracks_the_requested_pipeline_and_real_pack_stage() {
        let count = |p: HardwareProgress| (p.step, p.total);
        assert_eq!(count(Running::build(false).progress(None)), (1, 1));
        let build = Running::build(true);
        build.advance(Stage::Synthesis);
        assert_eq!(count(build.progress(None)), (1, 2));
        assert_eq!(count(build.progress(Some(false))), (1, 4));
        assert_eq!(count(HardwareProgress::firmware()), (1, 5));
        assert_eq!(count(build.progress(Some(true))), (2, 5));
        build.advance(Stage::Route);
        assert_eq!(count(build.progress(None)), (2, 2));
        assert_eq!(count(build.progress(Some(false))), (2, 4));
        assert_eq!(count(build.progress(Some(true))), (3, 5));
        let pack = Running::Pack;
        assert_eq!(pack.progress(None).label, "Packing…");
        assert_eq!(count(pack.progress(None)), (1, 1));
        assert_eq!(count(pack.progress(Some(false))), (3, 4));
        assert_eq!(count(pack.progress(Some(true))), (4, 5));
        assert_eq!(count(HardwareProgress::programming(false)), (4, 4));
        assert_eq!(count(HardwareProgress::programming(true)), (5, 5));
    }

    #[test]
    fn both_board_columns_remain_readable_after_drag_and_resize() {
        for w in [940., 1260., 1800.] {
            let default = w * DEFAULT_BOARD_FRACTION;
            assert_eq!(board_split(w, default), default);
            assert_eq!(board_split(w, 0.), 320.);
            assert_eq!(board_split(w, w), w - 440.);
            assert_eq!(board_split(w, w * 0.5), w * 0.5);
        }
    }
}
