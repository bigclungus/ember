use ember_cpu::{Board, Cpu, EncodedInstruction as I, Instruction, InstructionExecutionError as E, INTERRUPT_FLAG, STACK_BOTTOM, STACK_TOP};

fn cpu() -> Cpu {
    let mut c = Cpu::default();
    assert!(c.enable_stack());
    let mut board = Board::new(0xe0000, STACK_BOTTOM, 50000, 0).unwrap();
    assert!(board.attach(1, 0xe0000, 1, 32, 0));
    board.write(0xe0008, 1).unwrap();
    c.memory.board = Some(board);
    c.memory.write(8, 20).unwrap();
    c.memory.write(4, 12).unwrap();
    c.pc = 0; c.s = 0x81;
    c
}

#[test]
fn interrupt_priority_saves_restores_and_blocks_nested_entry() {
    let mut c = cpu();
    let board = c.memory.board.as_mut().unwrap();
    board.external_irq = Some(0);
    assert!(board.input(0xe0000, 4));
    assert!(!c.service_interrupt().unwrap());
    c = I::EnableInterrupts.execute(&c).unwrap();
    assert_eq!((c.pc, c.s), (4, 0x81 | INTERRUPT_FLAG));
    assert!(c.service_interrupt().unwrap());
    assert_eq!(c.cause, 0x100);
    c.memory.board.as_mut().unwrap().external_irq = None;
    assert_eq!((c.pc, c.sp, c.s), (12, STACK_TOP - 8, 0x81));
    assert_eq!(c.memory.read(STACK_TOP - 4), Ok(4));
    assert_eq!(c.memory.read(STACK_TOP - 8), Ok(0x81 | INTERRUPT_FLAG));
    c = I::EnableInterrupts.execute(&c).unwrap();
    assert!(!c.service_interrupt().unwrap());
    c = I::InterruptReturn.execute(&c).unwrap();
    assert_eq!(c.cause, 0);
    assert_eq!((c.pc, c.sp, c.s), (4, STACK_TOP, 0x81 | INTERRUPT_FLAG));
    assert!(c.service_interrupt().unwrap());
    assert_eq!(c.pc, 20);
    c = I::InterruptReturn.execute(&c).unwrap();
    assert!(c.service_interrupt().unwrap(), "unread input remains pending");
    assert_eq!(c.cause, 0x101);
    assert_eq!(c.memory.load(0xe0000), Ok(4));
    c = I::InterruptReturn.execute(&c).unwrap();
    assert!(!c.service_interrupt().unwrap());
    c = I::DisableInterrupts.execute(&c).unwrap();
    assert_eq!(c.s & INTERRUPT_FLAG, 0);
}

#[test]
fn failed_entry_or_return_is_atomic() {
    let mut c = cpu(); c.s |= INTERRUPT_FLAG;
    c.memory.board.as_mut().unwrap().external_irq = Some(0);
    c.sp = 4;
    let before = c.clone();
    assert_eq!(c.service_interrupt(), Err(E::StackOverflow));
    assert_eq!(c, before);
    c.sp = STACK_TOP;
    assert!(c.service_interrupt().unwrap());
    c.memory.board.as_mut().unwrap().external_irq = None;
    let mut broken = c.clone();
    broken.memory.write(STACK_TOP - 4, STACK_TOP).unwrap();
    let before = broken.clone();
    assert_eq!(I::InterruptReturn.execute(&broken), Err(E::InvalidReturnAddress(STACK_TOP)));
    assert_eq!(broken, before);
    c = I::InterruptReturn.execute(&c).unwrap();
    assert!(!c.service_interrupt().unwrap());
    let before = c.clone();
    assert_eq!(I::InterruptReturn.execute(&c), Err(E::NotInInterrupt));
    assert_eq!(c, before);
}

#[test]
fn interrupt_encodings_and_unset_vectors() {
    for instruction in [I::EnableInterrupts, I::DisableInterrupts, I::InterruptReturn] {
        let word = instruction.encode().unwrap();
        assert_eq!(I::decode(word), Ok(instruction));
        assert!(I::decode(word | 0x100).is_err());
    }
    let mut c = cpu();
    c.s |= INTERRUPT_FLAG;
    c.memory.board.as_mut().unwrap().external_irq = Some(255);
    assert_eq!(c.service_interrupt(), Err(E::InvalidVector(255)));
    assert_eq!(c.cause, 0);
}

#[test]
fn software_interrupts_are_synchronous_and_atomic() {
    let mut c = cpu();
    c.pc = 2048;
    c.memory.write(4, 0).unwrap();
    c.memory.write(4 + 255 * 4, 1028).unwrap();
    let trap = I::SoftwareInterrupt(255);
    assert_eq!(I::decode(trap.encode().unwrap()), Ok(trap));
    assert!(I::decode(42 | (1 << 16)).is_err());
    let mut handler = trap.execute(&c).unwrap();
    assert_eq!((handler.pc, handler.s, handler.sp), (1028, 0x81, STACK_TOP - 8));
    assert_eq!(trap.execute(&handler), Err(E::NestedInterrupt));
    assert_eq!(handler.cause, 0x2ff);
    handler.s = 0;
    handler.a = 42;
    let next = I::InterruptReturn.execute(&handler).unwrap();
    assert_eq!(next.cause, 0);
    assert_eq!((next.pc, next.s, next.sp, next.a), (2052, 0x81, STACK_TOP, 42));
    c.sp = 4;
    assert_eq!(trap.execute(&c), Err(E::StackOverflow));
    assert_eq!(I::SoftwareInterrupt(0).execute(&c), Err(E::InvalidVector(0)));
    let mut bare = Cpu::default();
    bare.memory.write(4, 12).unwrap();
    assert_eq!(I::SoftwareInterrupt(0).execute(&bare), Err(E::StackDisabled));
}

#[test]
fn cause_is_read_only_even_for_hand_built_instructions() {
    use ember_cpu::{EncodeError, Load, Operand, Operation, Pop, Register::{A, CAUSE}};
    let mut c = cpu();
    c.memory.write(4, 24).unwrap();
    let h = I::SoftwareInterrupt(0).execute(&c).unwrap();
    assert_eq!(h.cause, 0x200);
    let load = Load { dst: CAUSE, src: A, offset: 0 };
    let pop = Pop { reg: CAUSE };
    for i in [
        I::Binary { op: Operation::Move, dst: CAUSE, src: Operand::Register(A) },
        I::Binary { op: Operation::Add, dst: CAUSE, src: Operand::Immediate(1) },
        I::Load(load), I::LoadByte(load), I::Pop(pop),
        I::LoadDirect { dst: CAUSE, address: 0 },
        I::LoadByteDirect { dst: CAUSE, address: 0 },
    ] {
        assert_eq!(i.encode(), Err(EncodeError::ReadOnlyRegister));
        assert_eq!(i.execute(&h), Err(E::ReadOnlyRegister));
    }
    assert_eq!(pop.execute(&h), Err(E::ReadOnlyRegister));
    assert_eq!(load.execute(&h), Err(E::ReadOnlyRegister));
    for op in [2, 3, 4, 6, 19, 36, 38, 40, 132] {
        assert!(I::decode(op | (9 << 8)).is_err());
    }
}

#[test]
fn wfi_parks_once_and_only_successful_entry_wakes_it() {
    let mut c = cpu();
    c.s |= INTERRUPT_FLAG;
    c.pc = 128;
    c.memory.write(132, I::WaitForInterrupt.encode().unwrap()).unwrap();
    let mut waiting = I::WaitForInterrupt.execute(&c).unwrap();
    assert!(waiting.parked);
    assert_eq!(waiting.pc, 132);
    assert_eq!(I::Halt.execute(&waiting).unwrap(), waiting);
    assert!(!waiting.service_interrupt().unwrap());
    waiting.memory.board.as_mut().unwrap().external_irq = Some(255);
    let before = waiting.clone();
    assert_eq!(waiting.service_interrupt(), Err(E::InvalidVector(255)));
    assert_eq!(waiting, before);
    waiting.memory.board.as_mut().unwrap().external_irq = Some(0);
    assert!(waiting.service_interrupt().unwrap());
    assert!(!waiting.parked);
    assert_eq!((waiting.pc, waiting.cause), (12, 0x100));
    waiting.memory.board.as_mut().unwrap().external_irq = None;
    let resumed = I::InterruptReturn.execute(&waiting).unwrap();
    assert_eq!((resumed.pc, resumed.sp, resumed.s), (132, c.sp, c.s));
    assert!(I::WaitForInterrupt.execute(&resumed).unwrap().parked);
}

#[test]
fn wfi_cannot_block_a_masked_or_nested_context() {
    let mut c = cpu();
    assert_eq!(I::WaitForInterrupt.execute(&c), I::Nop.execute(&c));
    c.s |= INTERRUPT_FLAG;
    c.memory.board.as_mut().unwrap().external_irq = Some(0);
    assert!(c.service_interrupt().unwrap());
    c.memory.board.as_mut().unwrap().external_irq = None;
    c = I::EnableInterrupts.execute(&c).unwrap();
    assert_eq!(I::WaitForInterrupt.execute(&c), I::Nop.execute(&c));
}

#[test]
fn irq_can_enter_on_one_heap_stack_and_resume_another() {
    let mut c = cpu();
    c.sp = 512;
    c.pc = 40;
    c.s |= INTERRUPT_FLAG;
    c.memory.board.as_mut().unwrap().external_irq = Some(0);
    assert!(c.service_interrupt().unwrap());
    assert_eq!((c.sp, c.memory.read(504), c.memory.read(508)), (504, Ok(0x81 | INTERRUPT_FLAG), Ok(40)));
    c.sp = 760;
    c.memory.write(760, 0).unwrap();
    c.memory.write(764, 64).unwrap();
    let next = I::InterruptReturn.execute(&c).unwrap();
    assert_eq!((next.sp, next.s, next.pc, next.cause), (768, 0, 64, 0));
}

#[test]
fn stack_writes_cannot_target_device_registers() {
    let mut c = cpu();
    c.sp = 0xe000c;
    assert!(matches!(I::SoftwareInterrupt(0).execute(&c), Err(E::MemoryAccess(_))));
    assert!(matches!(ember_cpu::Push {reg: ember_cpu::Register::A}.execute(&c), Err(E::MemoryAccess(_))));
}
