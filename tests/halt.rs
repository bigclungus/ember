use ember_cpu::{Board, Cpu, DecodeError, EncodedInstruction, Instruction, INTERRUPT_FLAG};

#[test]
fn halt_is_terminal_and_interrupts_cannot_wake_it() {
    let mut cpu = Cpu { a: 42, pc: 7, s: INTERRUPT_FLAG, ..Cpu::default() };
    assert!(cpu.enable_stack());
    cpu.memory.board = Board::new(0xe0000, ember_cpu::STACK_BOTTOM, 50000, 0);
    cpu.memory.write(4, 12).unwrap();
    let halted = EncodedInstruction::Halt.execute(&cpu).unwrap();
    assert!(halted.halted);
    assert_eq!((halted.a, halted.pc, halted.s, halted.sp), (42, 7, INTERRUPT_FLAG, cpu.sp));
    let mut pending = halted.clone();
    pending.memory.board.as_mut().unwrap().external_irq = Some(0);
    let before = pending.clone();
    assert_eq!(pending.service_interrupt(), Ok(false));
    assert_eq!(pending, before);
    assert_eq!(EncodedInstruction::Nop.execute(&pending).unwrap(), before);
    assert!(!Cpu::default().halted);
}

#[test]
fn halt_has_a_canonical_encoding() {
    assert_eq!(EncodedInstruction::Halt.encode(), Ok(31));
    assert_eq!(EncodedInstruction::decode(31), Ok(EncodedInstruction::Halt));
    assert_eq!(EncodedInstruction::decode(31 | (1 << 8)), Err(DecodeError::ReservedBits));
}
