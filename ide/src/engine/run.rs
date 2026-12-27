use super::*;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const STEP_LIMIT: u64 = 100_000;
const REFRESH: Duration = Duration::from_millis(33);
const SLICE: Duration = Duration::from_millis(5);

pub(super) fn stop_reason(output: &Output, cpu: &Cpu, code: u32) -> String {
    let pc = cpu.pc;
    if code == 12
        && let Some(reason) = output.build.fault_reason(cpu)
    {
        return if let Some(loc) = output.at(pc) {
            format!("{}:{}:{} {reason}", loc.path, loc.line, loc.col)
        } else {
            reason
        };
    }
    match code {
        0 => "Program finished",
        2 => "Invalid instruction",
        3 => "Memory access fault",
        5 => "Stack disabled",
        6 => "Stack overflow",
        7 => "Stack underflow",
        8 => "Invalid stack pointer",
        9 => "Invalid return address",
        10 => "Division by zero",
        11 => "IRET outside interrupt handler",
        12 => "Program halted",
        13 => "Alignment fault",
        14 => "Invalid interrupt vector",
        15 => "Nested software interrupt",
        _ => "Execution stopped",
    }
    .into()
}

fn stops(output: &Output, breakpoints: &Breakpoints) -> HashSet<u32> {
    let mut stops = HashSet::new();
    let Some(program) = &output.build.program else {
        return stops;
    };
    let mut visited = HashSet::new();
    let entries: HashSet<u32> = output
        .build
        .analysis
        .iter()
        .flat_map(|a| a.functions.values().map(|f| f.entry))
        .collect();
    for (i, range) in program.addresses.iter().enumerate() {
        let Some(range) = range else { continue };
        if entries.contains(&range.start) {
            visited.clear();
        }
        let generated =
            output.build.analysis.is_some() && breakpoints.contains(&("<assembly>".into(), i + 1));
        if generated
            || output
                .lines
                .get(i)
                .and_then(Option::as_ref)
                .is_some_and(|loc| {
                    breakpoints.contains(&(loc.path.clone(), loc.line))
                        && visited.insert((&loc.path, loc.line))
                })
        {
            stops.insert(range.start);
        }
    }
    stops
}

struct Goal {
    mode: Step,
    depth: usize,
    pc: u32,
    instructions: u64,
    start: Instant,
    cycles: u64,
}

struct Active {
    revision: u64,
    sim: Machine,
    output: Arc<Output>,
    stops: HashSet<u32>,
    goal: Option<Goal>,
    last_frame: Instant,
    finished: bool,
    reason: String,
}

impl Active {
    fn new(image: &Image, bp: &Breakpoints) -> Result<Self, String> {
        let output = image.output.clone();
        let Some(p) = &output.build.program else {
            return Err(if output.diagnostics.is_empty() {
                "Select an executable entry file"
            } else {
                "Fix build errors before debugging"
            }
            .into());
        };
        let sim = Machine::new(
            &p.words,
            p.memory_bytes,
            p.stack_bytes,
            p.stack_enabled,
            &image.board_files,
        )?;
        Ok(Self {
            revision: image.revision,
            sim,
            stops: stops(&output, bp),
            output,
            goal: None,
            last_frame: Instant::now(),
            finished: false,
            reason: "Paused".into(),
        })
    }

    fn start(&mut self, mode: Step, first: bool) {
        if mode == Step::Pause {
            self.pause("Paused");
        } else if first && mode == Step::Run && self.stops.contains(&self.sim.cpu().pc) {
            self.pause("Breakpoint");
        } else {
            self.reason = "Running".into();
            self.goal = Some(Goal {
                mode,
                pc: self.sim.cpu().pc,
                depth: self
                    .sim
                    .depth()
                    .max(usize::from(self.output.build.analysis.is_some())),
                instructions: self.sim.instructions,
                cycles: self.sim.cycles,
                start: Instant::now(),
            });
        }
    }

    fn pause(&mut self, reason: &str) {
        self.goal = None;
        self.reason = reason.into();
    }

    fn arrived(&self, goal: &Goal, pc: u32) -> bool {
        if goal.mode == Step::Instruction {
            return true;
        }
        let depth = self.sim.depth();
        if self.output.build.analysis.is_none() {
            return goal.mode != Step::Out || depth < goal.depth;
        }
        if (goal.mode == Step::Out && depth >= goal.depth)
            || (goal.mode == Step::Over && depth > goal.depth)
        {
            return false;
        }
        let line = |address| self.output.at(address).map(|p| (&p.path, p.line));
        if depth == goal.depth && line(pc) == line(goal.pc) {
            return false;
        }
        self.output.function(pc).is_some()
    }

    fn snapshot(&mut self, tx: &Events, required: bool, draw: bool) -> Result<(), String> {
        let mut frame = Frame::new(self.output.clone(), self.sim.cpu().clone());
        frame.running = self.goal.is_some();
        frame.finished = self.finished;
        frame.status = self.reason.clone();
        frame.cycles = self.sim.cycles;
        frame.instructions = self.sim.instructions;
        frame.hardware = self.sim.frame_with_canvas(draw || !frame.running)?;
        frame.pictures = self.sim.pictures();
        frame.inspect();
        self.last_frame = Instant::now();
        if required {
            let _ = tx.send((self.revision, Event::Frame(frame)));
        } else {
            let _ = tx.try_send((self.revision, Event::Frame(frame)));
        }
        Ok(())
    }

    /// Clock in short slices so a large or non-terminating program can't
    /// starve pause/input. Low-speed clocks sleep on the control channel.
    fn advance(&mut self, speed: u32) -> Result<Duration, String> {
        let Some(goal) = &self.goal else {
            return Ok(Duration::MAX);
        };
        let hz = if speed == 0 { self.sim.hz } else { speed };
        let paced = goal.mode == Step::Run && hz != 0;
        let target = if paced {
            goal.cycles + (goal.start.elapsed().as_secs_f64() * hz as f64) as u64 + 1
        } else {
            u64::MAX
        };
        let deadline = Instant::now() + SLICE;
        let limit = self.output.asm_lines.len() as u32 * 4;
        while self.sim.cycles < target {
            let parked = self.sim.cpu().parked;
            let code = self.sim.tick()?;
            let (pc, waiting) = {
                let cpu = self.sim.cpu();
                (cpu.pc, cpu.parked)
            };
            if code != 1 || (!waiting && pc >= limit) {
                self.finished = true;
                let reason = stop_reason(
                    &self.output,
                    &self.sim.cpu(),
                    if code == 1 { 0 } else { code },
                );
                self.pause(&reason);
                break;
            }
            let stepping = goal.mode != Step::Run;
            if waiting && (stepping || self.sim.hz == 0) {
                self.pause("Waiting for interrupt");
                break;
            }
            let moved = self.sim.instructions > goal.instructions || (parked && !waiting);
            if moved && !waiting && self.stops.contains(&pc) {
                self.pause("Breakpoint");
                break;
            }
            if stepping {
                if moved && self.arrived(goal, pc) {
                    self.pause("Paused");
                    break;
                }
                if self.sim.cycles - goal.cycles >= STEP_LIMIT {
                    self.pause("Step limit reached");
                    break;
                }
            }
            if self.sim.cycles % 64 == 0 && Instant::now() >= deadline {
                break;
            }
        }
        if let Some(goal) = &self.goal
            && paced
            && self.sim.cycles >= target
        {
            let due = Duration::from_secs_f64((self.sim.cycles - goal.cycles) as f64 / hz as f64);
            return Ok(due.saturating_sub(goal.start.elapsed()).min(SLICE));
        }
        Ok(Duration::ZERO)
    }
}

#[derive(Default)]
struct Debugger {
    last: Option<Image>,
    session: Option<Active>,
    bp: Breakpoints,
    speed: u32,
    draw: bool,
}

impl Debugger {
    fn handle(
        &mut self,
        command: DebugCommand,
        tx: &Events,
        latest: &AtomicU64,
    ) -> Result<(), String> {
        let mode = match command {
            DebugCommand::Load(image, mode) => {
                if image.revision != latest.load(Ordering::Relaxed) {
                    return Ok(());
                }
                self.last = Some(image);
                let Some(mode) = mode else { return Ok(()) };
                self.session = None;
                mode
            }
            DebugCommand::Control(Command::Step(mode)) => mode,
            DebugCommand::Control(Command::Input(i, v)) => {
                let s = self
                    .session
                    .as_mut()
                    .ok_or("Start debugging to use devices")?;
                s.sim.input(i, v)?;
                if s.goal.is_none() {
                    s.snapshot(tx, true, self.draw)?
                }
                return Ok(());
            }
            DebugCommand::Control(Command::Breakpoints(points)) => {
                self.bp = points;
                if let Some(s) = &mut self.session {
                    s.stops = stops(&s.output, &self.bp)
                }
                return Ok(());
            }
            DebugCommand::Reset(revision) => {
                self.session.take_if(|active| active.revision < revision);
                self.last.take_if(|image| image.revision < revision);
                return Ok(());
            }
            DebugCommand::Control(Command::RenderDevices(draw)) => {
                self.draw = draw;
                return Ok(());
            }
            DebugCommand::Control(Command::Speed(speed)) => {
                self.speed = speed;
                if let Some(s) = &mut self.session
                    && let Some(goal) = &mut s.goal
                {
                    goal.start = Instant::now();
                    goal.cycles = s.sim.cycles;
                }
                return Ok(());
            }
            _ => unreachable!(),
        };
        let first = self.session.as_ref().is_none_or(|s| s.finished);
        if first {
            self.session = Some(Active::new(
                self.last.as_ref().ok_or("Build a program first")?,
                &self.bp,
            )?);
        }
        let s = self.session.as_mut().unwrap();
        s.start(mode, first);
        s.snapshot(tx, true, self.draw)
    }

    fn next(&mut self, tx: &Events) -> Result<Duration, String> {
        let Some(s) = self.session.as_mut().filter(|s| s.goal.is_some()) else {
            return Ok(Duration::MAX);
        };
        let wait = s.advance(self.speed)?;
        let paused = s.goal.is_none();
        if paused || s.last_frame.elapsed() >= REFRESH {
            s.snapshot(tx, paused, self.draw)?;
        }
        Ok(wait)
    }
}

pub(super) fn simulate(commands: Receiver<DebugCommand>, tx: Events, latest: Arc<AtomicU64>) {
    let mut debugger = Debugger::default();
    let mut wait = Duration::MAX;
    loop {
        let command = if wait == Duration::MAX {
            let Ok(c) = commands.recv() else { return };
            Some(c)
        } else {
            match commands.recv_timeout(wait) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        };
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(command) = command {
                debugger.handle(command, &tx, &latest)?;
            }
            debugger.next(&tx)
        }))
        .unwrap_or_else(|_| Err("Simulation failed unexpectedly".into()));
        wait = match step {
            Ok(delay) => delay,
            Err(error) => {
                let revision = debugger
                    .session
                    .as_ref()
                    .map(|s| s.revision)
                    .or_else(|| debugger.last.as_ref().map(|im| im.revision))
                    .unwrap_or_else(|| latest.load(Ordering::Relaxed));
                debugger.session = None;
                if tx.send((revision, Event::SimulationError(error))).is_err() {
                    return;
                }
                Duration::MAX
            }
        };
    }
}
