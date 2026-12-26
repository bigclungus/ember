use ember_cpu::{Board, Cpu, EncodedInstruction as I, INTERRUPT_FLAG, Instruction};

fn board() -> Board {
    let mut b = Board::new(0x1000, 0x2000, 1000, 100).unwrap();
    assert!(b.attach(1, 0x1000, 1, 2, 0));
    assert!(b.attach(2, 0x1100, 256, 8, 4));
    assert!(b.attach(3, 0x1200, 2, 0, 0));
    assert!(b.attach(4, 0x1300, 3, 500, 0));
    assert!(b.attach(5, 0x1400, 256, 0, 0));
    assert!(b.attach(6, 0x1500, 4, 0, 0));
    b
}
#[test]
fn registers_and_fifo() {
    let mut b = board();
    assert!(!b.attach(4, 0x1004, 5, 1, 0));
    assert!(!b.attach(1, 0x1600, 1, 4, 0));
    assert!(!b.attach(2, 0x1ff0, 256, 10, 2));
    assert!(b.peek(0x1001).is_err());
    assert!(b.write(0x1100, 10).is_err());
    assert_eq!(b.read(0x1104), Ok(4));
    b.write(0x1110, 0x01023441).unwrap();
    assert_eq!(b.read(0x1110), Ok(0x01023441));
    b.write(0x1400, 880).unwrap();
    b.write(0x1404, 1).unwrap();
    assert_eq!(b.read(0x1400), Ok(880));
    assert_eq!(b.read(0x1404), Ok(1));
    for code in [14, 270, 7] {
        assert!(b.input(0x1000, code));
    }
    assert_eq!(b.pending(), None);
    assert_eq!(b.read(0x1004), Ok(3));
    b.write(0x1008, 3).unwrap();
    let snapshot = b.clone();
    assert_eq!(b.pending(), Some(1));
    assert_eq!(b.read(0x1000), Ok(14));
    assert_eq!(b.read(0x1000), Ok(270));
    assert_eq!(b.pending(), None);
    assert_eq!(snapshot.peek(0x1000), Ok(14));
    assert_eq!(b.read(0x1004), Ok(0));
}
#[test]
fn edge_latches_and_time_sources() {
    let mut b = board();
    b.write(0x1208, 2).unwrap();
    b.write(0x1204, 2).unwrap();
    b.write(0x1214, 1).unwrap();
    b.write(0x120c, 1).unwrap();
    b.input(0x1200, 1);
    assert_eq!(b.read(0x1200), Ok(3));
    assert_eq!(b.pending(), Some(2));
    b.write(0x1210, 1).unwrap();
    b.write(0x1308, 2).unwrap();
    b.write(0x130c, 7).unwrap();
    for _ in 0..3 {
        b.tick();
    }
    assert_eq!(b.pending(), None);
    b.tick();
    assert_eq!(b.pending(), Some(3));
    b.write(0x1310, 1).unwrap();
    assert_eq!(b.pending(), None);
    for _ in 0..4 {
        b.tick();
    }
    assert_eq!(b.pending(), Some(3));
    b.write(0x130c, 0).unwrap();
    assert_eq!(b.read(0x1500), Ok(100));
    b.write(0x1508, 110).unwrap();
    b.write(0x1510, 1).unwrap();
    b.wall_clock(110);
    assert_eq!(b.pending(), Some(4));
    b.write(0x1514, 1).unwrap();
    assert_eq!(b.pending(), None);
}
#[test]
fn writable_vector_is_used_on_every_entry() {
    let mut c = Cpu::default();
    c.enable_stack();
    c.memory.board = Some(board());
    c.memory.write(0x1008, 1).unwrap();
    c.memory.board.as_mut().unwrap().input(0x1000, 4);
    c.s = INTERRUPT_FLAG;
    c.pc = 40;
    assert!(c.service_interrupt().is_err());
    assert_eq!(c.cause, 0);
    for dest in [20, 24] {
        c.memory.write(8, dest).unwrap();
        assert!(c.service_interrupt().unwrap());
        assert_eq!(c.pc, dest);
        assert_eq!(c.cause, 0x101);
        c = I::InterruptReturn.execute(&c).unwrap();
        assert_eq!(c.pc, 40);
        assert_eq!(c.cause, 0);
    }
}
