//! Immutable browser snapshots for the desktop GPUI inspector. Ask the
//! execution worker for one small memory page when its base changes.
use super::*;
use std::cell::Cell;

#[derive(Deserialize)]
pub struct Page {
    pub id: u32,
    pub base: u32,
    bytes: Vec<u8>,
}
#[derive(Deserialize)]
pub struct Variable {
    pub name: String,
    pub ty: String,
    pub address: u32,
    pub bytes: u32,
    pub value: String,
    #[serde(default)]
    children: Vec<Variable>,
    #[serde(skip)]
    pub count: usize,
}
impl Variable {
    fn prepare(&mut self) {
        self.count = self.children.len();
        for child in &mut self.children {
            child.prepare()
        }
    }
    pub fn children(&self, _: &Frame, start: usize) -> &[Self] {
        &self.children[start..(start + 32).min(self.count)]
    }
}
#[derive(Deserialize)]
pub struct Call {
    pub name: String,
    pub location: Option<Location>,
    pub locals: Vec<Variable>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Frame {
    pub stack: Vec<Call>,
    pub statics: Vec<Variable>,
    pub cycles: u64,
    pub instructions: u64,
    pub stack_bottom: Option<u32>,
    top: u32,
    registers: BTreeMap<String, u32>,
    labels: BTreeMap<String, u32>,
    #[serde(skip)]
    pub regs: Vec<(&'static str, u32)>,
    #[serde(skip)]
    pub finished: bool,
    #[serde(skip)]
    pub running: bool,
    #[serde(skip)]
    pub pc: u32,
    #[serde(skip)]
    pub sp: u32,
    #[serde(skip)]
    pub id: u32,
    #[serde(skip)]
    requested: Cell<Option<u32>>,
    #[serde(skip)]
    page: Option<Page>,
}

impl Frame {
    pub fn prepare(mut self, id: u32, paused: bool, previous: Option<Self>) -> Option<Self> {
        if self.registers.is_empty() {
            return None;
        }
        self.id = id;
        self.finished = !paused;
        self.sp = *self.registers.get("sp")?;
        self.pc = *self.registers.get("pc")?;
        for reg in ["A", "B", "C", "D", "E", "F", "PC", "SP", "S", "CAUSE"] {
            if let Some(&n) = self.registers.get(&reg.to_ascii_lowercase()) {
                self.regs.push((reg, n))
            }
        }
        if self.labels.is_empty()
            && let Some(f) = previous
        {
            self.labels = f.labels
        }
        for variable in self
            .statics
            .iter_mut()
            .chain(self.stack.iter_mut().flat_map(|c| &mut c.locals))
        {
            variable.prepare();
        }
        Some(self)
    }
    pub fn top(&self) -> u32 {
        self.top
    }
    pub fn lookup(&self, input: &str) -> Option<u32> {
        let key = input.trim().to_ascii_uppercase();
        let value = if let Some(hex) = key.strip_prefix("0X") {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            key.parse()
                .ok()
                .or_else(|| self.labels.get(&key).copied())?
        };
        (value < self.top).then_some(value)
    }
    pub fn load(&self, base: u32) -> bool {
        if self.page.as_ref().is_some_and(|p| p.base == base) {
            return true;
        }
        if self.requested.replace(Some(base)) != Some(base) {
            host("read", &json!({"id":self.id,"base":base}).to_string());
        }
        false
    }
    pub fn accept(&mut self, page: Page) {
        if self.id == page.id && self.requested.get() == Some(page.base) {
            self.page = Some(page);
            self.requested.set(None);
        }
    }
    pub fn byte(&self, address: u32) -> u8 {
        self.page
            .as_ref()
            .and_then(|p| p.bytes.get(address.wrapping_sub(p.base) as usize))
            .copied()
            .unwrap_or(0)
    }
    pub fn word(&self, address: u32) -> u32 {
        u32::from_le_bytes(std::array::from_fn(|i| self.byte(address + i as u32)))
    }
}

impl Ide {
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
        )
    }
}
