//! Native IDE boundary. Compilation/network I/O and simulated time run on
//! independent threads. Neither needs a GPUI context or touches an editor.
use crate::hardware::{self, Machine, Picture};
use ember_compiler::{Build, Diagnostic, Span};
use ember_cpu::Cpu;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread,
};

mod build;
#[path = "../../compiler/src/bin/emberc/github.rs"]
mod github;
mod inspect;
mod run;
pub use build::{Output, TestResults};
pub use inspect::{Frame, Variable};

type Files = BTreeMap<String, String>;
type Breakpoints = BTreeSet<(String, usize)>;

pub enum Command {
    /// None is a live check. Some(Pause) loads the image without stepping.
    Build {
        files: Files,
        entry: String,
        run: Option<Step>,
    },
    Breakpoints(Breakpoints),
    Step(Step),
    Input(usize, u32),
    /// Cycles/second. Zero restores the board clock or unlimited bare CPU.
    Speed(u32),
    RenderDevices(bool),
    Stop,
    Value(String),
    Tests {
        files: Files,
        entry: String,
    },
    UpdateDependencies,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Run,
    Pause,
    Into,
    Over,
    Out,
    Instruction,
}

pub enum Event {
    Built(Arc<Output>),
    Frame(Frame),
    /// Remote sources have GitHub URL keys. Only lockfiles are writable.
    Files(Files),
    Tests(TestResults),
    Message(String),
    Error(String),
    SimulationError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: usize,
    pub col: usize,
}

pub struct Engine {
    compile: Sender<(u64, Option<Command>)>,
    debug: Sender<DebugCommand>,
    events: Receiver<(u64, Event)>,
    revision: Arc<AtomicU64>,
    cutoff: AtomicU64,
    pending: Pending,
}

type Pending = Arc<Mutex<Option<(u64, Command)>>>;
type Events = SyncSender<(u64, Event)>;

struct Image {
    revision: u64,
    output: Arc<Output>,
    board_files: Arc<Files>,
}

enum DebugCommand {
    Reset(u64),
    Load(Image, Option<Step>),
    Control(Command),
}

impl Engine {
    pub fn new() -> Self {
        Self::start(true)
    }

    /// Build a separate ROM from the current buffers without changing the
    /// simulation's loaded image, pending debugger events, or source maps.
    pub(super) fn compiler_only() -> Self {
        Self::start(false)
    }

    fn start(simulate: bool) -> Self {
        let (compile, projects) = mpsc::channel();
        let (debug, controls) = mpsc::channel();
        // Bound the number of CPU snapshots and RGBA buffers even when the
        // window is minimized or the OS is blocking in a native file dialog.
        let (tx, events) = mpsc::sync_channel(6);
        let revision = Arc::new(AtomicU64::new(0));
        let pending: Pending = Arc::default();
        if simulate {
            let tx = tx.clone();
            let latest = revision.clone();
            thread::Builder::new()
                .name("Ember simulation".into())
                .stack_size(8 << 20)
                .spawn(move || run::simulate(controls, tx, latest))
                .expect("simulation thread");
        }
        {
            let debug = debug.clone();
            let revision = revision.clone();
            let pending = pending.clone();
            thread::Builder::new()
                .name("Ember compiler".into())
                .stack_size(32 << 20)
                .spawn(move || build::compile(projects, debug, tx, revision, pending))
                .expect("compiler thread");
        }
        Self {
            compile,
            debug,
            events,
            revision,
            pending,
            cutoff: AtomicU64::new(0),
        }
    }

    pub fn send(&self, command: Command) {
        match command {
            Command::Build { .. } | Command::Tests { .. } => {
                let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
                if matches!(command, Command::Build { run: Some(_), .. }) {
                    self.reset(revision);
                }
                // A blocked library fetch must not accumulate full copies of
                // the workspace for every live check.
                *self.pending.lock().unwrap() = Some((revision, command));
                let _ = self.compile.send((revision, None));
            }
            Command::Stop => {
                let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
                self.pending.lock().unwrap().take();
                self.reset(revision);
            }
            Command::Value(_) | Command::UpdateDependencies => {
                let _ = self
                    .compile
                    .send((self.revision.load(Ordering::Relaxed), Some(command)));
            }
            _ => {
                let _ = self.debug.send(DebugCommand::Control(command));
            }
        }
    }

    fn reset(&self, revision: u64) {
        self.cutoff.store(revision, Ordering::Relaxed);
        let _ = self.debug.send(DebugCommand::Reset(revision));
    }

    pub fn poll(&self) -> Option<Event> {
        while let Ok((revision, event)) = self.events.try_recv() {
            // A live check does not replace the running program. Stop and
            // explicit loads invalidate every queued frame from the old one.
            let watermark = if matches!(event, Event::Frame(_) | Event::SimulationError(_)) {
                self.cutoff.load(Ordering::Relaxed)
            } else {
                self.revision.load(Ordering::Relaxed)
            };
            if revision >= watermark {
                return Some(event);
            }
        }
        None
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.send(Command::Stop);
    }
}

#[cfg(test)]
mod tests;
