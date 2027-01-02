mod board;
pub mod check;
mod controls;
mod device;
mod editor;
mod engine;
mod files;
mod fpga;
mod hardware;
mod inspect;
mod lab;
mod memory;
#[path = "../../src/memory_grid.rs"]
mod memory_grid;
mod memory_trace;
pub use memory::Format as MemoryFormat;
mod palette;
mod project;
mod reports;
pub mod rom;
#[path = "../../src/selection.rs"]
mod selection;
mod shared;
mod sim;
mod testing;
mod ui;
mod waves;

pub use controls::{Op, Popup, commands};
pub use fpga::{Action as HardwareAction, HardwareProgress};
pub use lab::Account;
pub use project::{allowed as supports, bench_template, template};
pub use shared::{NewSource, SaveWorkspace, SharedHistory, ShowDock};
mod embedded;
use editor::{Editor, EditorEvent};
pub use embedded::Tab;
use gpui::{prelude::*, *};
use gpui_component::input::{InputEvent, InputState};
use palette::*;
use project::{Session, label};
use sim::{Drive, Trace};
#[cfg(test)]
#[allow(unused_imports)]
use std::prelude::v1::test;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use waves::{WaveEvent, Waves};

const LOCAL_TOOLS: &str = "Open the design in a trusted local folder to run RTL tools.";
const AUTO_DISABLED: &str = "Automatic builds and tests are disabled for shared RTL. Run trusted code manually from a local folder.";

struct Document {
    path: PathBuf,
    saved: String,
    new_file: bool,
    dirty: bool,
    editor: Entity<Editor>,
    modules: Vec<String>,
    lines: Vec<(String, usize)>,
    breaks: Vec<usize>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Divider {
    Right,
    Board,
    Bottom,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DockTab {
    #[default]
    Waves,
    Memory,
    Console,
    Tests,
    Hardware,
    Lab,
}
pub struct Latch {
    viewport: Option<Bounds<Pixels>>,
    suspended: bool,
    memory_only: bool,
    sharing: bool,
    share_open: bool,
    docs: Vec<Document>,
    active: usize,
    tabs: Vec<usize>,
    root: PathBuf,
    source: PathBuf,
    top: String,
    cycles: usize,
    drives: Vec<Drive>,
    pristine: bool,
    right: bool,
    dock: bool,
    inspect: bool,
    tab: DockTab,
    browser: inspect::Browser,
    memory: memory::Panel,
    tests: testing::Suite,
    fpga: fpga::Panel,
    lab: lab::Lab,
    right_width: f32,
    back_stack: Vec<(usize, usize, usize)>,
    forward_stack: Vec<(usize, usize, usize)>,
    looped: bool,
    resume_drive: bool,
    collapsed: HashSet<String>,
    dock_height: f32,
    resizing: Option<Divider>,
    zoomed: bool,
    modal: Option<Popup>,
    query: Entity<InputState>,
    choice_scroll: ScrollHandle,
    search: Entity<InputState>,
    selected: usize,
    message: String,
    waves: Entity<Waves>,
    trace: Arc<Trace>,
    scopes: Vec<(String, bool)>,
    now: u64,
    board: Option<usize>,
    watched: Option<usize>,
    job: u64,
    busy: bool,
    stale: bool,
    playing: bool,
    paused_at: Option<(usize, usize)>,
    play_id: u64,
    revision: u64,
    log: String,
    failed: bool,
    tool: Option<PathBuf>,
    diagnostics: Vec<(usize, usize, String)>,
    imported: bool,
    last_error: Option<String>,
}
impl Latch {
    pub fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let account = cx.new(Account::new);
        Self::new_with_account(path, account, window, cx)
    }

    pub fn new_with_account(
        path: Option<PathBuf>,
        account: Entity<Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::initialize(path, account, false, window, cx)
    }

    /// Shared guests and named workspaces have no local project root.
    pub fn new_shared(
        account: Entity<Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::initialize(None, account, true, window, cx)
    }

    fn initialize(
        path: Option<PathBuf>,
        account: Entity<Account>,
        memory_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let waves = cx.new(|_| Waves::new());
        let session = if memory_only {
            Session::default()
        } else {
            Session::read()
        };
        let query =
            cx.new(|cx| InputState::new(window, cx).validate(|s, _| !s.contains(['\n', '\r'])));
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .validate(|s, _| !s.contains(['\n', '\r']))
                .placeholder("Filter signals…")
        });
        let mut this = Self {
            docs: vec![],
            active: 0,
            tabs: vec![],
            root: PathBuf::new(),
            source: PathBuf::new(),
            top: String::new(),
            cycles: 20,
            drives: vec![],
            pristine: false,
            viewport: None,
            suspended: false,
            memory_only,
            sharing: false,
            share_open: false,
            right: true,
            dock: true,
            inspect: false,
            tab: DockTab::Waves,
            memory: memory::Panel::default(),
            browser: inspect::Browser::new(window, cx),
            tests: testing::Suite::default(),
            fpga: fpga::Panel::new(window, cx),
            lab: lab::Lab::new(account, window, cx),
            right_width: if session.right >= 230. {
                session.right
            } else {
                266.
            },
            back_stack: vec![],
            forward_stack: vec![],
            looped: session.looped,
            resume_drive: false,
            collapsed: HashSet::new(),
            dock_height: if session.dock >= 120. {
                session.dock
            } else {
                220.
            },
            resizing: None,
            zoomed: false,
            modal: None,
            query,
            choice_scroll: ScrollHandle::new(),
            search,
            selected: 0,
            message: String::new(),
            waves,
            trace: Arc::default(),
            scopes: vec![],
            now: 0,
            board: None,
            watched: None,
            job: 0,
            busy: false,
            stale: true,
            playing: false,
            paused_at: None,
            play_id: 0,
            revision: 0,
            log: String::new(),
            failed: false,
            tool: if memory_only { None } else { sim::available() },
            diagnostics: vec![],
            imported: false,
            last_error: None,
        };

        cx.subscribe_in(&this.waves, window, |s, _, ev, w, cx| match *ev {
            WaveEvent::PinsChanged => s.sync_wave_controls(w, cx),
            WaveEvent::Seek(t) => {
                s.pause();
                s.seek(t, cx)
            }
            WaveEvent::Select(i) => {
                s.inspect = true;
                s.right = true;
                s.watched = Some(i);
                s.sync_editor(cx);
                s.search.update(cx, |a, c| a.set_value("", w, c));
                cx.notify()
            }
        })
        .detach();
        cx.subscribe_in(&this.query, window, |s, _, e, w, c| match e {
            InputEvent::Change => {
                s.choice_scroll.set_offset(point(px(0.), px(0.)));
                s.selected = 0;
                s.message.clear();
                c.notify()
            }
            InputEvent::PressEnter { .. } => s.confirm(w, c),
            _ => {}
        })
        .detach();
        cx.subscribe(&this.search, |_, _, _: &InputEvent, c| c.notify())
            .detach();
        if !memory_only
            && let Err(e) = path
                .map_or_else(project::example, Ok)
                .and_then(|p| this.open(p, Some(&session), window, cx))
        {
            this.error(format!("{e:#}"), cx);
        }
        this
    }
    fn error(&mut self, error: String, cx: &mut Context<Self>) {
        self.last_error = Some(error.lines().next().unwrap_or("Error").to_string());
        self.failed = true;
        self.log = error;
        self.tab = DockTab::Console;
        self.show_dock(cx);
        self.zoomed = false;
        self.pause();
        cx.notify()
    }
    fn session(&self) -> Session {
        Session {
            path: self.source.clone(),
            file: self
                .docs
                .get(self.active)
                .map(|d| d.path.clone())
                .unwrap_or_default(),
            top: self.top.clone(),
            cycles: self.cycles,
            breaks: self
                .docs
                .iter()
                .map(|d| (d.path.clone(), d.breaks.clone()))
                .collect(),
            dock: self.dock_height,
            right: self.right_width,
            looped: self.looped,
            bench: self.tests.selected.clone(),
        }
    }
    pub fn focus(&self, w: &mut Window, c: &mut Context<Self>) {
        if let Some(d) = self.docs.get(self.active) {
            d.editor.update(c, |e, c| e.focus(w, c))
        }
    }
}

pub use board::Assets;
pub use sim::clear_cache;

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn open_workspace_and_lab(cx: &mut gpui::TestAppContext) {
    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("main.mbr"), "fn main() {}").unwrap();
    fs::write(
        project.path().join("top.v"),
        "module top(input clk); endmodule\n",
    )
    .unwrap();
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|w, c| Latch::new(Some(project.path().to_owned()), w, c));
    cx.read(|c| {
        let s = view.read(c);
        assert_eq!(s.top, "top");
        assert_eq!(s.docs.len(), 1);
        assert!(!s.busy);
    });
    cx.update(|w, c| {
        view.update(c, |s, c| {
            s.offer_firmware(vec![1, 2, 3, 4], "boot".into(), c);
            s.perform(Op::Lab, w, c)
        })
    });
    cx.run_until_parked();
    cx.read(|c| {
        let s = view.read(c);
        assert!(s.dock && s.tab == DockTab::Lab);
        assert!(s.stale && !s.playing);
    });
}
