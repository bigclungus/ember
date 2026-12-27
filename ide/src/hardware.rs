//! Native execution. An unconnected machine allocates no JavaScript runtime.
//! A connected one borrows its QuickJS bus only during individual CPU steps.
use ember_cpu::{Board, Cpu, Session};
use oxc::{
    allocator::Allocator,
    codegen::Codegen,
    parser::Source,
    semantic::SemanticBuilder,
    span::SourceType,
    transformer::{TransformOptions, Transformer},
};
use rquickjs::{
    Array, ArrayBuffer, CatchResultExt, Context, Ctx, Function, Module, Object, Runtime,
    loader::{BuiltinLoader, ImportAttributes, Resolver},
    prelude::List,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, Ref, RefCell},
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

type Files = BTreeMap<String, String>;
type Result<T> = std::result::Result<T, String>;
const HOST: &str = include_str!(concat!(env!("OUT_DIR"), "/host.js"));
const SDK: &str = include_str!(concat!(env!("OUT_DIR"), "/sdk.js"));
pub const TEMPLATES: &[&str] = &[
    "Keyboard", "Display", "GPIO", "Timer", "Speaker", "RTC", "Counter", "Text720", "Memory",
];

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

pub(super) fn board(files: &Files) -> Result<Option<Value>> {
    let Some(text) = files.get("board.toml").or_else(|| files.get("board.json")) else {
        return Ok(None);
    };
    let raw = text.trim_start_matches('\u{feff}').trim_start();
    if raw.starts_with('{') {
        serde_json::from_str(raw).map(Some).map_err(message)
    } else {
        toml::from_str(raw).map(Some).map_err(message)
    }
}

pub fn base(files: &Files) -> Option<u32> {
    board(files).ok()??["base"].as_u64()?.try_into().ok()
}

pub fn starter() -> Files {
    add(&Files::new(), "Starter").expect("built-in starter board")
}

pub fn add(files: &Files, name: &str) -> Result<Files> {
    let raw = match name {
        "Starter" | "Empty" => None,
        _ => board(files)?,
    };
    let (value, mut changes) = prepare(files, raw, name, 0, 0)?;
    changes.insert("board.toml".into(), encode(value)?);
    Ok(changes)
}

pub(super) fn configure(files: &Files, value: Value) -> Result<String> {
    prepare(files, Some(value.clone()), "", 0, 0)?;
    encode(value)
}

fn encode(mut value: Value) -> Result<String> {
    if let Some(banks) = value["banks"].as_array_mut() {
        for bank in banks {
            if bank["base"].is_null() {
                bank.as_object_mut()
                    .ok_or("Invalid memory bank")?
                    .remove("base");
            }
        }
    }
    toml::to_string_pretty(&value).map_err(message)
}

pub fn validate(files: &Files) -> Result<()> {
    let raw = board(files)?.ok_or("No board.toml in this workspace")?;
    let (value, generated) = prepare(files, Some(raw), "", 0, 0)?;
    for node in value["nodes"].as_array().unwrap() {
        let path = node["source"].as_str().unwrap();
        transpile(path, source(files, &generated, path)?)?;
    }
    Ok(())
}

fn source<'a>(files: &'a Files, generated: &'a Files, path: &str) -> Result<&'a str> {
    let key = path.trim_start_matches('/');
    files
        .get(key)
        .or_else(|| generated.get(key))
        .map(String::as_str)
        .ok_or_else(|| format!("Missing workspace peripheral {path}"))
}

fn prepare(
    files: &Files,
    raw: Option<Value>,
    name: &str,
    end: u32,
    size: u32,
) -> Result<(Value, Files)> {
    let paths: Vec<_> = files.keys().map(|p| format!("/{p}")).collect();
    let text = raw.map(|b| b.to_string()).unwrap_or_default();
    let vm = Vm::new(BuiltinLoader::default())?;
    let encoded: String = vm.with(|ctx| {
        let host: Object = ctx.eval(HOST)?;
        host.get::<_, Function>("prepare")?
            .call((text, paths, name, end, size))
    })?;
    let (value, templates): (Value, Files) = serde_json::from_str(&encoded).map_err(message)?;
    let generated = templates
        .into_iter()
        .map(|(k, v)| (k.trim_start_matches('/').to_owned(), v))
        .collect();
    Ok((value, generated))
}

fn transpile(path: &str, source: &str) -> Result<String> {
    let arena = Allocator::default();
    let parsed = Source::from_str(source, SourceType::ts(), &arena).parse();
    let check = |errors: oxc::diagnostics::Diagnostics| {
        if let Some(error) = errors.into_iter().next() {
            return Err(format!("{path}: {}", error.render_with_source_code(source)));
        }
        Ok(())
    };
    check(parsed.diagnostics)?;
    let mut program = parsed.program;
    let pass = SemanticBuilder::new().with_enum_eval(true).build(&program);
    check(pass.diagnostics)?;
    let options = TransformOptions::default();
    let result = Transformer::new(&arena, Path::new(path), &options)
        .build_with_scoping(pass.semantic.into_scoping(), &mut program);
    check(result.diagnostics)?;
    Ok(Codegen::new().build(&program).code)
}

// Per-instance modules give every copy of a peripheral its own frozen settings.
// No filesystem, network, native extensions or arbitrary module loader.
struct SdkOnly;
impl Resolver for SdkOnly {
    fn resolve<'js>(
        &mut self,
        _: &Ctx<'js>,
        base: &str,
        name: &str,
        _: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        match name {
            "./sdk" | "./sdk.js" => Ok(format!("{base}/sdk")),
            _ => Err(rquickjs::Error::new_resolving_message(
                base,
                name,
                "Import only from ./sdk",
            )),
        }
    }
}

struct Vm {
    context: Context,
    deadline: Rc<Cell<Instant>>,
}

impl Vm {
    fn new(loader: BuiltinLoader) -> Result<Self> {
        let rt = Runtime::new().map_err(message)?;
        rt.set_memory_limit(64 * 1024 * 1024);
        // QuickJS uses the native stack. Debug builds need extra room for nested SDK callbacks.
        rt.set_max_stack_size(1024 * 1024);
        rt.set_loader(SdkOnly, loader);
        let deadline = Rc::new(Cell::new(Instant::now()));
        let stop = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > stop.get())));
        let context = Context::full(&rt).map_err(message)?;
        Ok(Self { context, deadline })
    }

    fn with<T>(&self, op: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<T>) -> Result<T> {
        self.deadline
            .set(Instant::now() + Duration::from_millis(750));
        self.context
            .with(|ctx| op(ctx.clone()).catch(&ctx).map_err(message))
    }

    fn call<T, A>(&self, name: &str, args: A) -> Result<T>
    where
        T: for<'js> rquickjs::FromJs<'js>,
        A: for<'js> rquickjs::function::IntoArgs<'js>,
    {
        self.with(|ctx| {
            let bridge: Object = ctx.globals().get("bridge")?;
            bridge.get::<_, Function>(name)?.call(args)
        })
    }
}

#[derive(Debug, Clone)]
pub struct Picture {
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct Devices {
    vm: Vm,
    wakeup: f64,
}

impl Devices {
    fn new(
        session: &Rc<RefCell<Session>>,
        files: &Files,
        generated: Files,
        value: Value,
    ) -> Result<Self> {
        let mut loader = BuiltinLoader::default();
        let mut programs = Vec::new();
        for (index, node) in value["nodes"].as_array().unwrap().iter().enumerate() {
            let path = node["source"].as_str().unwrap();
            let text = source(files, &generated, path)?;
            let mut code = transpile(path, text)?;
            // User edits, including changes only to the renderer, must run
            // exactly as written. Never dispatch by the file or device name.
            let native_text = text == include_str!(concat!(env!("OUT_DIR"), "/text720.ts"));
            if native_text {
                code.push_str("\nexport {rom};");
            }
            let id = format!("node{index}{path}");
            let settings = node.get("settings").cloned().unwrap_or(json!({}));
            loader.add_module(
                format!("{id}/sdk"),
                format!("{SDK}\nObject.freeze(Object.assign(settings, {settings}));"),
            );
            programs.push((id, code, native_text));
        }
        let vm = Vm::new(loader)?;
        vm.with(|ctx| {
            let host: Object = ctx.eval(HOST)?;
            let specs = Array::new(ctx.clone())?;
            let glyphs = Array::new(ctx.clone())?;
            for (index, (id, code, native_text)) in programs.into_iter().enumerate() {
                let (module, promise) = Module::declare(ctx.clone(), id, code)?.eval()?;
                promise
                    .result::<()>()
                    .ok_or(rquickjs::Error::WouldBlock)??;
                specs.set(index, module.get::<_, Object>("default")?)?;
                if native_text {
                    glyphs.set(index, module.get::<_, Object>("rom")?)?;
                }
            }
            let cpu = cpu_port(ctx.clone(), session)?;
            let bridge: Object = host.get::<_, Function>("connect")?.call((
                cpu,
                value.to_string(),
                specs,
                glyphs,
            ))?;
            ctx.globals().set("bridge", bridge)
        })?;
        let wakeup = vm.call("wakeup", ())?;
        Ok(Self { vm, wakeup })
    }

    fn tick(&mut self, session: &RefCell<Session>, cycle: u64) -> Result<u32> {
        let due = self.wakeup <= cycle as f64;
        if due {
            self.vm.call::<(), _>("before", (cycle,))?;
        }
        let touched = Cell::new(false);
        let error = RefCell::new(None);
        let transfer = |address, op, value| {
            touched.set(true);
            match self.vm.call::<f64, _>("transfer", (address, op, value)) {
                Ok(value) => (value >= 0.0).then_some(value as u32),
                Err(e) => {
                    *error.borrow_mut() = Some(e);
                    None
                }
            }
        };
        let code = Board::with_bus(&transfer, || session.borrow_mut().step());
        if let Some(reason) = error.into_inner() {
            return Err(reason);
        }
        if !touched.get() && !due {
            return Ok(code);
        }
        let List((code, wakeup)) = self.vm.call("after", (cycle, code))?;
        self.wakeup = wakeup;
        Ok(code)
    }
}

// DMA is legal only on a declared shared memory bank, outside CPU evaluation.
fn cpu_port<'js>(ctx: Ctx<'js>, session: &Rc<RefCell<Session>>) -> rquickjs::Result<Object<'js>> {
    let port = Object::new(ctx.clone())?;
    let s = session.clone();
    port.set(
        "board_share",
        Function::new(ctx.clone(), move |start: u32, bytes: u32| {
            s.try_borrow_mut()
                .ok()
                .and_then(|mut s| s.cpu.memory.board.as_mut().map(|b| b.share(start, bytes)))
                .unwrap_or(false)
        })?,
    )?;
    let s = session.clone();
    port.set(
        "board_lines",
        Function::new(ctx.clone(), move |line: u32, waiting: u32| {
            if let Ok(mut s) = s.try_borrow_mut() {
                if let Some(b) = s.cpu.memory.board.as_mut() {
                    b.external_irq = line.try_into().ok();
                    b.waiting = waiting != 0;
                }
            }
        })?,
    )?;
    let s = session.clone();
    port.set(
        "memory_read",
        Function::new(ctx.clone(), move |address: u32| {
            s.try_borrow()
                .ok()
                .and_then(|s| s.cpu.memory.read(address).ok())
                .unwrap_or(0)
        })?,
    )?;
    let s = session.clone();
    port.set(
        "dma_write",
        Function::new(ctx, move |address: u32, value: u32| {
            let Ok(mut s) = s.try_borrow_mut() else {
                return false;
            };
            let mem = &mut s.cpu.memory;
            mem.board.as_ref().is_some_and(|b| b.shared(address))
                && mem.write_ram(address, value).is_ok()
        })?,
    )?;
    Ok(port)
}

pub struct Machine {
    session: Rc<RefCell<Session>>,
    devices: Option<Devices>,
    pictures: Vec<Picture>,
    pub hz: u32,
    pub cycles: u64,
    pub instructions: u64,
}

impl Machine {
    pub fn new(
        words: &[u32],
        memory: u32,
        stack: u32,
        enable_stack: bool,
        files: &Files,
    ) -> Result<Self> {
        let cpu = Cpu::configured(memory, stack).ok_or("Invalid target memory layout")?;
        let mut session = Session {
            cpu,
            ..Session::default()
        };
        if enable_stack && !session.cpu.enable_stack() {
            return Err("Cannot enable stack".into());
        }
        if !words.iter().all(|&word| session.append(word)) {
            return Err("Program exceeds available memory".into());
        }
        let session = Rc::new(RefCell::new(session));
        let mut hz = 0;
        let mut devices = None;
        if let Some(raw) = board(files)? {
            let end = memory - if enable_stack { stack } else { 0 };
            let (value, generated) = prepare(files, Some(raw), "", end, words.len() as u32 * 4)?;
            hz = value["hz"].as_u64().unwrap() as u32;
            let base = value["base"].as_u64().unwrap() as u32;
            session.borrow_mut().cpu.memory.board =
                Some(Board::new(base, end, hz, 0).ok_or("Invalid board")?);
            devices = Some(Devices::new(&session, files, generated, value)?);
        }
        Ok(Self {
            session,
            devices,
            pictures: Vec::new(),
            hz,
            cycles: 0,
            instructions: 0,
        })
    }

    pub fn cpu(&self) -> Ref<'_, Cpu> {
        Ref::map(self.session.borrow(), |s| &s.cpu)
    }

    pub fn depth(&self) -> usize {
        self.session.borrow().caller_sp.len()
    }

    pub fn tick(&mut self) -> Result<u32> {
        self.cycles += 1;
        let code = match &mut self.devices {
            Some(d) => d.tick(&self.session, self.cycles)?,
            None => self.session.borrow_mut().step(),
        };
        let mut s = self.session.borrow_mut();
        self.instructions += s.retired as u64;
        s.writes.clear();
        Ok(code)
    }

    pub fn input(&mut self, index: usize, value: u32) -> Result<()> {
        let d = self.devices.as_mut().ok_or("No board connected")?;
        d.wakeup = d.vm.call("input", (self.cycles, index, value))?;
        Ok(())
    }

    #[cfg(test)]
    pub fn frame(&mut self) -> Result<Value> {
        self.frame_with_canvas(true)
    }

    pub fn frame_with_canvas(&mut self, draw: bool) -> Result<Value> {
        self.pictures.clear();
        let Some(d) = &self.devices else {
            return Ok(json!({}));
        };
        let (raw, buffers): (String, Vec<(usize, Vec<u8>)>) = d.vm.with(|ctx| {
            let bridge: Object = ctx.globals().get("bridge")?;
            let data: Object = bridge
                .get::<_, Function>("frame")?
                .call((self.cycles, draw))?;
            let images: Array = data.get("images")?;
            let mut buffers = Vec::new();
            for index in 0..images.len().min(32) {
                if let Some(image) = images.get::<Option<ArrayBuffer>>(index)? {
                    // SAFETY: no JS runs during this copy. No borrowed slice
                    // survives the call or crosses the worker thread boundary.
                    if let Some(bytes) = unsafe { image.as_bytes() } {
                        buffers.push((index, bytes.to_vec()));
                    }
                }
            }
            Ok((data.get("json")?, buffers))
        })?;
        let frame: Value = serde_json::from_str(&raw).map_err(message)?;
        for (index, data) in buffers {
            let device = &frame["devices"][index];
            let canvas = &device["canvas"];
            let rgba = if device["nativeText"] == true {
                text720(&data, &device["regs"])?
            } else {
                data
            };
            let width = canvas["width"].as_u64().unwrap_or_default();
            let height = canvas["height"].as_u64().unwrap_or_default();
            if !(1..=4096).contains(&width)
                || !(1..=4096).contains(&height)
                || width * height * 4 != rgba.len() as u64
            {
                return Err("Invalid image size from hardware canvas".into());
            }
            self.pictures.push(Picture {
                index,
                width: width as u32,
                height: height as u32,
                rgba,
            });
        }
        Ok(frame)
    }

    pub fn pictures(&mut self) -> Vec<Picture> {
        std::mem::take(&mut self.pictures)
    }
}

fn text720(data: &[u8], regs: &Value) -> Result<Vec<u8>> {
    if data.len() != 2048 + 3600 * 4 {
        return Err("Invalid Text720 scanout".into());
    }
    let (rom, words) = data.split_at(2048);
    let colors: [[u8; 4]; 16] = std::array::from_fn(|i| {
        let color = regs[format!("color{i}")].as_u64().unwrap_or(0);
        [(color >> 16) as u8, (color >> 8) as u8, color as u8, 255]
    });
    let flags = regs["control"].as_u64().unwrap_or(0);
    let cursor = regs["cursor"].as_u64();
    let mut pixels = vec![colors[0]; 1280 * 720];
    if flags & 1 != 0 {
        for (i, word) in words.chunks_exact(4).enumerate() {
            let cell = u32::from_le_bytes(word.try_into().unwrap());
            let underline = flags & 2 != 0 && cursor == Some(i as u64);
            if cell == 0 && !underline {
                continue;
            }
            let glyph = (cell as u8) as usize * 8;
            let fg = colors[(cell >> 8 & 15) as usize];
            let bg = colors[(cell >> 12 & 15) as usize];
            let origin = (i / 80 * 1280 + i % 80) * 16;
            for y in 0..8 {
                let bits = rom[glyph + y];
                let row = origin + y * 2560;
                for x in 0..8 {
                    let color = if underline && y == 7 {
                        colors[15]
                    } else if bits & (128 >> x) != 0 {
                        fg
                    } else {
                        bg
                    };
                    pixels[row + 2 * x] = color;
                    pixels[row + 2 * x + 1] = color;
                }
                pixels.copy_within(row..row + 16, row + 1280);
            }
        }
    }
    Ok(pixels.into_flattened())
}

#[cfg(test)]
#[path = "hardware/tests.rs"]
mod tests;
