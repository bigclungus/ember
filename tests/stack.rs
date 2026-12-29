use ember_cpu::*;

fn stack() -> Cpu {
    let mut c = Cpu::default();
    assert!(c.enable_stack());
    c
}

#[test]
fn stack_lifo_aliases_and_snapshots() {
    let c = Cpu { a: 12, b: 34, s: 7, pc: 10, ..stack() };
    let a = Push { reg: Register::A }.execute(&c).unwrap();
    let b = Push { reg: Register::B }.execute(&a).unwrap();
    assert_eq!((c.sp, c.memory.read(STACK_TOP - 4)), (STACK_TOP, Ok(0)));
    assert_eq!((a.sp, a.memory.read(STACK_TOP - 4)), (STACK_TOP - 4, Ok(12)));
    let popped = Pop { reg: Register::S }.execute(&b).unwrap();
    assert_eq!((popped.s, popped.sp, popped.pc), (34, STACK_TOP - 4, 22));
    let popped = Pop { reg: Register::C }.execute(&popped).unwrap();
    assert_eq!((popped.c, popped.sp), (12, STACK_TOP));
    let pushed_sp = Push { reg: Register::SP }.execute(&c).unwrap();
    assert_eq!(pushed_sp.memory.read(STACK_TOP - 4), Ok(STACK_TOP));
    let popped_sp = Pop { reg: Register::SP }.execute(&pushed_sp).unwrap();
    assert_eq!(popped_sp.sp, STACK_TOP);
    let pushed_pc = Push { reg: Register::PC }.execute(&c).unwrap();
    let popped_pc = Pop { reg: Register::PC }.execute(&pushed_pc).unwrap();
    assert_eq!(popped_pc.pc, 14);
    let mut corrupt = pushed_sp.clone();
    corrupt.memory.write(corrupt.sp, 2).unwrap();
    let corrupt = Pop { reg: Register::SP }.execute(&corrupt).unwrap();
    assert_eq!(corrupt.sp, 2);
    assert_eq!(
        Push { reg: Register::A }.execute(&corrupt),
        Err(InstructionExecutionError::InvalidStackPointer(2))
    );
}

#[test]
fn stack_boundaries() {
    let c = Cpu::default();
    assert_eq!(Push { reg: Register::A }.execute(&c), Err(InstructionExecutionError::StackDisabled));
    assert_eq!(Ret.execute(&c), Err(InstructionExecutionError::StackDisabled));
    let mut c = stack();
    assert_eq!(Pop { reg: Register::A }.execute(&c), Err(InstructionExecutionError::StackUnderflow));
    c.sp = 4;
    let c = Push { reg: Register::SP }.execute(&c).unwrap();
    assert_eq!((c.sp, c.memory.read(0)), (0, Ok(4)));
    assert_eq!(Push { reg: Register::A }.execute(&c), Err(InstructionExecutionError::StackOverflow));
    assert_eq!(Call { target: 0 }.execute(&c), Err(InstructionExecutionError::StackOverflow));
    let mut c = Pop { reg: Register::B }.execute(&c).unwrap();
    assert_eq!((c.sp, c.b), (4, 4));
    c.sp = STACK_TOP + 1;
    assert_eq!(Ret.execute(&c), Err(InstructionExecutionError::InvalidStackPointer(STACK_TOP + 1)));
    let mut c = Cpu::default();
    assert!(c.enable_stack());
    let before = c.clone();
    assert!(!c.enable_stack());
    assert_eq!(c, before);
}

#[test]
fn nested_calls_and_invalid_returns_are_atomic() {
    let c = Cpu { pc: 0, s: 0xaa, ..stack() };
    let c = Call { target: 12 }.execute(&c).unwrap();
    assert_eq!((c.pc, c.sp, c.s, c.memory.read(c.sp)), (12, STACK_TOP - 4, 0xaa, Ok(4)));
    let c = Call { target: 20 }.execute(&c).unwrap();
    let c = Ret.execute(&c).unwrap();
    assert_eq!((c.pc, c.sp, c.s), (16, STACK_TOP - 4, 0xaa));
    let mut c = Ret.execute(&c).unwrap();
    assert_eq!((c.pc, c.sp), (4, STACK_TOP));
    c.sp -= 4;
    c.memory.write(c.sp, STACK_TOP).unwrap();
    let before = c.clone();
    assert_eq!(Ret.execute(&c), Err(InstructionExecutionError::InvalidReturnAddress(STACK_TOP)));
    assert_eq!(c, before);
}

#[test]
fn extended_registers_encoding_and_pc_semantics() {
    use Register::*;
    let regs = [A, B, C, S, PC, SP, D, E, F];
    let roundtrip =
        |ins: EncodedInstruction| assert_eq!(EncodedInstruction::decode(ins.encode().unwrap()), Ok(ins));
    for dst in regs {
        for src in regs {
            for op in [
                Operation::Move,
                Operation::Add,
                Operation::Subtract,
                Operation::Compare,
                Operation::And,
                Operation::Or,
                Operation::Xor,
            ] {
                roundtrip(EncodedInstruction::Binary { op, dst, src: Operand::Register(src) });
                roundtrip(EncodedInstruction::Binary { op, dst, src: Operand::Immediate(0xfffff) });
            }
            for offset in [i16::MIN, -1, 0, 1, i16::MAX] {
                roundtrip(EncodedInstruction::Load(Load { dst, src, offset }));
                roundtrip(EncodedInstruction::Store(Store { dst, src, offset }));
            }
        }
    }
    for reg in regs {
        for ins in [
            EncodedInstruction::Binary { op: Operation::Move, dst: reg, src: Operand::Immediate(0xfffff) },
            EncodedInstruction::Push(Push { reg }),
            EncodedInstruction::Pop(Pop { reg }),
        ] {
            assert_eq!(EncodedInstruction::decode(ins.encode().unwrap()), Ok(ins));
        }
    }
    for ins in [EncodedInstruction::Call(Call { target: 32767 }), EncodedInstruction::Ret] {
        assert_eq!(EncodedInstruction::decode(ins.encode().unwrap()), Ok(ins));
    }
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: A, src: Operand::Register(B) }.encode(),
        Ok(3 | (1 << 12))
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: C, src: Operand::Immediate(42) }.encode(),
        Ok(2 | (2 << 8) | (42 << 12))
    );
    let c = Cpu { a: 10, pc: 7, sp: 5, ..Cpu::default() };
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: PC, src: Operand::Immediate(10) }
            .execute(&c)
            .unwrap()
            .pc,
        14
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: PC, src: Operand::Register(SP) }
            .execute(&c)
            .unwrap()
            .pc,
        9
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Add, dst: PC, src: Operand::Register(A) }
            .execute(&c)
            .unwrap()
            .pc,
        21
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: SP, src: Operand::Register(PC) }
            .execute(&c)
            .unwrap()
            .sp,
        7
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: PC, src: Operand::Immediate(Word::MAX - 3) }
            .execute(&c)
            .unwrap()
            .pc,
        0
    );
    for word in [3 | (9 << 8), 3 | (10 << 12), 16 | (1 << 8), 18 | (10 << 8), 21 | (1 << 8)] {
        assert!(EncodedInstruction::decode(word).is_err());
    }
}

#[test]
fn stack_can_cross_the_boot_reservation_and_move_into_heap_ram() {
    let mut c = Cpu::configured(256, 32).unwrap();
    assert!(c.enable_stack());
    assert_eq!(c.sp, 256);
    while c.sp > c.memory.stack_bottom() {
        c = Push { reg: Register::SP }.execute(&c).unwrap();
    }
    assert_eq!(c.sp, 224);
    c.a = 42;
    let mut c = Push { reg: Register::A }.execute(&c).unwrap();
    assert_eq!(c.memory.read(220), Ok(42));
    c.sp = 128;
    let resume = c.pc + 4;
    let c = Call { target: 16 }.execute(&c).unwrap();
    assert_eq!((c.sp, c.memory.read(124)), (124, Ok(resume)));
    let mut c = Ret.execute(&c).unwrap();
    assert_eq!((c.sp, c.pc), (128, resume));
    c.sp = 220;
    let mut c = Pop { reg: Register::B }.execute(&c).unwrap();
    assert_eq!((c.b, c.sp), (42, 224));
    while c.sp < 256 {
        c = Pop { reg: Register::B }.execute(&c).unwrap();
        assert_eq!(c.b, c.sp);
    }
}
