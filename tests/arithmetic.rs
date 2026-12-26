use ember_cpu::*;

fn binary(opcode: u8, dst: Register, src: Register) -> EncodedInstruction {
    EncodedInstruction::decode(opcode as u32 | (dst as u32) << 8 | (src as u32) << 12).unwrap()
}

#[test]
fn new_encodings_roundtrip_all_registers_and_reject_bad_fields() {
    use Register::*;
    for op in 22..=27 {
        for dst in [A, B, C, S, PC, SP, D, E, F] {
            for src in [A, B, C, S, PC, SP, D, E, F, CAUSE] {
                let instruction = binary(op, dst, src);
                let word = instruction.encode().unwrap();
                assert_eq!(EncodedInstruction::decode(word), Ok(instruction));
                assert_eq!(EncodedInstruction::decode(word | (1 << 16)), Err(DecodeError::ReservedBits));
            }
        }
        assert_eq!(EncodedInstruction::decode(op as u32 | 9 << 8), Err(DecodeError::InvalidRegister));
        assert_eq!(EncodedInstruction::decode(op as u32 | 10 << 12), Err(DecodeError::InvalidRegister));
    }
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Add, dst: B, src: Operand::Register(C) }.encode(),
        Ok(4 | 1 << 8 | 2 << 12)
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Move, dst: A, src: Operand::Immediate(0xf_ffff) }.encode(),
        Ok(2 | 0xf_ffff << 12)
    );
}

#[test]
fn multiply_divide_results_faults_and_flags() {
    use Register::*;
    let cpu = Cpu { a: 21, b: 4, s: 0x83, pc: 9, ..Cpu::default() };
    let result = EncodedInstruction::Binary { op: Operation::Multiply, dst: A, src: Operand::Register(B) }
        .execute(&cpu)
        .unwrap();
    assert_eq!((result.a, result.s, result.pc), (84, 0x81, 13));
    let result = EncodedInstruction::Binary { op: Operation::Divide, dst: A, src: Operand::Register(B) }
        .execute(&cpu)
        .unwrap();
    assert_eq!((result.a, result.s, result.pc), (5, 0x81, 13));
    let result = EncodedInstruction::Binary { op: Operation::Multiply, dst: A, src: Operand::Register(A) }
        .execute(&cpu)
        .unwrap();
    assert_eq!(result.a, 441);
    let result = EncodedInstruction::Binary { op: Operation::Divide, dst: A, src: Operand::Register(A) }
        .execute(&cpu)
        .unwrap();
    assert_eq!(result.a, 1);
    let overflow = Cpu { a: u32::MAX, b: 2, s: 0x81, pc: 9, ..Cpu::default() };
    let next = (EncodedInstruction::Binary { op: Operation::Multiply, dst: A, src: Operand::Register(B) })
        .execute(&overflow)
        .unwrap();
    assert_eq!((next.a, next.b, next.s, next.pc), (u32::MAX - 1, 2, 0x83, 13));
    assert_eq!(overflow.s, 0x81);
    let zero = Cpu { b: 0, ..cpu.clone() };
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Divide, dst: A, src: Operand::Register(B) }.execute(&zero),
        Err(InstructionExecutionError::DivisionByZero)
    );
    assert_eq!((zero.a, zero.s, zero.pc), (21, 0x83, 9));
    let s_dst = Cpu { s: 6, a: 2, ..Cpu::default() };
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Divide, dst: S, src: Operand::Register(A) }
            .execute(&s_dst)
            .unwrap()
            .s,
        1
    );
    let s_overflow = Cpu { s: u32::MAX - 2, a: 2, ..Cpu::default() };
    let next = (EncodedInstruction::Binary { op: Operation::Multiply, dst: S, src: Operand::Register(A) })
        .execute(&s_overflow)
        .unwrap();
    assert_eq!(next.s, u32::MAX - 5);
    let pc = Cpu { pc: 10, a: 2, ..Cpu::default() };
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Divide, dst: PC, src: Operand::Register(A) }
            .execute(&pc)
            .unwrap()
            .pc,
        9
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::Multiply, dst: SP, src: Operand::Register(PC) }
            .execute(&Cpu { sp: 3, ..pc })
            .unwrap()
            .sp,
        30
    );
}

#[test]
fn shifts_rotates_cover_edges_and_special_registers() {
    use Register::*;
    for count in [0, 1, 31, 32, 33, u32::MAX] {
        let cpu = Cpu { a: 0x8000_0001, b: count, s: 0x83, pc: 7, ..Cpu::default() };
        for (opcode, expected) in [
            (24, cpu.a.checked_shl(count).unwrap_or(0)),
            (25, cpu.a.checked_shr(count).unwrap_or(0)),
            (26, cpu.a.rotate_left(count)),
            (27, cpu.a.rotate_right(count)),
        ] {
            let next = binary(opcode, A, B).execute(&cpu).unwrap();
            assert_eq!((next.a, next.s, next.pc), (expected, 0x83, 11), "opcode {opcode}, count {count}");
        }
    }
    let cpu = Cpu { a: 1, s: 3, pc: 7, sp: 33, ..Cpu::default() };
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::ShiftLeft, dst: S, src: Operand::Register(A) }
            .execute(&cpu)
            .unwrap()
            .s,
        6
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::RotateLeft, dst: A, src: Operand::Register(SP) }
            .execute(&cpu)
            .unwrap()
            .a,
        2
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::ShiftRight, dst: PC, src: Operand::Register(A) }
            .execute(&cpu)
            .unwrap()
            .pc,
        7
    );
    assert_eq!(
        EncodedInstruction::Binary { op: Operation::ShiftLeft, dst: A, src: Operand::Register(A) }
            .execute(&cpu)
            .unwrap()
            .a,
        2
    );
}
