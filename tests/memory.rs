use ember_cpu::Memory;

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
