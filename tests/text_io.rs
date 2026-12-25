use ember_cpu::{Cpu, Device, Instruction, Load, Memory, Register, Store};

#[test]
fn single_character_input_keeps_latest_and_consumes_atomically() {
    let mut m = Memory::default();
    assert!(m.map_device(100, Device::TextIn));
    for bad in [&b""[..], &b"ab"[..], &b"\0"[..], &b"\x80"[..]] { assert!(!m.submit_text(100, bad)); }
    assert!(m.submit_text(100, b"a"));
    assert!(m.submit_text(100, b"b"));
    assert_eq!(m.read_byte(100), Ok(98));
    assert_eq!(m.read_byte(100), Ok(98));
    let mut clone = m.clone();
    assert_eq!(clone.read_byte_consuming(100), Ok(98));
    assert_eq!(clone.read_byte_consuming(100), Ok(0));
    assert_eq!(m.read_byte(100), Ok(98));
    assert!(clone.submit_text(100, b"\n"));
    assert_eq!(clone.read_byte_consuming(100), Ok(10));
    assert!(clone.write_byte(100, 1).is_err());
}

#[test]
fn fixed_output_cells_overwrite_clear_and_preserve_snapshots() {
    let mut m = Memory::default();
    for address in 200..203 { assert!(m.map_device(address, Device::TextOut)); }
    assert!(m.read_byte(200).is_err());
    for bad in [9, 10, 31, 127, u32::MAX] {
        let before = m.clone(); assert!(m.write_byte(200, bad).is_err()); assert_eq!(m, before);
    }
    m.write_byte(202, b'Z' as u32).unwrap();
    m.write_byte(200, b'A' as u32).unwrap();
    let original = m.clone();
    m.write_byte(200, b'B' as u32).unwrap();
    assert_eq!(m.text_cell(200), Some(b'B'));
    assert_eq!(m.text_cell(201), None);
    assert_eq!(m.text_cell(202), Some(b'Z'));
    assert_eq!(original.text_cell(200), Some(b'A'));
    m.write_byte(202, 0).unwrap();
    assert_eq!(m.text_cell(202), None);
}

#[test]
fn load_and_store_commit_only_to_successful_next_state() {
    let mut cpu = Cpu::default();
    assert!(cpu.memory.map_device(100, Device::TextIn));
    assert!(cpu.memory.map_device(101, Device::TextOut));
    assert!(cpu.memory.submit_text(100, b"X"));
    cpu.a = 100;
    let mut next = ember_cpu::EncodedInstruction::LoadByte(Load { dst: Register::B, src: Register::A, offset: 0 }).execute(&cpu).unwrap();
    assert_eq!(next.b, b'X' as u32);
    assert_eq!(cpu.memory.read_byte(100), Ok(b'X' as u32));
    assert_eq!(next.memory.read_byte(100), Ok(0));
    next.a = 101;
    let written = ember_cpu::EncodedInstruction::StoreByte(Store { dst: Register::A, src: Register::B, offset: 0 }).execute(&next).unwrap();
    assert_eq!(written.memory.text_cell(101), Some(b'X'));
    assert_eq!(next.memory.text_cell(101), None);
    next.b = 10;
    let before = next.clone();
    assert!(ember_cpu::EncodedInstruction::StoreByte(Store { dst: Register::A, src: Register::B, offset: 0 }).execute(&next).is_err());
    assert_eq!(next, before);
}

#[test]
fn mapped_byte_blocks_the_entire_word_without_consuming_input() {
    let mut m = Memory::default();
    m.write(100, 0x44332211).unwrap();
    assert!(m.map_device(102, Device::TextIn));
    assert!(m.submit_text(102, b"X"));
    let before = m.clone();
    assert!(m.read(100).is_err());
    assert!(m.write(100, 0).is_err());
    assert_eq!(m, before);
    assert_eq!(m.read_byte(101), Ok(0x22));
    assert_eq!(m.read_byte_consuming(102), Ok(b'X' as u32));
    assert_eq!(m.read_byte(103), Ok(0x44));
}

#[test]
fn last_byte_and_word_are_mutually_visible_and_snapshots_are_isolated() {
    let mut m = Memory::default();
    let end = ember_cpu::MEMORY_BYTES as u32;
    m.write(end - 4, 0x44332211).unwrap();
    let original = m.clone();
    m.write_byte(end - 1, 0x1ff).unwrap();
    assert_eq!(m.read(end - 4), Ok(0xff332211));
    assert_eq!(original.read_byte(end - 1), Ok(0x44));
    assert!(m.read_byte(end).is_err());
    assert!(m.write_byte(end, 0).is_err());
    assert!(m.write(end - 3, 0).is_err());
}
