//! EmberCPU, a byte-addressed 32-bit processor for EmberASM programs.

use std::sync::Arc;

#[cfg_attr(target_arch = "wasm32", path = "external_board.rs")]
mod board;
pub use board::Board;
mod session;
pub use session::Session;
mod instructions;
pub use instructions::*;

pub type Word = u32;

/// CAUSE is zero outside interrupt service. Vectored sources carry n in bits 0..7.
pub const CAUSE_IRQ: Word = 0x100;
pub const CAUSE_INT: Word = 0x200;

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
    stack_enabled: bool,
}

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

    fn aligned_ram(&self, address: Word) -> Result<(usize, usize), MemoryAccessError> {
        let location = self.location(address)?;
        if address & 3 != 0 {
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
        let word = self.chunks[chunk].as_ref().map_or(0, |words| words[offset]);
        Ok((word >> (8 * (address & 3))) & 255)
    }

    /// Instruction loads from shared memory go through the board bus.
    pub fn load_byte(&self, address: Word) -> Result<Word, MemoryAccessError> {
        if self.shared(address) { return Board::external(address, 2, 0); }
        self.read_byte(address)
    }

    pub fn write_byte(&mut self, address: Word, value: Word) -> Result<(), MemoryAccessError> {
        let value = value & 255;
        if self.shared(address) { return Board::external(address, 3, value).map(|_| ()); }
        let (chunk, offset) = self.location(address)?;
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
    /// Read-only to guest code. The low byte holds the active vector.
    pub cause: Word,
    /// HALT stops execution until the CPU is reset or replaced.
    pub halted: bool,
    /// WFI has retired. PC points at the instruction to resume after IRET.
    pub parked: bool,
}

/// A successful hardware interrupt entry can also retire a pending WFI.
pub struct IrqEntry {
    pub retired_wfi: bool,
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
    /// Enable an empty stack once.
    pub fn enable_stack(&mut self) -> bool {
        if self.memory.stack_enabled { return false; }
        self.memory.stack_enabled = true;
        self.sp = self.memory.top();
        true
    }

    pub fn stack_enabled(&self) -> bool { self.memory.stack_enabled }

    fn interruptible(&self) -> bool {
        !self.halted && !self.in_interrupt() && self.s & INTERRUPT_FLAG != 0
    }

    // An IRQ arriving at WFI satisfies that wait immediately. A parked CPU
    // already advanced PC, even when the next instruction is another WFI.
    fn at_wfi(&self) -> bool {
        !self.parked && self.memory.read(self.pc).ok().and_then(|w| EncodedInstruction::decode(w).ok())
            == Some(EncodedInstruction::WaitForInterrupt)
    }

    /// Enter one pending interrupt atomically, before fetching the next instruction.
    pub fn service_interrupt(&mut self) -> Result<bool, InstructionExecutionError> {
        Ok(self.service_interrupt_in(self.memory.top())?.is_some())
    }

    /// Restrict handler targets to the loaded program and report instruction retirement.
    pub fn service_interrupt_in(&mut self, image_end: Word) -> Result<Option<IrqEntry>, InstructionExecutionError> {
        if !self.interruptible() { return Ok(None); }
        let Some(n) = self.memory.board.as_ref().and_then(Board::pending) else { return Ok(None); };
        let retired_wfi = self.at_wfi();
        let resume = if retired_wfi { self.pc.wrapping_add(4) } else { self.pc };
        *self = self.vector_interrupt(n, resume, CAUSE_IRQ, image_end)?;
        Ok(Some(IrqEntry { retired_wfi }))
    }

    // The boot reservation sizes the image and heap. A task may use any RAM stack.
    fn check_stack(&self, push: bool, bytes: Word) -> Result<(), InstructionExecutionError> {
        use InstructionExecutionError::*;
        if !self.stack_enabled() {
            return Err(StackDisabled);
        }
        if self.sp & 3 != 0 || self.sp > self.memory.top() {
            return Err(InvalidStackPointer(self.sp));
        }
        if push {
            let start = self.sp.checked_sub(bytes).ok_or(StackOverflow)?;
            // Check both words of an interrupt frame before any device can see a write.
            for at in (start..self.sp).step_by(4) {
                self.memory.aligned_ram(at).map_err(MemoryAccess)?;
            }
        } else if self.memory.top() - self.sp < bytes {
            return Err(StackUnderflow);
        }
        Ok(())
    }

    fn vector_interrupt(&self, n: u8, resume: Word, source: Word, image_end: Word) -> Result<Self, InstructionExecutionError> {
        let invalid = |_| InstructionExecutionError::InvalidVector(n);
        let target = self.memory.read(4 + Word::from(n) * 4).map_err(invalid)?;
        if target==0 || target & 3 != 0 || target >= image_end || target >= self.memory.stack_bottom() {
            return Err(InstructionExecutionError::InvalidVector(n));
        }
        self.memory.read(target).map_err(invalid)?;
        if self.in_interrupt() { return Err(InstructionExecutionError::NestedInterrupt); }
        self.check_stack(true, 8)?;
        let mut next = self.clone();
        next.memory.write(next.sp - 4, resume).map_err(InstructionExecutionError::MemoryAccess)?;
        next.memory.write(next.sp - 8, self.s).map_err(InstructionExecutionError::MemoryAccess)?;
        next.sp -= 8;
        next.s &= !INTERRUPT_FLAG;
        next.pc = target;
        next.parked = false;
        next.cause = source | Word::from(n);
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
        1 | 21 | 28..=31 | 43 if dst == 0 && operand == 0 => op,
        _ => return 0,
    };
    if EncodedInstruction::decode(word).is_ok() { word } else { 0 }
}
