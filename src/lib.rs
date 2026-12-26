//! EmberCPU, a byte-addressed 32-bit processor for EmberASM programs.

use std::sync::Arc;
use std::collections::BTreeMap;

mod board;
pub use board::Board;
mod instructions;
pub use instructions::*;

pub type Word = u32;

/// CAUSE is zero outside interrupt service. Vectored sources carry n in bits 0..7.
pub const CAUSE_IRQ: Word = 0x100;
pub const CAUSE_INT: Word = 0x200;
pub const CAUSE_DEVICE: Word = 0x300;

pub const CHUNK_COUNT: usize = 256;
pub const WORDS_PER_CHUNK: usize = 1024;
pub const MEMORY_WORDS: usize = CHUNK_COUNT * WORDS_PER_CHUNK;
pub const MEMORY_BYTES: usize = MEMORY_WORDS * 4;
pub const STACK_TOP: Word = MEMORY_BYTES as Word;
pub const STACK_BOTTOM: Word = STACK_TOP - 65536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout { top: Word, bottom: Word }
impl Default for Layout {
    fn default() -> Self { Self { top: STACK_TOP, bottom: STACK_BOTTOM } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pages(Arc<Vec<Option<Arc<Chunk>>>>);
impl Default for Pages {
    fn default() -> Self { Self(Arc::new(vec![None; CHUNK_COUNT])) }
}
impl std::ops::Deref for Pages {
    type Target = [Option<Arc<Chunk>>];
    fn deref(&self) -> &Self::Target { &self.0 }
}

type Chunk = [Word; WORDS_PER_CHUNK];

/// One unified, byte-addressed memory for both program and data.
/// Clones share chunks until a write needs to copy one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    chunks: Pages,
    pub board: Option<Board>,
    layout: Layout,
    devices: BTreeMap<Word, Device>,
    text: BTreeMap<Word, Option<u8>>,
    stack_enabled: bool,
    interrupt_handlers: BTreeMap<Word, Word>,
    pending_switches: std::collections::BTreeSet<Word>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device { Lamp(bool), Switch(bool), TextIn, TextOut }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryAccessError {
    pub address: Word,
}

impl Memory {
    fn mmio(&self,address:Word)->bool { self.board.as_ref().is_some_and(|b|b.contains(address)) }
    pub fn inspect(&self,a:Word)->Result<Word,MemoryAccessError>{
        if self.mmio(a) {return self.board.as_ref().unwrap().peek(a)}
        self.read(a)
    }
    fn shared(&self, address: Word) -> bool {
        self.board.as_ref().is_some_and(|b| b.shared(address))
    }
    pub fn load(&mut self,a:Word)->Result<Word,MemoryAccessError>{
        if self.shared(a) { return Board::external(a, 0, 0); }
        if self.mmio(a) {return self.board.as_mut().unwrap().read(a)}
        self.read(a)
    }
    pub fn top(&self) -> Word { self.layout.top }
    pub fn stack_bottom(&self) -> Word { self.layout.bottom }
    fn location(&self, address: Word) -> Result<(usize, usize), MemoryAccessError> {
        let index = (address / 4) as usize;
        if address >= self.top() || self.mmio(address) {
            return Err(MemoryAccessError { address });
        }
        Ok((index / WORDS_PER_CHUNK, index % WORDS_PER_CHUNK))
    }

    /// Map a new zero-initialized device. Loading code must check collisions first.
    pub fn map_device(&mut self, address: Word, device: Device) -> bool {
        if self.location(address).is_err() || self.devices.contains_key(&address) || (self.stack_enabled && address >= self.stack_bottom()) { return false; }
        if matches!(device, Device::TextIn | Device::TextOut) {
            self.text.insert(address, None);
        }
        self.devices.insert(address, device);
        true
    }

    pub fn device(&self, address: Word) -> Option<Device> { self.devices.get(&address).copied() }

    pub fn set_switch(&mut self, address: Word, value: bool) -> bool {
        if let Some(Device::Switch(state)) = self.devices.get_mut(&address) {
            if *state != value && self.interrupt_handlers.contains_key(&address) { self.pending_switches.insert(address); }
            *state = value; true
        } else { false }
    }

    pub fn set_interrupt_handler(&mut self, address: Word, handler: Word) -> bool {
        if !self.stack_enabled || handler >= self.top() || handler & 3 != 0 || !matches!(self.device(address), Some(Device::Switch(_) | Device::TextIn)) { return false; }
        self.interrupt_handlers.insert(address, handler); true
    }

    fn pending_interrupt(&self) -> Option<(Word, Word)> {
        self.interrupt_handlers.iter().find_map(|(&address, &handler)| {
            let pending = match self.device(address) {
                Some(Device::Switch(_)) => self.pending_switches.contains(&address),
                Some(Device::TextIn) => self.text[&address].is_some(),
                _ => false,
            };
            pending.then_some((address, handler))
        })
    }

    /// One key latch. An unread key keeps the device interrupt pending until consumed.
    pub fn submit_text(&mut self, address: Word, line: &[u8]) -> bool {
        if self.device(address) != Some(Device::TextIn) || line.len() != 1 || !(1..=127).contains(&line[0]) { return false; }
        let cell = self.text.get_mut(&address).unwrap();
        *cell = Some(line[0]);
        true
    }

    /// Inspect a text device's cell without consuming it.
    pub fn text_cell(&self, address: Word) -> Option<u8> {
        self.text.get(&address).copied().flatten()
    }

    // Devices occupy one byte each. A word touching any mapped lane faults
    // before any effects, even if the first byte is ordinary RAM.
    fn aligned_ram(&self, address: Word) -> Result<(usize, usize), MemoryAccessError> {
        let location = self.location(address)?;
        if address & 3 != 0 || self.devices.range(address..address+4).next().is_some() {
            return Err(MemoryAccessError { address });
        }
        Ok(location)
    }

    pub fn read(&self, address: Word) -> Result<Word, MemoryAccessError> {
        let (chunk, offset) = self.aligned_ram(address)?;
        Ok(self.chunks[chunk].as_ref().map_or(0, |words| words[offset]))
    }

    pub fn write(&mut self, address: Word, value: Word) -> Result<(), MemoryAccessError> {
        if self.mmio(address) { return self.board.as_mut().unwrap().write(address,value); }
        if self.shared(address) { return Board::external(address, 1, value).map(|_| ()); }
        self.write_ram(address, value)
    }

    // Physical RAM port for the bus arbiter. Bypass CPU-side wait states.
    pub fn write_ram(&mut self, address: Word, value: Word) -> Result<(), MemoryAccessError> {
        let (chunk, offset) = self.aligned_ram(address)?;
        self.set_word(chunk, offset, value);
        Ok(())
    }

    /// Inspect one byte without consuming input.
    pub fn read_byte(&self, address: Word) -> Result<Word, MemoryAccessError> {
        let (chunk, offset) = self.location(address)?;
        match self.devices.get(&address) {
            Some(Device::Lamp(_) | Device::TextOut) => return Err(MemoryAccessError { address }),
            Some(Device::Switch(value)) => return Ok(Word::from(*value)),
            Some(Device::TextIn) => return Ok(self.text[&address].unwrap_or(0) as Word),
            None => {}
        }
        let word = self.chunks[chunk].as_ref().map_or(0, |words| words[offset]);
        Ok((word >> (8 * (address & 3))) & 255)
    }

    /// Read as an instruction, consuming text input in this memory state only.
    pub fn read_byte_consuming(&mut self, address: Word) -> Result<Word, MemoryAccessError> {
        if self.shared(address) { return Board::external(address, 2, 0); }
        let value = self.read_byte(address)?;
        if value != 0 && self.device(address) == Some(Device::TextIn) {
            *self.text.get_mut(&address).unwrap() = None;
        }
        Ok(value)
    }

    pub fn write_byte(&mut self, address: Word, value: Word) -> Result<(), MemoryAccessError> {
        let value = value & 255;
        if self.shared(address) { return Board::external(address, 3, value).map(|_| ()); }
        let (chunk, offset) = self.location(address)?;
        match self.devices.get_mut(&address) {
            Some(Device::Lamp(state)) => { *state = value != 0; return Ok(()); }
            Some(Device::Switch(_) | Device::TextIn) => return Err(MemoryAccessError { address }),
            Some(Device::TextOut) => {
                if value != 0 && !(32..=126).contains(&value) { return Err(MemoryAccessError { address }); }
                *self.text.get_mut(&address).unwrap() = if value == 0 { None } else { Some(value as u8) };
                return Ok(());
            }
            None => {}
        }
        let shift = 8 * (address & 3);
        let old = self.chunks[chunk].as_ref().map_or(0, |words| words[offset]);
        self.set_word(chunk, offset, (old & !(255 << shift)) | (value << shift));
        Ok(())
    }

    fn set_word(&mut self, chunk: usize, offset: usize, value: Word) {
        if value == 0 && self.chunks[chunk].is_none() { return; }
        let words = Arc::make_mut(&mut self.chunks.0)[chunk].get_or_insert_with(|| Arc::new([0; WORDS_PER_CHUNK]));
        Arc::make_mut(words)[offset] = value;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cpu {
    pub s: Word,
    pub a: Word,
    pub b: Word,
    pub c: Word,
    pub d: Word,
    pub e: Word,
    pub f: Word,
    pub pc: Word,
    pub sp: Word,
    pub memory: Memory,
    /// Read-only to guest code. Direct source-device handlers have no vector.
    pub cause: Word,
    /// HALT stops execution until the CPU is reset or replaced.
    pub halted: bool,
}

impl Cpu {
    pub fn in_interrupt(&self) -> bool { self.cause != 0 }

    /// Construct a new machine before loading code or mapping devices.
    pub fn configured(memory: Word, stack: Word) -> Option<Self> {
        if memory > STACK_TOP || stack < 8 || stack >= memory || (memory | stack) & 3 != 0 { return None; }
        let mut cpu = Self::default();
        cpu.memory.layout = Layout { top: memory, bottom: memory - stack };
        Some(cpu)
    }
    /// Enable an empty stack only if no devices occupy its reserved addresses.
    pub fn enable_stack(&mut self) -> bool {
        if self.memory.stack_enabled || self.memory.devices.range(self.memory.stack_bottom()..).next().is_some() { return false; }
        self.memory.stack_enabled = true;
        self.sp = self.memory.top();
        true
    }

    pub fn stack_enabled(&self) -> bool { self.memory.stack_enabled }

    /// Enter one pending interrupt atomically, before fetching the next instruction.
    pub fn service_interrupt(&mut self) -> Result<bool, InstructionExecutionError> {
        if self.halted || self.in_interrupt() || self.s & INTERRUPT_FLAG == 0 { return Ok(false); }
        if let Some(n) = self.memory.board.as_ref().and_then(Board::pending) {
            *self = self.vector_interrupt(n, self.pc, CAUSE_IRQ)?;
            return Ok(true)
        }
        let Some((address, handler)) = self.memory.pending_interrupt() else { return Ok(false); };
        let mut next = self.enter_interrupt(handler, self.pc, CAUSE_DEVICE)?;
        next.memory.pending_switches.remove(&address);
        *self = next;
        Ok(true)
    }

    fn vector_interrupt(&self, n: u8, resume: Word, source: Word) -> Result<Self, InstructionExecutionError> {
        let invalid = |_| InstructionExecutionError::InvalidVector(n);
        let target = self.memory.read(4 + Word::from(n) * 4).map_err(invalid)?;
        if target==0 || target & 3 != 0 || target >= self.memory.stack_bottom() {
            return Err(InstructionExecutionError::InvalidVector(n));
        }
        self.memory.read(target).map_err(invalid)?;
        self.enter_interrupt(target, resume, source | Word::from(n))
    }
    fn enter_interrupt(&self, handler: Word, resume: Word, cause: Word) -> Result<Self, InstructionExecutionError> {
        if self.in_interrupt() { return Err(InstructionExecutionError::NestedInterrupt); }
        if !self.stack_enabled() { return Err(InstructionExecutionError::StackDisabled); }
        if self.sp & 3 != 0 || !(self.memory.stack_bottom()..=self.memory.top()).contains(&self.sp) { return Err(InstructionExecutionError::InvalidStackPointer(self.sp)); }
        if self.sp < self.memory.stack_bottom() + 8 { return Err(InstructionExecutionError::StackOverflow); }
        let mut next = self.clone();
        next.memory.write(next.sp - 4, resume).map_err(InstructionExecutionError::MemoryAccess)?;
        next.memory.write(next.sp - 8, self.s).map_err(InstructionExecutionError::MemoryAccess)?;
        next.sp -= 8;
        next.s &= !INTERRUPT_FLAG;
        next.pc = handler;
        next.cause = cause;
        Ok(next)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstructionExecutionError {
    MemoryAccess(MemoryAccessError),
    Unaligned(Word),
    StackDisabled,
    StackOverflow,
    StackUnderflow,
    InvalidStackPointer(Word),
    InvalidReturnAddress(Word),
    NotInInterrupt,
    InvalidVector(u8),
    NestedInterrupt,
    ReadOnlyRegister,
    /// Division by zero leaves the CPU state unchanged.
    DivisionByZero,
}

pub trait Instruction {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError>;
}

/// Advance the instruction pointer by one word, wrapping at the word limit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Nop;

impl Instruction for Nop {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        let mut next = cpu.clone();
        next.pc = next.pc.wrapping_add(4);
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_is_lazy_and_zero_filled() {
        let mut memory = Memory::default();
        assert!(memory.chunks.iter().all(Option::is_none));
        assert_eq!(memory.read(0), Ok(0));
        assert_eq!(memory.read((MEMORY_BYTES - 4) as Word), Ok(0));
        memory.write(12, 0).unwrap();
        assert!(memory.chunks.iter().all(Option::is_none));
        memory.write(12, 7).unwrap();
        assert_eq!(memory.chunks.iter().filter(|c| c.is_some()).count(), 1);
        assert_eq!(memory.read(12), Ok(7));
        assert_eq!(memory.read(16), Ok(0));
    }

    #[test]
    fn chunk_boundaries_and_out_of_bounds() {
        let mut memory = Memory::default();
        for (address, value) in [(4092, 1), (4096, 2), ((MEMORY_BYTES - 4) as Word, 3)] {
            memory.write(address, value).unwrap();
            assert_eq!(memory.read(address), Ok(value));
        }
        let error = MemoryAccessError {
            address: MEMORY_BYTES as Word,
        };
        assert_eq!(memory.read(error.address), Err(error));
        assert_eq!(memory.write(error.address, 1), Err(error));
        assert!(memory.read(Word::MAX).is_err());
    }

    #[test]
    fn cloning_and_writing_copies_only_the_changed_chunk() {
        let mut original = Memory::default();
        original.write(0, 11).unwrap();
        original.write(4096, 22).unwrap();
        let mut copy = original.clone();
        assert!(Arc::ptr_eq(
            original.chunks[0].as_ref().unwrap(),
            copy.chunks[0].as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            original.chunks[1].as_ref().unwrap(),
            copy.chunks[1].as_ref().unwrap()
        ));
        copy.write(0, 33).unwrap();
        assert_eq!(original.read(0), Ok(11));
        assert_eq!(copy.read(0), Ok(33));
        assert!(!Arc::ptr_eq(
            original.chunks[0].as_ref().unwrap(),
            copy.chunks[0].as_ref().unwrap()
        ));
        assert!(Arc::ptr_eq(
            original.chunks[1].as_ref().unwrap(),
            copy.chunks[1].as_ref().unwrap()
        ));
    }

    #[test]
    fn nop_returns_a_new_cpu_and_advances_pc() {
        let mut cpu = Cpu {
            a: 1,
            b: 2,
            c: 3,
            pc: 9,
            ..Cpu::default()
        };
        cpu.memory.write(0, 42).unwrap();
        let next = Nop.execute(&cpu).unwrap();
        assert_eq!(cpu.pc, 9);
        assert_eq!(next.pc, 13);
        assert_eq!((next.a, next.b, next.c), (1, 2, 3));
        assert_eq!(next.memory.read(0), Ok(42));
        assert!(Arc::ptr_eq(
            cpu.memory.chunks[0].as_ref().unwrap(),
            next.memory.chunks[0].as_ref().unwrap()
        ));
        cpu.pc = Word::MAX - 3;
        assert_eq!(Nop.execute(&cpu).unwrap().pc, 0);
    }
}
// Reject out-of-range fields before packing. The same decoder used by step()
// validates register numbers, allowed opcodes and reserved bits.
pub fn encode_instruction(op: Word, dst: Word, operand: Word, offset: i32) -> Word {
    if op > 255 || dst > 15 || (!matches!(op, 6 | 7 | 38 | 39) && offset != 0) { return 0; }
    let word = match op {
        9..=11 | 15 | 20 | 32..=35 if dst == 0 && operand < MEMORY_BYTES as Word => op | operand << 8,
        42 if dst == 0 && operand <= 255 => op | operand << 8,
        36 | 37 | 40 | 41 if operand < MEMORY_BYTES as Word => op | dst << 8 | operand << 12,
        2 | 128..=255 if operand < (1 << 20) => op | dst << 8 | operand << 12,
        3..=8 | 12..=14 | 22..=27 | 38 | 39 if operand < 16 && i16::try_from(offset).is_ok() =>
            op | dst << 8 | operand << 12 | (offset as Word) << 16,
        18 | 19 if operand == 0 => op | dst << 8,
        1 | 21 | 28..=31 if dst == 0 && operand == 0 => op,
        _ => return 0,
    };
    if EncodedInstruction::decode(word).is_ok() { word } else { 0 }
}
