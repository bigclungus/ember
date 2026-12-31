mod board;
mod controls;
mod device;
mod editor;
mod engine;
mod files;
mod fpga;
mod hardware;
mod inspect;
mod lab;
mod palette;
mod project;
mod reports;
pub mod rom;
mod sim;
mod testing;
mod ui;
mod waves;

use controls::{Op, Popup};
use editor::{Editor, EditorEvent};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Theme, ThemeMode,
    input::{InputEvent, InputState},
};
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

struct Document {
    path: PathBuf,
    saved: String,
    dirty: bool,
    editor: Entity<Editor>,
    modules: Vec<String>,
    lines: Vec<(String, usize)>,
    breaks: Vec<usize>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Divider {
    Left,
    Right,
    Board,
    Bottom,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DockTab {
    #[default]
    Waves,
    Console,
    Tests,
    Hardware,
    Lab,
}
struct Latch {
    docs: Vec<Document>,
    active: usize,
    tabs: Vec<usize>,
    root: PathBuf,
    source: PathBuf,
    top: String,
    cycles: usize,
    drives: Vec<Drive>,
    pristine: bool,
    appearance: usize,
    explorer: bool,
    right: bool,
    dock: bool,
    inspect: bool,
    tab: DockTab,
    browser: inspect::Browser,
    tests: testing::Suite,
    fpga: fpga::Panel,
    lab: lab::Lab,
    left_width: f32,
    right_width: f32,
    back_stack: Vec<(usize, usize, usize)>,
    forward_stack: Vec<(usize, usize, usize)>,
    looped: bool,
    resume_drive: bool,
    tab_scroll: ScrollHandle,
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
    fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let waves = cx.new(|_| Waves::new());
        let session = Session::read();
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
            appearance: session.appearance % 3,
            explorer: true,
            right: true,
            dock: true,
            inspect: false,
            tab: DockTab::Waves,
            browser: inspect::Browser::new(window, cx),
            tests: testing::Suite::default(),
            fpga: fpga::Panel::new(window, cx),
            lab: lab::Lab::new(window, cx),
            left_width: if session.left >= 160. {
                session.left
            } else {
                217.
            },
            right_width: if session.right >= 230. {
                session.right
            } else {
                266.
            },
            back_stack: vec![],
            forward_stack: vec![],
            looped: session.looped,
            resume_drive: false,
            tab_scroll: ScrollHandle::new(),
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
            tool: sim::available(),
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
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |w, c| {
            weak.update(c, |s, c| {
                s.leave(Op::Quit, w, c);
                false
            })
            .unwrap_or(true)
        });
        let result = path.map(|p| this.open(p, Some(&session), window, cx));
        if !matches!(result, Some(Ok(()))) {
            let starter = project::example().and_then(|p| this.open(p, None, window, cx));
            if let Err(e) = starter {
                this.error(format!("{e:#}"), cx)
            } else if let Some(Err(e)) = result {
                this.error(format!("{e:#}"), cx)
            }
        }
        this
    }

    fn set_theme(&self, w: &mut Window, cx: &mut Context<Self>) {
        match self.appearance {
            1 => Theme::change(ThemeMode::Light, Some(w), cx),
            2 => Theme::change(ThemeMode::Dark, Some(w), cx),
            _ => Theme::sync_system_appearance(Some(w), cx),
        }
        cx.notify()
    }
    fn error(&mut self, error: String, cx: &mut Context<Self>) {
        self.last_error = Some(error.lines().next().unwrap_or("Error").to_string());
        self.failed = true;
        self.log = error;
        self.tab = DockTab::Console;
        self.dock = true;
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
            appearance: self.appearance,
            dock: self.dock_height,
            left: self.left_width,
            right: self.right_width,
            looped: self.looped,
            bench: self.tests.selected.clone(),
        }
    }
    fn focus(&self, w: &mut Window, c: &mut Context<Self>) {
        if let Some(d) = self.docs.get(self.active) {
            d.editor.update(c, |e, c| e.focus(w, c))
        }
    }
}

pub use board::Assets;
pub use sim::clear_cache;

pub enum Target {
    Design,
    Board,
    Firmware(Vec<u8>, String),
}

impl Latch {
    fn show(&mut self, target: Target, w: &mut Window, c: &mut Context<Self>) {
        match target {
            Target::Design => self.focus(w, c),
            Target::Board => self.perform(Op::Lab, w, c),
            Target::Firmware(bytes, name) => {
                self.offer_firmware(bytes, name, c);
                self.perform(Op::Lab, w, c);
            }
        }
    }
}

#[derive(Default)]
struct Windows(Vec<(AnyWindowHandle, WeakEntity<Latch>)>);
impl Global for Windows {}

/// Reuse a workbench per local project. Only the path and explicit firmware
/// exports cross the boundary. No CPU state or debugger events are shared.
pub fn open(path: Option<PathBuf>, target: Target, cx: &mut App) {
    let path = path.and_then(|p| p.canonicalize().ok());
    let wanted = path.clone().or_else(|| project::example().ok());
    let mut views = std::mem::take(&mut cx.default_global::<Windows>().0);
    views.retain(|(_, view)| view.upgrade().is_some());
    let active = views.iter().find_map(|(handle, view)| {
        let view = view.upgrade()?;
        (Some(&view.read(cx).source) == wanted.as_ref()).then_some((*handle, view))
    });
    cx.default_global::<Windows>().0 = views;
    if let Some((window, view)) = active {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, w, cx| {
                w.activate_window();
                view.update(cx, |s, c| s.show(target, w, c));
            });
        });
        return;
    }
    let bounds = Bounds::centered(None, size(px(1260.), px(838.)), cx);
    gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(940.), px(620.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Ember RTL".into()),
                ..gpui_component::TitleBar::title_bar_options()
            }),
            ..gpui_component::TitleBar::window_options()
        },
        cx,
        move |w, cx| {
            let view = cx.new(|cx| Latch::new(path, w, cx));
            cx.default_global::<Windows>()
                .0
                .push((w.window_handle(), view.downgrade()));
            view.update(cx, |s, c| s.show(target, w, c));
            view
        },
    )
    .detach_and_log_err(cx);
}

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
            s.show(Target::Firmware(vec![1, 2, 3, 4], "boot".into()), w, c)
        })
    });
    cx.run_until_parked();
    cx.read(|c| {
        let s = view.read(c);
        assert!(s.dock && s.tab == DockTab::Lab);
        assert!(s.stale && !s.playing);
    });
}
