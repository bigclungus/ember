//! Single-word instruction set. See the README for the bit layout and semantics.
use crate::{Cpu, Instruction, InstructionExecutionError, Nop, Word};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Register {
    A = 0,
    B = 1,
    C = 2,
    S = 3,
    PC = 4,
    SP = 5,
    D = 6,
    E = 7,
    F = 8,
    CAUSE = 9,
}

impl Register {
    fn read(self, cpu: &Cpu) -> Word {
        match self {
            Self::A => cpu.a,
            Self::B => cpu.b,
            Self::C => cpu.c,
            Self::D => cpu.d,
            Self::E => cpu.e,
            Self::F => cpu.f,
            Self::S => cpu.s,
            Self::PC => cpu.pc,
            Self::SP => cpu.sp,
            Self::CAUSE => cpu.cause,
        }
    }
    fn check_writable(self) -> Result<(), InstructionExecutionError> {
        if self == Self::CAUSE { Err(InstructionExecutionError::ReadOnlyRegister) } else { Ok(()) }
    }
    fn write(self, cpu: &mut Cpu, value: Word) {
        match self {
            Self::A => cpu.a = value,
            Self::B => cpu.b = value,
            Self::C => cpu.c = value,
            Self::D => cpu.d = value,
            Self::E => cpu.e = value,
            Self::F => cpu.f = value,
            Self::S => cpu.s = value,
            Self::PC => cpu.pc = value,
            Self::SP => cpu.sp = value,
            Self::CAUSE => unreachable!("destinations are checked before execution"),
        }
    }
    fn from_bits(bits: Word) -> Result<Self, DecodeError> {
        match bits {
            0 => Ok(Self::A),
            1 => Ok(Self::B),
            2 => Ok(Self::C),
            3 => Ok(Self::S),
            4 => Ok(Self::PC),
            5 => Ok(Self::SP),
            6 => Ok(Self::D),
            7 => Ok(Self::E),
            8 => Ok(Self::F),
            9 => Ok(Self::CAUSE),
            _ => Err(DecodeError::InvalidRegister),
        }
    }
}

fn advance(cpu: &mut Cpu) {
    cpu.pc = cpu.pc.wrapping_add(4);
}

/// Arithmetic writes the low word and reports a wrap in S bit 1.
pub const EQUAL_FLAG: Word = 1;
pub const OVERFLOW_FLAG: Word = 2;
pub const INTERRUPT_FLAG: Word = 4;
pub const LESS_FLAG: Word = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Operation {
    Move = 3,
    Add = 4,
    Subtract = 5,
    Compare = 8,
    And = 12,
    Or = 13,
    Xor = 14,
    Multiply = 22,
    Divide = 23,
    ShiftLeft = 24,
    ShiftRight = 25,
    RotateLeft = 26,
    RotateRight = 27,
}

impl Operation {
    fn decode(op: Word) -> Result<Self, DecodeError> {
        Ok(match op {
            3 => Self::Move,
            4 => Self::Add,
            5 => Self::Subtract,
            8 => Self::Compare,
            12 => Self::And,
            13 => Self::Or,
            14 => Self::Xor,
            22 => Self::Multiply,
            23 => Self::Divide,
            24 => Self::ShiftLeft,
            25 => Self::ShiftRight,
            26 => Self::RotateLeft,
            27 => Self::RotateRight,
            _ => return Err(DecodeError::UnknownOpcode),
        })
    }

    // Both operand forms read the original registers, including S, SP and PC.
    fn apply(self, cpu: &Cpu, dst: Register, rhs: Word) -> Result<Cpu, InstructionExecutionError> {
        if self != Self::Compare { dst.check_writable()?; }
        let lhs = dst.read(cpu);
        let mut next = cpu.clone();
        let mut write_arithmetic = |(value, wrapped): (Word, bool)| {
            dst.write(&mut next, value);
            next.s = (next.s & !OVERFLOW_FLAG) | if wrapped { OVERFLOW_FLAG } else { 0 };
        };
        match self {
            Self::Compare => {
                let flags = match lhs.cmp(&rhs) {
                    std::cmp::Ordering::Less => LESS_FLAG,
                    std::cmp::Ordering::Equal => EQUAL_FLAG,
                    std::cmp::Ordering::Greater => 0,
                };
                next.s = (cpu.s & !(EQUAL_FLAG | LESS_FLAG)) | flags;
            }
            Self::Add => write_arithmetic(lhs.overflowing_add(rhs)),
            Self::Subtract => write_arithmetic(lhs.overflowing_sub(rhs)),
            Self::Multiply => write_arithmetic(lhs.overflowing_mul(rhs)),
            Self::Divide => {
                if rhs == 0 {
                    return Err(InstructionExecutionError::DivisionByZero);
                }
                write_arithmetic((lhs / rhs, false));
            }
            Self::Move => dst.write(&mut next, rhs),
            Self::And => dst.write(&mut next, lhs & rhs),
            Self::Or => dst.write(&mut next, lhs | rhs),
            Self::Xor => dst.write(&mut next, lhs ^ rhs),
            Self::ShiftLeft => dst.write(&mut next, lhs.checked_shl(rhs).unwrap_or(0)),
            Self::ShiftRight => dst.write(&mut next, lhs.checked_shr(rhs).unwrap_or(0)),
            Self::RotateLeft => dst.write(&mut next, lhs.rotate_left(rhs)),
            Self::RotateRight => dst.write(&mut next, lhs.rotate_right(rhs)),
        }
        advance(&mut next);
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Register(Register),
    Immediate(Word),
}

fn effective_address(cpu: &Cpu, base: Register, offset: i16) -> Result<Word, InstructionExecutionError> {
    let value = base.read(cpu);
    // Address calculation must not wrap into a valid cell.
    value.checked_add_signed(i32::from(offset)).ok_or_else(|| {
        InstructionExecutionError::MemoryAccess(crate::MemoryAccessError {
            address: value.wrapping_add_signed(i32::from(offset)),
        })
    })
}

/// Load a word from the address held in `src` into `dst`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Load {
    pub dst: Register,
    pub src: Register,
    pub offset: i16,
}
impl Instruction for Load {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        load_word(cpu, self.dst, effective_address(cpu, self.src, self.offset)?)
    }
}

fn aligned(address: Word) -> Result<(), InstructionExecutionError> {
    if address & 3 != 0 { return Err(InstructionExecutionError::Unaligned(address)); }
    Ok(())
}

fn load_byte(cpu: &Cpu, dst: Register, address: Word) -> Result<Cpu, InstructionExecutionError> {
    dst.check_writable()?;
    let mut next = cpu.clone();
    let value = next.memory.load_byte(address).map_err(InstructionExecutionError::MemoryAccess)?;
    dst.write(&mut next, value);
    advance(&mut next);
    Ok(next)
}

fn store_byte(cpu: &Cpu, src: Register, address: Word) -> Result<Cpu, InstructionExecutionError> {
    let mut next = cpu.clone();
    next.memory.write_byte(address, src.read(cpu)).map_err(InstructionExecutionError::MemoryAccess)?;
    advance(&mut next);
    Ok(next)
}

fn load_word(cpu: &Cpu, dst: Register, address: Word) -> Result<Cpu, InstructionExecutionError> {
    dst.check_writable()?;
    aligned(address)?;
    let mut next = cpu.clone();
    let value = next.memory.load(address).map_err(InstructionExecutionError::MemoryAccess)?;
    dst.write(&mut next, value);
    advance(&mut next);
    Ok(next)
}

/// Store `src` at the address held in `dst`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    pub dst: Register,
    pub src: Register,
    pub offset: i16,
}
impl Instruction for Store {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        store_word(cpu, self.src, effective_address(cpu, self.dst, self.offset)?)
    }
}

fn store_word(cpu: &Cpu, src: Register, address: Word) -> Result<Cpu, InstructionExecutionError> {
    aligned(address)?;
    let mut next = cpu.clone();
    next.memory.write(address, src.read(cpu)).map_err(InstructionExecutionError::MemoryAccess)?;
    advance(&mut next);
    Ok(next)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum JumpCondition {
    Always = 9,
    Equal = 10,
    NotEqual = 11,
    Overflow = 15,
    Less = 32,
    Greater = 33,
    LessEqual = 34,
    GreaterEqual = 35,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jump {
    pub target: Word,
    pub condition: JumpCondition,
}
impl Instruction for Jump {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        let equal = cpu.s & EQUAL_FLAG != 0;
        let less = cpu.s & LESS_FLAG != 0;
        let taken = match self.condition {
            JumpCondition::Always => true,
            JumpCondition::Equal => equal,
            JumpCondition::NotEqual => !equal,
            JumpCondition::Overflow => cpu.s & OVERFLOW_FLAG != 0,
            JumpCondition::Less => less,
            JumpCondition::Greater => !less && !equal,
            JumpCondition::LessEqual => less || equal,
            JumpCondition::GreaterEqual => !less,
        };
        let mut next = cpu.clone();
        if taken {
            aligned(self.target)?;
            if self.target >= cpu.memory.top() {
                return Err(InstructionExecutionError::MemoryAccess(crate::MemoryAccessError {
                    address: self.target,
                }));
            }
            next.pc = self.target;
        } else {
            advance(&mut next);
        }
        Ok(next)
    }
}

fn check_stack(cpu: &Cpu, push: bool) -> Result<(), InstructionExecutionError> {
    if !cpu.stack_enabled() {
        return Err(InstructionExecutionError::StackDisabled);
    }
    if cpu.sp & 3 != 0 || !(cpu.memory.stack_bottom()..=cpu.memory.top()).contains(&cpu.sp) {
        return Err(InstructionExecutionError::InvalidStackPointer(cpu.sp));
    }
    if push && cpu.sp == cpu.memory.stack_bottom() {
        return Err(InstructionExecutionError::StackOverflow);
    }
    if !push && cpu.sp == cpu.memory.top() {
        return Err(InstructionExecutionError::StackUnderflow);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Push {
    pub reg: Register,
}
impl Instruction for Push {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        check_stack(cpu, true)?;
        let value = self.reg.read(cpu);
        let mut next = cpu.clone();
        next.sp -= 4;
        next.memory.write(next.sp, value).map_err(InstructionExecutionError::MemoryAccess)?;
        advance(&mut next);
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pop {
    pub reg: Register,
}
impl Instruction for Pop {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        self.reg.check_writable()?;
        check_stack(cpu, false)?;
        let mut next = cpu.clone();
        let value = next.memory.read(cpu.sp).map_err(InstructionExecutionError::MemoryAccess)?;
        next.sp += 4;
        self.reg.write(&mut next, value);
        advance(&mut next);
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    pub target: Word,
}
impl Instruction for Call {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        check_stack(cpu, true)?;
        aligned(self.target)?;
        if self.target >= cpu.memory.top() {
            return Err(InstructionExecutionError::MemoryAccess(crate::MemoryAccessError {
                address: self.target,
            }));
        }
        let mut next = cpu.clone();
        next.sp -= 4;
        next.memory.write(next.sp, cpu.pc.wrapping_add(4)).map_err(InstructionExecutionError::MemoryAccess)?;
        next.pc = self.target;
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ret;
impl Instruction for Ret {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        check_stack(cpu, false)?;
        let mut next = cpu.clone();
        let target = next.memory.read(cpu.sp).map_err(InstructionExecutionError::MemoryAccess)?;
        if target & 3 != 0 || target >= cpu.memory.top() {
            return Err(InstructionExecutionError::InvalidReturnAddress(target));
        }
        next.sp += 4;
        next.pc = target;
        Ok(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodedInstruction {
    Nop,
    Halt,
    WaitForInterrupt,
    Binary { op: Operation, dst: Register, src: Operand },
    Load(Load),
    Store(Store),
    LoadByte(Load),
    StoreByte(Store),
    LoadByteDirect { dst: Register, address: Word },
    StoreByteDirect { src: Register, address: Word },
    LoadDirect { dst: Register, address: Word },
    StoreDirect { src: Register, address: Word },
    Jump(Jump),
    Push(Push),
    Pop(Pop),
    Call(Call),
    Ret,
    EnableInterrupts,
    DisableInterrupts,
    InterruptReturn,
    SoftwareInterrupt(u8),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    UnknownOpcode,
    InvalidRegister,
    ReservedBits,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    ReadOnlyRegister,
    ImmediateTooLarge,
}

impl EncodedInstruction {
    // The first register is a source for CMP, PUSH and memory stores.
    fn writes_cause(&self) -> bool {
        match self {
            Self::Binary { op, dst, .. } => *op != Operation::Compare && *dst == Register::CAUSE,
            Self::Load(i) | Self::LoadByte(i) => i.dst == Register::CAUSE,
            Self::LoadDirect { dst, .. } | Self::LoadByteDirect { dst, .. } => *dst == Register::CAUSE,
            Self::Pop(i) => i.reg == Register::CAUSE,
            _ => false,
        }
    }

    /// Address written by a successfully executed instruction, using pre-step registers.
    pub fn written_address(&self, before: &Cpu) -> Option<Word> {
        match self {
            Self::Store(i) | Self::StoreByte(i) => effective_address(before, i.dst, i.offset).ok(),
            Self::StoreDirect { address, .. } | Self::StoreByteDirect { address, .. } => Some(*address),
            Self::Push(_) | Self::Call(_) => before.sp.checked_sub(4),
            _ => None,
        }
    }

    /// Encode a canonical 32-bit instruction word. The low byte selects the format.
    pub fn encode(self) -> Result<Word, EncodeError> {
        if self.writes_cause() { return Err(EncodeError::ReadOnlyRegister); }
        let pair = |op: Word, dst: Register, src: Register, offset: i16| {
            op | (dst as Word) << 8 | (src as Word) << 12 | (offset as Word) << 16
        };
        Ok(match self {
            Self::Nop => 1,
            Self::Halt => 31,
            Self::WaitForInterrupt => 43,
            Self::Binary { op, dst, src: Operand::Register(src) } => pair(op as Word, dst, src, 0),
            Self::Binary { op, dst, src: Operand::Immediate(value) } => {
                if value > 0xf_ffff {
                    return Err(EncodeError::ImmediateTooLarge);
                }
                let code = if op == Operation::Move { 2 } else { op as Word | 0x80 };
                code | (dst as Word) << 8 | value << 12
            }
            Self::Load(i) => pair(6, i.dst, i.src, i.offset),
            Self::Store(i) => pair(7, i.dst, i.src, i.offset),
            Self::LoadByte(i) => pair(38, i.dst, i.src, i.offset),
            Self::StoreByte(i) => pair(39, i.dst, i.src, i.offset),
            Self::LoadByteDirect { dst: reg, address } | Self::StoreByteDirect { src: reg, address } |
            Self::LoadDirect { dst: reg, address } | Self::StoreDirect { src: reg, address } => {
                if address >= crate::MEMORY_BYTES as Word {
                    return Err(EncodeError::ImmediateTooLarge);
                }
                let opcode = match self {
                    Self::LoadDirect { .. } => 36, Self::StoreDirect { .. } => 37,
                    Self::LoadByteDirect { .. } => 40, _ => 41,
                };
                opcode | (reg as Word) << 8 | address << 12
            }
            Self::Push(i) => 18 | ((i.reg as Word) << 8),
            Self::Pop(i) => 19 | ((i.reg as Word) << 8),
            Self::Call(i) => {
                if i.target >= crate::MEMORY_BYTES as Word {
                    return Err(EncodeError::ImmediateTooLarge);
                }
                20 | (i.target << 8)
            }
            Self::Ret => 21,
            Self::EnableInterrupts => 28,
            Self::DisableInterrupts => 29,
            Self::InterruptReturn => 30,
            Self::SoftwareInterrupt(n) => 42 | (n as Word) << 8,
            Self::Jump(i) => {
                if i.target >= crate::MEMORY_BYTES as Word {
                    return Err(EncodeError::ImmediateTooLarge);
                }
                (i.condition as Word) | (i.target << 8)
            }
        })
    }

    pub fn decode(word: Word) -> Result<Self, DecodeError> {
        let code = word & 255;
        let first = || Register::from_bits((word >> 8) & 15);
        let second = || Register::from_bits((word >> 12) & 15);
        let offset = (word >> 16) as i16;
        let instruction = match code {
            1 | 21 | 28..=31 | 43 => {
                if word != code {
                    return Err(DecodeError::ReservedBits);
                }
                match code {
                    1 => Self::Nop,
                    21 => Self::Ret,
                    28 => Self::EnableInterrupts,
                    29 => Self::DisableInterrupts,
                    30 => Self::InterruptReturn,
                    31 => Self::Halt,
                    _ => Self::WaitForInterrupt,
                }
            }
            42 => {
                if word >> 16 != 0 { return Err(DecodeError::ReservedBits); }
                Self::SoftwareInterrupt((word >> 8) as u8)
            }
            18 | 19 => {
                if word >> 12 != 0 {
                    return Err(DecodeError::ReservedBits);
                }
                let reg = first()?;
                if code == 18 { Self::Push(Push { reg }) } else { Self::Pop(Pop { reg }) }
            }
            9..=11 | 15 | 20 | 32..=35 => {
                let target = word >> 8;
                if target >= crate::MEMORY_BYTES as Word {
                    return Err(DecodeError::ReservedBits);
                }
                let condition = match code {
                    9 => JumpCondition::Always,
                    10 => JumpCondition::Equal,
                    11 => JumpCondition::NotEqual,
                    15 => JumpCondition::Overflow,
                    20 => return Ok(Self::Call(Call { target })),
                    32 => JumpCondition::Less,
                    33 => JumpCondition::Greater,
                    34 => JumpCondition::LessEqual,
                    _ => JumpCondition::GreaterEqual,
                };
                Self::Jump(Jump { target, condition })
            }
            6 => Self::Load(Load { dst: first()?, src: second()?, offset }),
            7 => Self::Store(Store { dst: first()?, src: second()?, offset }),
            38 => Self::LoadByte(Load { dst: first()?, src: second()?, offset }),
            39 => Self::StoreByte(Store { dst: first()?, src: second()?, offset }),
            36 | 37 | 40 | 41 => {
                let address = word >> 12;
                if address >= crate::MEMORY_BYTES as Word {
                    return Err(DecodeError::ReservedBits);
                }
                match code {
                    36 => Self::LoadDirect { dst: first()?, address },
                    37 => Self::StoreDirect { src: first()?, address },
                    40 => Self::LoadByteDirect { dst: first()?, address },
                    _ => Self::StoreByteDirect { src: first()?, address },
                }
            }
            2 | 128..=255 => {
                let op = if code == 2 {
                    Operation::Move
                } else {
                    let op = Operation::decode(code & 127)?;
                    if op == Operation::Move {
                        return Err(DecodeError::UnknownOpcode);
                    }
                    op
                };
                Self::Binary { op, dst: first()?, src: Operand::Immediate(word >> 12) }
            }
            _ => {
                let op = Operation::decode(code)?;
                if offset != 0 {
                    return Err(DecodeError::ReservedBits);
                }
                Self::Binary { op, dst: first()?, src: Operand::Register(second()?) }
            }
        };
        if instruction.writes_cause() { return Err(DecodeError::InvalidRegister); }
        Ok(instruction)
    }
}
impl Instruction for EncodedInstruction {
    fn execute(&self, cpu: &Cpu) -> Result<Cpu, InstructionExecutionError> {
        if cpu.halted || cpu.parked {
            return Ok(cpu.clone());
        }
        match self {
            Self::Nop => Nop.execute(cpu),
            Self::WaitForInterrupt => {
                let mut next = Nop.execute(cpu)?;
                // Don't get stuck in a context that cannot accept a hardware IRQ.
                next.parked = cpu.interruptible()
                    && cpu.memory.board.as_ref().and_then(crate::Board::pending).is_none();
                Ok(next)
            }
            Self::Halt => {
                let mut next = cpu.clone();
                next.halted = true;
                Ok(next)
            }
            Self::Binary { op, dst, src } => {
                let rhs = match src {
                    Operand::Register(reg) => reg.read(cpu),
                    Operand::Immediate(n) => *n,
                };
                op.apply(cpu, *dst, rhs)
            }
            Self::LoadByte(i) => load_byte(cpu, i.dst, effective_address(cpu, i.src, i.offset)?),
            Self::StoreByte(i) => store_byte(cpu, i.src, effective_address(cpu, i.dst, i.offset)?),
            Self::LoadByteDirect { dst, address } => load_byte(cpu, *dst, *address),
            Self::StoreByteDirect { src, address } => store_byte(cpu, *src, *address),
            Self::Load(i) => i.execute(cpu),
            Self::Store(i) => i.execute(cpu),
            Self::LoadDirect { dst, address } => load_word(cpu, *dst, *address),
            Self::StoreDirect { src, address } => store_word(cpu, *src, *address),
            Self::Jump(i) => i.execute(cpu),
            Self::Push(i) => i.execute(cpu),
            Self::Pop(i) => i.execute(cpu),
            Self::Call(i) => i.execute(cpu),
            Self::Ret => Ret.execute(cpu),
            Self::EnableInterrupts | Self::DisableInterrupts => {
                let mut next = cpu.clone();
                if *self == Self::EnableInterrupts {
                    next.s |= INTERRUPT_FLAG;
                } else {
                    next.s &= !INTERRUPT_FLAG;
                }
                advance(&mut next);
                Ok(next)
            }
            Self::SoftwareInterrupt(n) => {
                cpu.vector_interrupt(*n, cpu.pc.wrapping_add(4), crate::CAUSE_INT, cpu.memory.top())
            }
            Self::InterruptReturn => {
                if !cpu.in_interrupt() {
                    return Err(InstructionExecutionError::NotInInterrupt);
                }
                check_stack(cpu, false)?;
                if cpu.sp > cpu.memory.top() - 8 {
                    return Err(InstructionExecutionError::StackUnderflow);
                }
                let flags = cpu.memory.read(cpu.sp).map_err(InstructionExecutionError::MemoryAccess)?;
                let target = cpu.memory.read(cpu.sp + 4).map_err(InstructionExecutionError::MemoryAccess)?;
                if target & 3 != 0 || target >= cpu.memory.top() {
                    return Err(InstructionExecutionError::InvalidReturnAddress(target));
                }
                let mut next = cpu.clone();
                next.sp += 8;
                next.s = flags;
                next.pc = target;
                next.cause = 0;
                Ok(next)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MEMORY_BYTES, MemoryAccessError};
    #[test]
    fn encoding_roundtrips_and_rejects_invalid_words() {
        use Register::*;
        let instructions = [
            EncodedInstruction::Nop,
            EncodedInstruction::Halt,
            EncodedInstruction::WaitForInterrupt,
            EncodedInstruction::Binary { op: Operation::Move, dst: C, src: Operand::Immediate(0xf_ffff) },
            EncodedInstruction::Binary { op: Operation::Move, dst: A, src: Operand::Register(B) },
            EncodedInstruction::Binary { op: Operation::Add, dst: B, src: Operand::Register(C) },
            EncodedInstruction::Binary { op: Operation::Subtract, dst: C, src: Operand::Register(A) },
            EncodedInstruction::Load(Load { dst: A, src: A, offset: 0 }),
            EncodedInstruction::Store(Store { dst: B, src: B, offset: 0 }),
            EncodedInstruction::Binary { op: Operation::Compare, dst: S, src: Operand::Register(A) },
            EncodedInstruction::Binary { op: Operation::And, dst: A, src: Operand::Register(B) },
            EncodedInstruction::Binary { op: Operation::Or, dst: B, src: Operand::Register(C) },
            EncodedInstruction::Binary { op: Operation::Xor, dst: C, src: Operand::Register(S) },
            EncodedInstruction::Jump(Jump { target: 1048575, condition: JumpCondition::Always }),
            EncodedInstruction::Jump(Jump { target: 5, condition: JumpCondition::Equal }),
            EncodedInstruction::Jump(Jump { target: 0, condition: JumpCondition::NotEqual }),
            EncodedInstruction::Jump(Jump { target: 17, condition: JumpCondition::Overflow }),
        ];
        for instruction in instructions {
            assert_eq!(EncodedInstruction::decode(instruction.encode().unwrap()), Ok(instruction));
        }
        assert_eq!(EncodedInstruction::decode(1), Ok(EncodedInstruction::Nop));
        assert_eq!(EncodedInstruction::decode(0), Err(DecodeError::UnknownOpcode));
        assert_eq!(EncodedInstruction::decode(0x101), Err(DecodeError::ReservedBits));
        assert_eq!(EncodedInstruction::decode(31 | (1 << 8)), Err(DecodeError::ReservedBits));
        assert_eq!(EncodedInstruction::decode(9 | (1048576 << 8)), Err(DecodeError::ReservedBits));
        assert_eq!(EncodedInstruction::decode(3 | (1 << 16)), Err(DecodeError::ReservedBits));
        assert_eq!(
            EncodedInstruction::Binary { op: Operation::Move, dst: A, src: Operand::Immediate(0x10_0000) }
                .encode(),
            Err(EncodeError::ImmediateTooLarge)
        );
    }
    #[test]
    fn direct_addresses_and_reserved_fields() {
        use EncodedInstruction::{LoadDirect, StoreDirect};
        for address in [0, 1, 1048575] {
            for ins in [LoadDirect { dst: Register::F, address }, StoreDirect { src: Register::PC, address }] {
                assert_eq!(EncodedInstruction::decode(ins.encode().unwrap()), Ok(ins));
            }
        }
        for opcode in [36, 37, 40, 41] {
            assert!(EncodedInstruction::decode(opcode | 1 << 29).is_ok());
            assert_eq!(EncodedInstruction::decode(opcode | 10 << 8), Err(DecodeError::InvalidRegister));
        }
        assert_eq!(LoadDirect { dst: Register::A, address: 1048576 }.encode(), Err(EncodeError::ImmediateTooLarge));
        assert_eq!(
            StoreDirect { src: Register::B, address: Word::MAX }.encode(),
            Err(EncodeError::ImmediateTooLarge)
        );
    }

    #[test]
    fn bitwise_ops_use_input_registers_and_advance() {
        use Register::*;
        let cpu = Cpu { a: 0b1010, b: 0b1100, s: 0x80, pc: 9, ..Cpu::default() };
        assert_eq!(
            (
                EncodedInstruction::Binary { op: Operation::And, dst: A, src: Operand::Register(B) }
                    .execute(&cpu)
                    .unwrap()
                    .a,
                EncodedInstruction::Binary { op: Operation::Or, dst: A, src: Operand::Register(B) }
                    .execute(&cpu)
                    .unwrap()
                    .a,
                EncodedInstruction::Binary { op: Operation::Xor, dst: A, src: Operand::Register(B) }
                    .execute(&cpu)
                    .unwrap()
                    .a
            ),
            (8, 14, 6)
        );
        let result = EncodedInstruction::Binary { op: Operation::Xor, dst: S, src: Operand::Register(S) }
            .execute(&cpu)
            .unwrap();
        assert_eq!((result.s, result.pc, cpu.s), (0, 13, 0x80));
    }
    #[test]
    fn comparison_and_jumps_preserve_other_flags_and_input() {
        use Register::*;
        let cpu = Cpu { s: 0x10, a: 4, b: 4, pc: 3, ..Cpu::default() };
        let equal = EncodedInstruction::Binary { op: Operation::Compare, dst: A, src: Operand::Register(B) }
            .execute(&cpu)
            .unwrap();
        assert_eq!((cpu.s, cpu.pc), (0x10, 3));
        assert_eq!((equal.s, equal.pc), (0x11, 7));
        let cmp_s = EncodedInstruction::Binary { op: Operation::Compare, dst: S, src: Operand::Register(A) }
            .execute(&equal)
            .unwrap();
        assert_eq!((cmp_s.s, cmp_s.pc), (0x10, 11));
        for (condition, state, expected) in [
            (JumpCondition::Always, &cpu, 100),
            (JumpCondition::Equal, &equal, 100),
            (JumpCondition::Equal, &cpu, 7),
            (JumpCondition::NotEqual, &cpu, 100),
            (JumpCondition::NotEqual, &equal, 11),
        ] {
            assert_eq!(Jump { target: 100, condition }.execute(state).unwrap().pc, expected);
        }
        assert!(Jump { target: MEMORY_BYTES as Word, condition: JumpCondition::Always }.execute(&cpu).is_err());
        assert_eq!(
            Jump { target: MEMORY_BYTES as Word, condition: JumpCondition::Equal }.execute(&cpu).unwrap().pc,
            7
        );
    }
    #[test]
    fn arithmetic_wraps_and_jo_observes_the_flag() {
        use Register::*;
        let cpu = Cpu { a: Word::MAX, b: 1, s: EQUAL_FLAG | 0x80, pc: 9, ..Cpu::default() };
        let wrapped = Operation::Add.apply(&cpu, A, 1).unwrap();
        assert_eq!((wrapped.a, wrapped.s, wrapped.pc), (0, 0x83, 13));
        assert_eq!((cpu.a, cpu.s, cpu.pc), (Word::MAX, 0x81, 9));
        assert_eq!(Jump { target: 44, condition: JumpCondition::Overflow }.execute(&wrapped).unwrap().pc, 44);
        assert_eq!(Jump { target: 44, condition: JumpCondition::Overflow }.execute(&cpu).unwrap().pc, 13);
        let underflow = Operation::Subtract.apply(&wrapped, A, 1).unwrap();
        assert_eq!((underflow.a, underflow.s, underflow.pc), (Word::MAX, 0x83, 17));
        let clear = Operation::Subtract.apply(&underflow, A, 1).unwrap();
        assert_eq!((clear.a, clear.s, clear.pc), (Word::MAX - 1, 0x81, 21));
        assert_ne!(Operation::Compare.apply(&wrapped, A, 1).unwrap().s & OVERFLOW_FLAG, 0);
    }
    #[test]
    fn encoded_program_runs_from_unified_memory() {
        use Register::*;
        let program = [
            EncodedInstruction::Binary { op: Operation::Move, dst: A, src: Operand::Immediate(100) },
            EncodedInstruction::Binary { op: Operation::Move, dst: B, src: Operand::Immediate(41) },
            EncodedInstruction::Binary { op: Operation::Move, dst: C, src: Operand::Immediate(1) },
            EncodedInstruction::Binary { op: Operation::Add, dst: B, src: Operand::Register(C) },
            EncodedInstruction::Store(Store { dst: A, src: B, offset: 0 }),
            EncodedInstruction::Load(Load { dst: C, src: A, offset: 0 }),
        ];
        let mut cpu = Cpu::default();
        for (address, instruction) in program.into_iter().enumerate() {
            cpu.memory.write(address as Word * 4, instruction.encode().unwrap()).unwrap();
        }
        for _ in program {
            let instruction = EncodedInstruction::decode(cpu.memory.read(cpu.pc).unwrap()).unwrap();
            cpu = instruction.execute(&cpu).unwrap();
        }
        assert_eq!((cpu.pc, cpu.a, cpu.b, cpu.c), (24, 100, 42, 42));
        assert_eq!(cpu.memory.read(100), Ok(42));
    }
    #[test]
    fn load_store_share_memory_until_write_and_fail_without_mutating_input() {
        use Register::*;
        let cpu = Cpu { a: 1024, b: 123, ..Cpu::default() };
        let next = Store { dst: A, src: B, offset: 0 }.execute(&cpu).unwrap();
        assert_eq!(cpu.memory.read(1024), Ok(0));
        assert_eq!(next.memory.read(1024), Ok(123));
        assert_eq!(Load { dst: A, src: A, offset: 0 }.execute(&next).unwrap().a, 123);
        let invalid = Cpu { a: MEMORY_BYTES as Word, ..cpu };
        let error = InstructionExecutionError::MemoryAccess(MemoryAccessError { address: MEMORY_BYTES as Word });
        assert_eq!(Store { dst: A, src: B, offset: 0 }.execute(&invalid), Err(error.clone()));
        assert_eq!(Load { dst: B, src: A, offset: 0 }.execute(&invalid), Err(error));
        assert_eq!(invalid.pc, 0);
    }
}
