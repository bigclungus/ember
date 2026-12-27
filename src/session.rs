//! Processor stepping shared by native and WebAssembly debuggers.
use crate::{Cpu, EncodedInstruction, Instruction, InstructionExecutionError, Word};

#[derive(Default)]
pub struct Session {
    pub cpu: Cpu,
    pub length: usize,
    pub writes: Vec<Word>,
    pub retired: bool,
    // Stack position before each committed call or interrupt. Local pushes
    // and the push/ret trampoline for indirect calls leave these intact.
    pub caller_sp: Vec<Word>,
}

impl Session {
    // Run renders every 256 steps. Even an interrupt writes at most two words.
    fn note_write(&mut self, address: Word) {
        if self.writes.len() == 2048 {
            self.writes.clear();
        }
        self.writes.push(address);
    }

    fn note_word(&mut self, address: Word) {
        for lane in 0..4 {
            self.note_write(address + lane);
        }
    }

    pub fn append(&mut self, word: Word) -> bool {
        if self.length >= self.cpu.memory.top() as usize
            || (self.cpu.stack_enabled() && self.length >= self.cpu.memory.stack_bottom() as usize)
        {
            return false;
        }
        self.cpu.memory.write(self.length as Word, word).unwrap();
        self.length += 4;
        true
    }

    // 0 = finished, 1 = executed, 2 = invalid encoding, 3 = memory error, 12 = halted.
    pub fn step(&mut self) -> u32 {
        self.retired = false;
        if self.cpu.halted {
            return 12;
        }
        if self.cpu.pc & 3 != 0 {
            return 13;
        }
        if !self.cpu.parked && self.cpu.pc as usize >= self.length {
            return 0;
        }
        match self.cpu.service_interrupt_in(self.length as Word) {
            Ok(Some(entry)) => {
                self.retired = entry.retired_wfi;
                self.caller_sp.push(self.cpu.sp + 8);
                self.note_word(self.cpu.sp + 4);
                self.note_word(self.cpu.sp);
                return 1;
            }
            Ok(None) => {}
            Err(error) => return error_code(error),
        }
        // Device clocks and IRQ arbitration continue, but no fetch or retirement.
        if self.cpu.parked {
            return 1;
        }
        let candidate = &self.cpu;
        let Ok(word) = candidate.memory.read(candidate.pc) else {
            return 3;
        };
        let Ok(instruction) = EncodedInstruction::decode(word) else {
            return 2;
        };
        match instruction.execute(candidate) {
            Ok(next) => {
                if let Some(address) = instruction.written_address(candidate) {
                    if matches!(
                        instruction,
                        EncodedInstruction::StoreByte(_)
                            | EncodedInstruction::StoreByteDirect { .. }
                    ) {
                        self.note_write(address);
                    } else {
                        self.note_word(address);
                    }
                }
                if matches!(instruction, EncodedInstruction::SoftwareInterrupt(_)) {
                    if next.pc as usize >= self.length {
                        return 14;
                    }
                    self.note_word(next.sp + 4);
                    self.note_word(next.sp);
                }
                if matches!(
                    instruction,
                    EncodedInstruction::Call(_) | EncodedInstruction::SoftwareInterrupt(_)
                ) {
                    self.caller_sp.push(self.cpu.sp);
                }
                while self.caller_sp.last().is_some_and(|&sp| next.sp >= sp) {
                    self.caller_sp.pop();
                }
                self.cpu = next;
                self.retired = true;
                if self.cpu.halted { 12 } else { 1 }
            }
            Err(error) => error_code(error),
        }
    }
}

fn error_code(error: InstructionExecutionError) -> u32 {
    match error {
        InstructionExecutionError::Unaligned(_) => 13,
        InstructionExecutionError::MemoryAccess(_) => 3,
        InstructionExecutionError::StackDisabled => 5,
        InstructionExecutionError::StackOverflow => 6,
        InstructionExecutionError::StackUnderflow => 7,
        InstructionExecutionError::InvalidStackPointer(_) => 8,
        InstructionExecutionError::InvalidReturnAddress(_) => 9,
        InstructionExecutionError::DivisionByZero => 10,
        InstructionExecutionError::NotInInterrupt => 11,
        InstructionExecutionError::InvalidVector(_) => 14,
        InstructionExecutionError::NestedInterrupt => 15,
        InstructionExecutionError::ReadOnlyRegister => 2,
    }
}
