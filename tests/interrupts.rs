use ember_cpu::{Cpu, Device, EncodedInstruction as I, Instruction, InstructionExecutionError as E, INTERRUPT_FLAG, STACK_BOTTOM, STACK_TOP};

fn cpu() -> Cpu {
    let mut c = Cpu::default();
    assert!(c.enable_stack());
    assert!(c.memory.map_device(100, Device::Switch(false)));
    assert!(c.memory.map_device(200, Device::TextIn));
    assert!(c.memory.set_interrupt_handler(100, 12));
    assert!(c.memory.set_interrupt_handler(200, 20));
    c.pc = 0; c.s = 0x81;
    c
}

#[test]
fn interrupt_priority_saves_restores_and_blocks_nested_entry() {
    let mut c = cpu();
    assert!(c.memory.set_switch(100, true));
    assert!(c.memory.submit_text(200, b"A"));
    assert!(!c.service_interrupt().unwrap());
    c = I::EnableInterrupts.execute(&c).unwrap();
    assert_eq!((c.pc, c.s), (4, 0x81 | INTERRUPT_FLAG));
    assert!(c.service_interrupt().unwrap());
    assert_eq!(c.cause, 0x300);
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
    assert_eq!(c.memory.read_byte_consuming(200), Ok(65));
    c = I::InterruptReturn.execute(&c).unwrap();
    assert!(!c.service_interrupt().unwrap());
    c = I::DisableInterrupts.execute(&c).unwrap();
    assert_eq!(c.s & INTERRUPT_FLAG, 0);
}

#[test]
fn switch_coalesces_and_failed_entry_or_return_is_atomic() {
    let mut c = cpu(); c.s |= INTERRUPT_FLAG;
    assert!(c.memory.set_switch(100, true));
    assert!(c.memory.set_switch(100, false));
    c.sp = STACK_BOTTOM + 4;
    let before = c.clone();
    assert_eq!(c.service_interrupt(), Err(E::StackOverflow));
    assert_eq!(c, before);
    c.sp = STACK_TOP;
    assert!(c.service_interrupt().unwrap());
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
fn encodings_and_invalid_device_handlers() {
    for instruction in [I::EnableInterrupts, I::DisableInterrupts, I::InterruptReturn] {
        let word = instruction.encode().unwrap();
        assert_eq!(I::decode(word), Ok(instruction));
        assert!(I::decode(word | 0x100).is_err());
    }
    let mut c = Cpu::default();
    assert!(c.memory.map_device(10, Device::Switch(false)));
    assert!(!c.memory.set_interrupt_handler(10, 1));
    assert!(c.enable_stack());
    assert!(!c.memory.set_interrupt_handler(10, STACK_TOP));
    assert!(!c.memory.set_interrupt_handler(11, 1));
}

#[test]
fn software_interrupts_are_synchronous_and_atomic() {
    let mut c = cpu();
    c.pc = 2048;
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
    c.sp = STACK_BOTTOM + 4;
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
