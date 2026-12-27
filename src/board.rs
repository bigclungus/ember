//! Word-wide peripherals on a board-owned MMIO bus. Inspecting registers never
//! acknowledges interrupts. Snapshots share device data until a committed write.
use super::{MemoryAccessError, Word};
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Device {
    Keyboard {
        fifo: VecDeque<Word>,
        capacity: usize,
        overflow: bool,
        enabled: bool,
    },
    Display {
        width: Word,
        height: Word,
        cursor: Word,
        control: Word,
        cells: Arc<Vec<Word>>,
    },
    Gpio {
        input: Word,
        output: Word,
        direction: Word,
        mask: Word,
        pending: Word,
        rising: Word,
        falling: Word,
    },
    Timer {
        hz: Word,
        interval: Word,
        control: Word,
        deadline: u64,
    },
    Speaker {
        frequency: Word,
        enabled: bool,
    },
    Rtc {
        offset: u64,
        alarm: u64,
        enabled: bool,
    },
}
use Device::*;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Port {
    base: Word,
    len: Word,
    irq: Option<u8>,
    device: Device,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    start: Word,
    end: Word,
    hz: Word,
    ticks: u64,
    wall: u64,
    ports: Arc<Vec<Port>>,
    pub external_irq: Option<u8>,
    pub waiting: bool,
    shared: Arc<Vec<std::ops::Range<Word>>>,
}

fn halves(n: u64, off: Word) -> Word {
    (n >> ((off & 4) * 8)) as Word
}
fn replace_half(n: u64, off: Word, v: Word) -> u64 {
    let shift = (off & 4) * 8;
    (n & !(0xffff_ffffu64 << shift)) | ((v as u64) << shift)
}
fn count(ticks: u64, hz: Word, cpu: Word) -> u64 {
    ticks / cpu as u64 * hz as u64 + ticks % cpu as u64 * hz as u64 / cpu as u64
}
#[cfg(feature = "external-board")]
scoped_tls_hkt::scoped_thread_local!(
    static BUS: for<'a> &'a dyn Fn(Word, Word, Word) -> Option<Word>
);

impl Board {
    /// Borrow a synchronous host bus for this instruction only. A CPU snapshot
    /// or a different thread never retains access to another session's devices.
    #[cfg(feature = "external-board")]
    pub fn with_bus<T>(
        transfer: &dyn Fn(Word, Word, Word) -> Option<Word>,
        step: impl FnOnce() -> T,
    ) -> T {
        BUS.set(transfer, step)
    }

    pub fn new(start: Word, end: Word, hz: Word, wall: u64) -> Option<Self> {
        if start >= end || start % 4 != 0 || !(1..=100_000_000).contains(&hz) {
            return None;
        }
        Some(Self {
            start,
            end,
            hz,
            ticks: 0,
            wall,
            ports: Default::default(),
            external_irq: None,
            waiting: false,
            shared: Default::default(),
        })
    }
    pub fn share(&mut self, start: Word, len: Word) -> bool {
        let Some(end) = start.checked_add(len) else { return false };
        if start % 4 != 0 || len % 4 != 0 || len == 0 || end > self.start
            || self.shared.iter().any(|r| r.start < end && start < r.end) {
            return false;
        }
        Arc::make_mut(&mut self.shared).push(start..end);
        true
    }
    pub fn shared(&self, address: Word) -> bool {
        self.shared.iter().any(|r| r.contains(&address))
    }
    pub fn contains(&self, a: Word) -> bool {
        (self.start..self.end).contains(&a)
    }
    pub fn wall_clock(&mut self, seconds: u64) {
        self.wall = seconds;
    }
    pub fn tick(&mut self) {
        self.ticks = self.ticks.wrapping_add(1);
    }
    // irq 256 means no wire. x and y are the kind-specific configuration.
    pub fn attach(&mut self, kind: Word, base: Word, irq: Word, x: Word, y: Word) -> bool {
        let (device, len) = match kind {
            1 if (1..=1024).contains(&x) => (
                Keyboard {
                    fifo: VecDeque::new(),
                    capacity: x as usize,
                    overflow: false,
                    enabled: false,
                },
                16,
            ),
            2 if (1..=160).contains(&x) && (1..=80).contains(&y) => (
                Display {
                    width: x,
                    height: y,
                    cursor: 0,
                    control: 0,
                    cells: Arc::new(vec![0; (x * y) as usize]),
                },
                16 + 4 * x * y,
            ),
            3 => (
                Gpio {
                    input: 0,
                    output: 0,
                    direction: 0,
                    mask: 0,
                    pending: 0,
                    rising: 0,
                    falling: 0,
                },
                28,
            ),
            4 if (1..=10_000_000).contains(&x) => (
                Timer {
                    hz: x,
                    interval: 0,
                    control: 0,
                    deadline: 0,
                },
                20,
            ),
            5 => (
                Speaker {
                    frequency: 440,
                    enabled: false,
                },
                8,
            ),
            6 => (
                Rtc {
                    offset: 0,
                    alarm: 0,
                    enabled: false,
                },
                24,
            ),
            _ => return false,
        };
        if !self.contains(base)
            || base % 4 != 0
            || len > self.end - base
            || irq > 256
            || self.ports.len() >= 32
            || (irq < 256 && matches!(kind, 2 | 5))
        {
            return false;
        }
        let irq = u8::try_from(irq).ok();
        if self.ports.iter().any(|p| {
            (base < p.base + p.len && p.base < base + len) || irq.is_some() && p.irq == irq
        }) {
            return false;
        }
        Arc::make_mut(&mut self.ports).push(Port {
            base,
            len,
            irq,
            device,
        });
        true
    }
    pub fn pending(&self) -> Option<u8> {
        if self.waiting { return None; }
        self.ports
            .iter()
            .filter_map(|p| {
                let line = p.irq?;
                let active = match &p.device {
                    Keyboard { enabled, fifo, .. } => *enabled && !fifo.is_empty(),
                    Gpio { pending, mask, .. } => pending & mask != 0,
                    Timer {
                        control,
                        deadline,
                        hz,
                        ..
                    } => control & 5 == 5 && count(self.ticks, *hz, self.hz) >= *deadline,
                    Rtc {
                        offset,
                        alarm,
                        enabled,
                    } => *enabled && self.wall.wrapping_add(*offset) >= *alarm,
                    _ => false,
                };
                active.then_some(line)
            })
            .chain(self.external_irq)
            .min()
    }
    pub fn input(&mut self, base: Word, value: Word) -> bool {
        let Some(p) = Arc::make_mut(&mut self.ports)
            .iter_mut()
            .find(|p| p.base == base)
        else {
            return false;
        };
        match &mut p.device {
            Keyboard {
                fifo,
                capacity,
                overflow,
                ..
            } => {
                if fifo.len() == *capacity {
                    *overflow = true;
                } else {
                    fifo.push_back(value);
                }
            }
            Gpio {
                input,
                pending,
                direction,
                rising,
                falling,
                ..
            } => {
                *pending |=
                    ((!*input & value & *rising) | (*input & !value & *falling)) & !*direction;
                *input = value;
            }
            _ => return false,
        }
        true
    }
    fn index(&self, a: Word) -> Result<usize, MemoryAccessError> {
        self.ports
            .iter()
            .position(|p| a % 4 == 0 && a >= p.base && a < p.base + p.len)
            .ok_or(MemoryAccessError { address: a })
    }
    pub fn peek(&self, a: Word) -> Result<Word, MemoryAccessError> {
        let p = &self.ports[self.index(a)?];
        let off = a - p.base;
        Ok(match &p.device {
            Keyboard {
                fifo,
                overflow,
                enabled,
                ..
            } => match off {
                0 => fifo.front().copied().unwrap_or(0),
                4 => Word::from(!fifo.is_empty()) + 2 * Word::from(*overflow),
                8 => Word::from(*enabled),
                _ => fifo.len() as Word,
            },
            Display {
                width,
                height,
                cursor,
                control,
                cells,
            } => match off {
                0 => *width,
                4 => *height,
                8 => *cursor,
                12 => *control,
                _ => cells[((off - 16) / 4) as usize],
            },
            Gpio {
                input,
                output,
                direction,
                mask,
                pending,
                rising,
                falling,
            } => match off {
                0 => (*input & !*direction) | (*output & *direction),
                4 => *output,
                8 => *direction,
                12 => *mask,
                16 => *pending,
                20 => *rising,
                _ => *falling,
            },
            Timer {
                hz,
                interval,
                control,
                deadline,
            } => {
                let now = count(self.ticks, *hz, self.hz);
                match off {
                    0 | 4 => halves(now, off),
                    8 => *interval,
                    12 => *control,
                    _ => Word::from(*control & 1 != 0 && now >= *deadline),
                }
            }
            Speaker { frequency, enabled } => {
                if off == 0 {
                    *frequency
                } else {
                    Word::from(*enabled)
                }
            }
            Rtc {
                offset,
                alarm,
                enabled,
            } => {
                let now = self.wall.wrapping_add(*offset);
                match off {
                    0 | 4 => halves(now, off),
                    8 | 12 => halves(*alarm, off),
                    16 => Word::from(*enabled),
                    _ => Word::from(*enabled && now >= *alarm),
                }
            }
        })
    }
    // Aligned MMIO holes and data transfers to explicitly shared RAM.
    // Operations 0/1 are word read/write, 2/3 are byte read/write.
    // A negative response leaves the instruction uncommitted (fault or wait).
    pub(super) fn external(a: Word, write: Word, v: Word) -> Result<Word, MemoryAccessError> {
        #[cfg(target_arch = "wasm32")]
        if a % 4 == 0 || write >= 2 {
            #[link(wasm_import_module = "board")]
            unsafe extern "C" { fn transfer(a: Word, write: Word, v: Word) -> f64; }
            // Synchronous scalar bus. The host never calls back into the CPU here.
            let result = unsafe { transfer(a, write, v) };
            if result >= 0.0 { return Ok(result as Word); }
        }
        #[cfg(feature = "external-board")]
        if (a % 4 == 0 || write >= 2) && BUS.is_set() {
            return BUS.with(|f| f(a, write, v)).ok_or(MemoryAccessError { address: a });
        }
        let _ = (write, v);
        Err(MemoryAccessError { address: a })
    }
    pub fn read(&mut self, a: Word) -> Result<Word, MemoryAccessError> {
        let Ok(i) = self.index(a) else { return Self::external(a, 0, 0) };
        if self.ports[i].base == a && matches!(self.ports[i].device, Keyboard { .. }) {
            if let Keyboard { fifo, .. } = &mut Arc::make_mut(&mut self.ports)[i].device {
                return Ok(fifo.pop_front().unwrap_or(0));
            }
        }
        self.peek(a)
    }
    pub fn write(&mut self, a: Word, v: Word) -> Result<(), MemoryAccessError> {
        let Ok(i) = self.index(a) else { return Self::external(a, 1, v).map(|_| ()) };
        let p = &mut Arc::make_mut(&mut self.ports)[i];
        let off = a - p.base;
        let bad = MemoryAccessError { address: a };
        match &mut p.device {
            Keyboard {
                fifo,
                overflow,
                enabled,
                ..
            } if off == 8 => {
                *enabled = v & 1 != 0;
                if v & 2 != 0 {
                    *overflow = false
                }
                if v & 4 != 0 {
                    fifo.clear()
                }
            }
            Display {
                cursor,
                control,
                cells,
                ..
            } => match off {
                8 => *cursor = v,
                12 => *control = v & 1,
                16.. => Arc::make_mut(cells)[((off - 16) / 4) as usize] = v,
                _ => return Err(bad),
            },
            Gpio {
                output,
                direction,
                mask,
                pending,
                rising,
                falling,
                ..
            } => match off {
                4 => *output = v,
                8 => *direction = v,
                12 => *mask = v,
                16 => *pending &= !v,
                20 => *rising = v,
                24 => *falling = v,
                _ => return Err(bad),
            },
            Timer {
                hz,
                interval,
                control,
                deadline,
            } => {
                let now = count(self.ticks, *hz, self.hz);
                match off {
                    8 | 12 => {
                        if off == 8 {
                            *interval = v
                        } else {
                            *control = v & 7
                        }
                        if *interval == 0 {
                            *control &= !1
                        }
                        *deadline = now + *interval as u64;
                    }
                    16 => {
                        if v & 1 == 1 && *control & 1 != 0 && now >= *deadline {
                            if *control & 2 == 0 {
                                *control &= !1
                            } else {
                                let period = *interval as u64;
                                *deadline += ((now - *deadline) / period + 1) * period;
                            }
                        }
                    }
                    _ => return Err(bad),
                }
            }
            Speaker { frequency, enabled } => {
                if off == 0 {
                    *frequency = v
                } else {
                    *enabled = v & 1 != 0
                }
            }
            Rtc {
                offset,
                alarm,
                enabled,
            } => match off {
                0 | 4 => {
                    *offset = replace_half(self.wall.wrapping_add(*offset), off, v)
                        .wrapping_sub(self.wall)
                }
                8 | 12 => *alarm = replace_half(*alarm, off, v),
                16 => *enabled = v & 1 != 0,
                _ => {
                    if v & 1 != 0 {
                        *enabled = false
                    }
                }
            },
            _ => return Err(bad),
        }
        Ok(())
    }
}
