//! WebAssembly execution session around the EmberCPU library.
mod toolchain;
use std::cell::RefCell;
use ember_cpu::{encode_instruction, Cpu, Device, EncodedInstruction, Instruction, InstructionExecutionError, Word};
#[cfg(test)] use ember_cpu::MEMORY_BYTES;

#[derive(Default)]
struct Session {
    cpu: Cpu,
    length: usize,
    input_staging: Option<u8>,
    writes: Vec<Word>,
    retired: bool,
    // Stack position before each committed call or interrupt. Local pushes
    // and the push/ret trampoline for indirect calls leave these intact.
    caller_sp: Vec<Word>,
}

impl Session {
    // Run renders every 256 steps. Even an interrupt writes at most two words.
    fn note_write(&mut self, address: Word) {
        if self.writes.len() == 2048 { self.writes.clear(); }
        self.writes.push(address);
    }

    fn note_word(&mut self, address: Word) {
        for lane in 0..4 { self.note_write(address + lane); }
    }

    fn append(&mut self, word: Word) -> bool {
        if self.length >= self.cpu.memory.top() as usize || (self.cpu.stack_enabled() && self.length >= self.cpu.memory.stack_bottom() as usize) { return false; }
        self.cpu.memory.write(self.length as Word, word).unwrap();
        self.length += 4;
        true
    }

    // 0 = finished, 1 = executed, 2 = invalid encoding, 3 = memory error, 12 = halted.
    fn step(&mut self) -> u32 {
        self.retired = false;
        if self.cpu.halted { return 12; }
        if self.cpu.pc & 3 != 0 { return 13; }
        if self.cpu.pc as usize >= self.length { return 0; }
        let can_interrupt = !self.cpu.in_interrupt() && self.cpu.s & ember_cpu::INTERRUPT_FLAG != 0;
        if let Some(board)=&mut self.cpu.memory.board {
            board.tick();
            if can_interrupt {
                if let Some(n)=board.pending() {
                    if self.cpu.memory.read(4+4*n as u32).map_or(true,|addr|addr as usize>=self.length){return 14;}
                }
            }
        }
        match self.cpu.service_interrupt() {
            Ok(true) => {
                self.caller_sp.push(self.cpu.sp + 8);
                self.note_word(self.cpu.sp + 4);
                self.note_word(self.cpu.sp);
                return 1;
            }
            Ok(false) => {},
            Err(error) => return error_code(error),
        }
        let candidate = &self.cpu;
        let Ok(word) = candidate.memory.read(candidate.pc) else { return 3; };
        let Ok(instruction) = EncodedInstruction::decode(word) else { return 2; };
        match instruction.execute(candidate) {
            Ok(next) => {
                if let Some(address) = instruction.written_address(candidate) {
                    if matches!(instruction, EncodedInstruction::StoreByte(_) | EncodedInstruction::StoreByteDirect { .. }) {
                        self.note_write(address);
                    } else {
                        self.note_word(address);
                    }
                }
                if matches!(instruction, EncodedInstruction::SoftwareInterrupt(_)) {
                    if next.pc as usize >= self.length { return 14; }
                    self.note_word(next.sp + 4);
                    self.note_word(next.sp);
                }
                if matches!(instruction, EncodedInstruction::Call(_) | EncodedInstruction::SoftwareInterrupt(_)) {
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

thread_local! { static SESSION: RefCell<Session> = RefCell::new(Session::default()); }

// SAFETY: These export names are unique within this WebAssembly module.
#[unsafe(no_mangle)]
pub extern "C" fn encode(op: u32, dst: u32, operand: u32, offset: i32) -> Word { encode_instruction(op, dst, operand, offset) }
// The inspector uses the same strict decoder as execution before displaying operands.
#[unsafe(no_mangle)]
pub extern "C" fn valid_instruction(word: Word) -> u32 { u32::from(EncodedInstruction::decode(word).is_ok()) }
#[unsafe(no_mangle)]
pub extern "C" fn reset() { SESSION.with(|s| *s.borrow_mut() = Session::default()); }
#[unsafe(no_mangle)]
pub extern "C" fn configure(memory: Word, stack: Word) -> u32 {
    let Some(cpu) = Cpu::configured(memory, stack) else {return 0};
    SESSION.with(|s| *s.borrow_mut() = Session { cpu, ..Default::default() });
    1
}
#[unsafe(no_mangle)]
pub extern "C" fn enable_stack() -> u32 {
    SESSION.with(|s| { let mut session = s.borrow_mut(); if session.length > session.cpu.memory.stack_bottom() as usize { return 0; } u32::from(session.cpu.enable_stack()) })
}
#[unsafe(no_mangle)]
pub extern "C" fn append(word: Word) -> u32 { SESSION.with(|s| u32::from(s.borrow_mut().append(word))) }
#[unsafe(no_mangle)]
pub extern "C" fn step() -> u32 { SESSION.with(|s| s.borrow_mut().step()) }
#[unsafe(no_mangle)]
pub extern "C" fn retired() -> u32 { SESSION.with_borrow(|s| s.retired as u32) }
#[unsafe(no_mangle)]
pub extern "C" fn board_lines(irq: Word, waiting: Word) {
    SESSION.with_borrow_mut(|s| if let Some(b) = s.cpu.memory.board.as_mut() {
        b.external_irq = irq.try_into().ok();
        b.waiting = waiting != 0;
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn board_share(start: Word, len: Word) -> u32 {
    SESSION.with_borrow_mut(|s| s.cpu.memory.board.as_mut().is_some_and(|b| b.share(start, len)) as u32)
}
#[unsafe(no_mangle)]
pub extern "C" fn dma_write(address: Word, value: Word) -> u32 {
    SESSION.with_borrow_mut(|s| {
        if s.cpu.memory.board.as_ref().is_none_or(|b| b.contains(address))
            || s.cpu.memory.write_ram(address, value).is_err() { return 0; }
        // The debugger receives the entire DMA bank in its frame snapshot.
        1
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn call_depth() -> u32 { SESSION.with(|s| s.borrow().caller_sp.len() as u32) }
#[unsafe(no_mangle)]
pub extern "C" fn register_cause() -> Word { SESSION.with(|s| s.borrow().cpu.cause) }
#[unsafe(no_mangle)]
pub extern "C" fn register_s() -> Word { SESSION.with(|s| s.borrow().cpu.s) }
#[unsafe(no_mangle)]
pub extern "C" fn register_a() -> Word { SESSION.with(|s| s.borrow().cpu.a) }
#[unsafe(no_mangle)]
pub extern "C" fn register_b() -> Word { SESSION.with(|s| s.borrow().cpu.b) }
#[unsafe(no_mangle)]
pub extern "C" fn register_c() -> Word { SESSION.with(|s| s.borrow().cpu.c) }
#[unsafe(no_mangle)]
pub extern "C" fn register_d() -> Word { SESSION.with(|s| s.borrow().cpu.d) }
#[unsafe(no_mangle)]
pub extern "C" fn register_e() -> Word { SESSION.with(|s| s.borrow().cpu.e) }
#[unsafe(no_mangle)]
pub extern "C" fn register_f() -> Word { SESSION.with(|s| s.borrow().cpu.f) }
#[unsafe(no_mangle)]
pub extern "C" fn pc() -> Word { SESSION.with(|s| s.borrow().cpu.pc) }
#[unsafe(no_mangle)]
pub extern "C" fn register_sp() -> Word { SESSION.with(|s| s.borrow().cpu.sp) }
// Drain committed writes between debugger refreshes. Zero is a valid address.
#[unsafe(no_mangle)]
pub extern "C" fn take_write() -> i32 {
    SESSION.with(|s| s.borrow_mut().writes.pop().map_or(-1, |addr| addr as i32))
}
// The UI validates addresses before calling this; invalid addresses read as zero.
#[unsafe(no_mangle)]
pub extern "C" fn memory_read(address: Word) -> Word { SESSION.with(|s| s.borrow().cpu.memory.inspect(address).unwrap_or(0)) }
#[unsafe(no_mangle)]
pub extern "C" fn memory_byte(address: Word) -> Word {
    SESSION.with_borrow(|s|{
        let mem=&s.cpu.memory;
        if mem.board.as_ref().is_some_and(|b|b.contains(address)){
            return mem.inspect(address & !3).unwrap_or(0)>>((address&3)*8)&255
        }
        mem.read_byte(address).unwrap_or(0)
    })
}
// Devices are added only after the complete program (including gaps) has been loaded.
#[unsafe(no_mangle)]
pub extern "C" fn board_init(start:u32,hz:u32,epoch:u32)->u32{
    SESSION.with_borrow_mut(|s|{
        if (start as usize)<s.length {return 0}
        let end=if s.cpu.stack_enabled(){s.cpu.memory.stack_bottom()}else{s.cpu.memory.top()};
        let Some(b)=ember_cpu::Board::new(start,end,hz,epoch as u64) else{return 0};
        s.cpu.memory.board=Some(b);
        1
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn board_attach(kind:u32,base:u32,irq:u32,x:u32,y:u32)->u32{
    SESSION.with_borrow_mut(|s|u32::from(s.cpu.memory.board.as_mut().is_some_and(|b|b.attach(kind,base,irq,x,y))))
}
#[unsafe(no_mangle)]
pub extern "C" fn board_input(base:u32,value:u32){
    SESSION.with_borrow_mut(|s|if let Some(b)=s.cpu.memory.board.as_mut(){b.input(base,value);})
}
#[unsafe(no_mangle)]
pub extern "C" fn board_clock(seconds:u32){
    SESSION.with_borrow_mut(|s|if let Some(b)=s.cpu.memory.board.as_mut(){b.wall_clock(seconds as u64)})
}
#[unsafe(no_mangle)]
pub extern "C" fn device_add(address: Word, kind: u32) -> u32 {
    let device = match kind { 1 => Device::Lamp(false), 2 => Device::Switch(false), 3 => Device::TextOut, 4 => Device::TextIn, _ => return 0 };
    SESSION.with(|s| u32::from(s.borrow_mut().cpu.memory.map_device(address, device)))
}
#[unsafe(no_mangle)]
pub extern "C" fn device_handler(address: Word, handler: Word) -> u32 {
    SESSION.with(|s| u32::from(s.borrow_mut().cpu.memory.set_interrupt_handler(address, handler)))
}
#[unsafe(no_mangle)]
pub extern "C" fn device_set_switch(address: Word, value: u32) -> u32 {
    SESSION.with(|s| u32::from(s.borrow_mut().cpu.memory.set_switch(address, value != 0)))
}
// 0/1 = state, 2 = not a device.
#[unsafe(no_mangle)]
pub extern "C" fn device_state(address: Word) -> u32 {
    SESSION.with(|s| match s.borrow().cpu.memory.device(address) {
        Some(Device::Lamp(value) | Device::Switch(value)) => u32::from(value),
        _ => 2,
    })
}

// Stage exactly one character for the device submission.
#[unsafe(no_mangle)]
pub extern "C" fn text_stage_clear() { SESSION.with(|s| s.borrow_mut().input_staging = None); }
#[unsafe(no_mangle)]
pub extern "C" fn text_stage_push(byte: u32) -> u32 {
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        if !(1..=127).contains(&byte) || s.input_staging.is_some() { return 0; }
        s.input_staging = Some(byte as u8);
        1
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn text_submit(address: Word) -> u32 {
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        let character = s.input_staging.take();
        u32::from(character.is_some_and(|c| s.cpu.memory.submit_text(address, &[c])))
    })
}
#[unsafe(no_mangle)]
pub extern "C" fn text_length(address: Word) -> u32 {
    SESSION.with(|s| u32::from(s.borrow().cpu.memory.text_cell(address).is_some()))
}
#[unsafe(no_mangle)]
pub extern "C" fn text_byte(address: Word, index: u32) -> u32 {
    SESSION.with(|s| if index == 0 { s.borrow().cpu.memory.text_cell(address).unwrap_or(0) as u32 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stepping_tracks_interrupts_and_returns_without_counting_saved_registers() {
        let mut s = Session::default();
        assert!(s.cpu.enable_stack());
        assert!(s.cpu.memory.map_device(100, Device::Switch(false)));
        assert!(s.cpu.memory.set_interrupt_handler(100, 8));
        let program = ember_asm::assemble("enableint\nhalt\ncall handler\niret\nhandler: push a\npop a\nret").unwrap();
        for word in program.words { assert!(s.append(word)); }
        assert_eq!(s.step(), 1);
        assert!(s.cpu.memory.set_switch(100, true));
        for depth in [1, 2, 2, 2, 1, 0] {
            assert_eq!(s.step(), 1);
            assert_eq!(s.caller_sp.len(), depth);
        }
        assert_eq!(s.step(), 12);
    }
    #[test]
    fn debugger_records_interrupt_frame_but_skips_faulted_stores() {
        let mut s = Session::default();
        assert!(s.cpu.enable_stack());
        assert!(s.cpu.memory.map_device(100, Device::Switch(false)));
        assert!(s.cpu.memory.set_interrupt_handler(100, 4));
        assert!(s.append(28)); // enableint
        assert!(s.append(encode_instruction(37, 0, 100, 0))); // mov [100], a
        assert_eq!(s.step(), 1);
        assert!(s.writes.is_empty());
        assert!(s.cpu.memory.set_switch(100, true));
        assert_eq!(s.step(), 1);
        assert_eq!(s.writes, [1048572, 1048573, 1048574, 1048575, 1048568, 1048569, 1048570, 1048571]);
        assert_eq!(s.step(), 3);
        assert_eq!(s.writes, [1048572, 1048573, 1048574, 1048575, 1048568, 1048569, 1048570, 1048571]);
    }
    #[test]
    fn devices_route_reads_writes_faults_and_reset() {
        let mut s = Session::default();
        // mov a, 100; mov b, 7; mov byte [a], b; mov a, 101; mov c, byte [a]
        for (op, dst, arg) in [(2,0,100), (2,1,7), (39,0,1), (2,0,101), (38,2,0)] {
            assert!(s.append(encode_instruction(op, dst, arg, 0)));
        }
        assert!(s.cpu.memory.map_device(100, Device::Lamp(false)));
        assert!(s.cpu.memory.map_device(101, Device::Switch(false)));
        assert!(!s.cpu.memory.map_device(100, Device::Switch(false)));
        assert!(!s.cpu.memory.map_device(MEMORY_BYTES as u32, Device::Lamp(false)));
        assert!(s.cpu.memory.set_switch(101, true));
        for _ in 0..5 { assert_eq!(s.step(), 1); }
        assert_eq!(s.cpu.memory.device(100), Some(Device::Lamp(true)));
        assert_eq!((s.cpu.c, s.cpu.pc), (1, 20));
        assert_eq!(s.cpu.memory.read(100), Err(ember_cpu::MemoryAccessError { address: 100 }));
        assert!(s.cpu.memory.write_byte(100, 0).is_ok());
        assert_eq!(s.cpu.memory.device(100), Some(Device::Lamp(false)));
        s.cpu.pc = 16;
        s.cpu.a = 100;
        let before = s.cpu.clone();
        assert_eq!(s.step(), 3);
        assert_eq!(s.cpu, before);
        s.cpu.pc = 8;
        s.cpu.a = 101;
        let before = s.cpu.clone();
        assert_eq!(s.step(), 3);
        assert_eq!(s.cpu, before);
        assert!(!s.cpu.memory.set_switch(100, true));
        s = Session::default();
        assert!(s.cpu.memory.map_device(100, Device::Lamp(false)));
        assert!(s.cpu.memory.map_device(101, Device::Switch(false)));
        assert_eq!(s.cpu.memory.device(100), Some(Device::Lamp(false)));
        assert_eq!(s.cpu.memory.device(101), Some(Device::Switch(false)));
    }

    #[test]
    fn instruction_fetch_obeys_device_read_rules() {
        let mut s = Session::default();
        assert!(s.append(encode_instruction(9, 0, 4, 0)));
        assert!(s.append(0)); // A loader-created gap inside the loaded image.
        assert!(s.append(encode_instruction(1, 0, 0, 0)));
        assert!(s.cpu.memory.map_device(5, Device::Lamp(false)));
        assert_eq!(s.step(), 1);
        assert_eq!(s.cpu.pc, 4);
        let before = s.cpu.clone();
        assert_eq!(s.step(), 3);
        assert_eq!(s.cpu, before);
    }

    #[test]
    fn wrapping_arithmetic_continues_and_can_branch_on_overflow() {
        let mut s = Session::default();
        for (op, dst, arg) in [(2,0,0), (2,1,1), (5,0,1), (15,0,20), (2,2,99), (2,2,42)] {
            assert!(s.append(encode_instruction(op, dst, arg, 0)));
        }
        assert_eq!(s.step(), 1);
        assert_eq!(s.step(), 1);
        assert_eq!(s.step(), 1);
        assert_eq!((s.cpu.a, s.cpu.s, s.cpu.pc), (Word::MAX, 2, 12));
        assert_eq!(s.step(), 1);
        assert_eq!(s.cpu.pc, 20);
        assert_eq!(s.step(), 1);
        assert_eq!(s.cpu.c, 42);
    }
    #[test]
    fn all_instructions_execute_from_unified_memory() {
        let mut s = Session::default();
        for (op, dst, arg) in [(2,0,100), (2,1,41), (2,2,1), (4,1,2), (7,0,1), (6,2,0), (3,0,2), (5,0,1), (1,0,0)] {
            let word = encode_instruction(op, dst, arg, 0);
            assert_ne!(word, 0);
            assert!(s.append(word));
        }
        for _ in 0..9 { assert_eq!(s.step(), 1); }
        assert_eq!((s.cpu.a, s.cpu.b, s.cpu.c, s.cpu.pc), (0, 42, 42, 36));
        assert_eq!(s.cpu.memory.read(100), Ok(42));
        assert_eq!(s.step(), 0);
    }
    #[test]
    fn rejects_invalid_encodings_and_operands_and_propagates_memory_errors() {
        assert_eq!(encode_instruction(0, 0, 0, 0), 0);
        assert_eq!(encode_instruction(2, 0, 0x40_0000, 0), 0);
        assert_eq!(encode_instruction(3, 9, 0, 0), 0);
        assert_eq!(encode_instruction(3, 0, 9, 0), 3 | (9 << 12));
        assert_eq!(encode_instruction(3, 0, 10, 0), 0);
        assert_eq!(encode_instruction(9, 0, MEMORY_BYTES as u32, 0), 0);
        let mut s = Session::default();
        assert!(s.append(0));
        assert_eq!(s.step(), 2);
        s.cpu.memory.write(0, encode_instruction(6, 0, 1, 0)).unwrap();
        s.cpu.b = MEMORY_BYTES as Word;
        assert_eq!(s.step(), 3);
        assert_eq!(s.cpu.pc, 0);
    }
    #[test]
    fn bitwise_instructions_encode_and_execute() {
        let mut s = Session::default();
        for (op, dst, arg) in [(2,0,10), (2,1,12), (12,0,1), (13,0,1), (14,0,1)] {
            let word = encode_instruction(op, dst, arg, 0);
            assert_ne!(word, 0);
            assert_eq!(valid_instruction(word), 1);
            assert!(s.append(word));
        }
        for _ in 0..5 { assert_eq!(s.step(), 1); }
        assert_eq!((s.cpu.a, s.cpu.b, s.cpu.pc), (0, 12, 20));
    }
    #[test]
    fn inspector_uses_execution_decoder() {
        for (op, dst, arg) in [(1,0,0), (2,2,0xfffff), (3,0,1), (4,1,2), (5,2,0), (6,0,2), (7,1,0), (8,3,0), (9,0,32767), (10,0,3), (11,0,0)] {
            assert_eq!(valid_instruction(encode_instruction(op, dst, arg, 0)), 1);
        }
        for word in [0, 0x101, 3 | (1 << 16), 9 | (1048576 << 8)] {
            assert_eq!(valid_instruction(word), 0);
        }
    }
    #[test]
    fn branch_program_uses_status_register() {
        let mut s = Session::default();
        for (op, dst, arg) in [(2,0,7), (2,1,7), (8,0,1), (10,0,20), (2,2,99), (11,0,28), (9,0,32), (2,2,88), (3,2,3)] {
            assert!(s.append(encode_instruction(op, dst, arg, 0)));
        }
        for _ in 0..7 { assert_eq!(s.step(), 1); }
        assert_eq!((s.cpu.s, s.cpu.c, s.cpu.pc), (1, 1, 36));
    }
    #[test]
    fn modified_instructions_are_decoded_at_execution_time_and_capacity_is_bounded() {
        let mut s = Session::default();
        assert!(s.append(encode_instruction(1, 0, 0, 0)));
        s.cpu.memory.write(0, encode_instruction(2, 1, 123, 0)).unwrap();
        assert_eq!(s.step(), 1);
        assert_eq!(s.cpu.b, 123);
        while s.length < MEMORY_BYTES { assert!(s.append(1)); }
        assert!(!s.append(1));
    }
}
