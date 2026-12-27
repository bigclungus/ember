use super::*;

fn load(asm: &str, files: &Files) -> Result<Machine> {
    let p = ember_asm::assemble(asm).unwrap();
    Machine::new(&p.words, 1 << 20, 1 << 16, true, files)
}

#[test]
fn bare_cpu_never_loads_js() {
    let mut sim = load("mov a, 3\nhalt", &Files::new()).unwrap();
    assert!(sim.devices.is_none());
    assert_eq!(sim.tick(), Ok(1));
    assert_eq!(sim.cpu().a, 3);
    assert_eq!(sim.tick(), Ok(12));
    assert_eq!(sim.instructions, 2);
}

#[test]
fn starter_round_trip_io_and_debug_peeks() {
    let project = starter();
    validate(&project).unwrap();
    assert_eq!(base(&project), Some(0xe0000));
    let mut sim = load("mov a, [0xe0000]\nmov [0xe1010], a\nhalt", &project).unwrap();
    sim.input(0, 65).unwrap();
    for _ in 0..2 {
        let frame = sim.frame().unwrap();
        assert_eq!(frame["devices"][0]["regs"]["count"], 1);
        assert_eq!(frame["memory"]["917504"], 65);
    }
    assert_eq!(sim.tick(), Ok(1));
    assert_eq!(sim.tick(), Ok(1));
    let frame = sim.frame().unwrap();
    assert_eq!(frame["devices"][0]["regs"]["count"], 0);
    assert_eq!(frame["devices"][1]["commands"][1][2], "A");
    assert!(
        frame["driver"]
            .as_str()
            .unwrap()
            .contains("fn read_count()")
    );
    assert_eq!(sim.tick(), Ok(12));
}

#[test]
fn counter_uses_instance_settings_and_clock() {
    let mut files = add(&Files::new(), "Counter").unwrap();
    let mut config = board(&files).unwrap().unwrap();
    config["hz"] = json!(100);
    config["nodes"][0]["irq"] = json!(3);
    files.insert("board.toml".into(), config.to_string());
    let mut sim = load("loop: jmp loop", &files).unwrap();
    sim.input(0, 0).unwrap();
    for _ in 0..20 {
        assert_eq!(sim.tick(), Ok(1));
    }
    let frame = sim.frame().unwrap();
    assert_eq!(frame["devices"][0]["regs"]["count"], 2);
    assert_eq!(frame["devices"][0]["commands"][1][2], "2 ticks / 1 taps");
    assert_eq!(sim.cpu().memory.board.as_ref().unwrap().pending(), Some(3));
}

#[test]
fn shared_bank_arbitrates_byte_lanes_and_delays_retirement() {
    let mut files = add(&Files::new(), "Memory").unwrap();
    let mut config = board(&files).unwrap().unwrap();
    config["banks"][0]["system"] = json!(true);
    config["banks"][0]["latency"] = json!(2);
    config["banks"][0]["base"] = json!(4096);
    files.insert("board.toml".into(), config.to_string());
    let mut sim = load(
        "mov a, 17\nmov byte [4097], a\nmov b, [4096]\nmov c, byte [4097]\nhalt",
        &files,
    )
    .unwrap();
    for _ in 0..10 {
        assert_eq!(sim.tick(), Ok(1));
    }
    assert_eq!(sim.tick(), Ok(12));
    assert_eq!(sim.instructions, 5);
    assert_eq!(sim.cpu().memory.read(4096), Ok(17 << 8));
    assert_eq!(sim.cpu().b, 17 << 8);
    assert_eq!(sim.cpu().c, 17);
}

#[test]
fn text720_renders_binary_pixels_and_maps_vram() {
    let files = add(&Files::new(), "Text720").unwrap();
    let mut sim = load("mov a, 5\nmov [0xe1000], a\nhalt", &files).unwrap();
    for _ in 0..3 {
        assert_eq!(sim.tick(), Ok(1));
    }
    assert_eq!(sim.tick(), Ok(12));
    let frame = sim.frame().unwrap();
    assert_eq!(frame["memory"][0xe1000_u32.to_string()], 5);
    let pics = sim.pictures();
    assert_eq!(pics[0].rgba.len(), 1280 * 720 * 4);
    assert_eq!(&pics[0].rgba[..4], &[16, 25, 41, 255]);
}

#[test]
fn drafts_dont_execute_and_imports_are_limited_to_sdk() {
    let mut files = add(&Files::new(), "Counter").unwrap();
    files.insert(
        "counter.ts".into(),
        "import 'node:fs'; throw Error('must not execute');".into(),
    );
    validate(&files).unwrap();
    let error = load("halt", &files).err().unwrap();
    assert!(
        error.contains("sdk") || error.contains("node:fs"),
        "{error}"
    );
    files.insert("counter.ts".into(), "export default {".into());
    assert!(validate(&files).unwrap_err().contains("counter.ts"));
}

#[test]
fn new_templates_do_not_overwrite_workspace_files() {
    let mut project = starter();
    let saved = project["timer.ts"].clone();
    project.insert("timer.ts".into(), "old".into());
    let changes = add(&project, "Timer").unwrap();
    assert!(!changes.contains_key("timer.ts"));
    assert_eq!(changes["timer-2.ts"], saved);
    assert!(changes.contains_key("board.toml"));
}

#[test]
fn distinct_instances_share_source_but_not_frozen_settings() {
    let mut files = add(&Files::new(), "Keyboard").unwrap();
    files.extend(add(&files, "/keyboard.ts").unwrap());
    let mut board = board(&files).unwrap().unwrap();
    board["nodes"][0]["settings"] = json!({"capacity":1});
    board["nodes"][1]["settings"] = json!({"capacity":5});
    files.insert("board.toml".into(), configure(&files, board).unwrap());
    let mut sim = load("halt", &files).unwrap();
    for index in 0..2 {
        sim.input(index, 13).unwrap();
        sim.input(index, 17).unwrap();
    }
    let frame = sim.frame().unwrap();
    assert_eq!(frame["devices"][0]["regs"]["count"], 1);
    assert_eq!(frame["devices"][0]["regs"]["status"], 3);
    assert_eq!(frame["devices"][1]["regs"]["count"], 2);
}

#[test]
fn hidden_screens_skip_rendering_and_keep_live_registers() {
    let files = add(&Files::new(), "Display").unwrap();
    let mut sim = load("halt", &files).unwrap();
    let hidden = sim.frame_with_canvas(false).unwrap();
    assert!(hidden["devices"][0]["commands"].is_null());
    assert_eq!(hidden["devices"][0]["regs"]["columns"], 40);
    assert!(sim.pictures().is_empty());
    let visible = sim.frame().unwrap();
    assert_eq!(
        visible["devices"][0]["commands"].as_array().unwrap().len(),
        12
    );
}

#[test]
fn customized_text720_renderer_is_not_bypassed() {
    let mut files = add(&Files::new(), "Text720").unwrap();
    let text = files.get_mut("text720.ts").unwrap();
    *text = text.replace(
        "const frame = ctx.createImageData(1280, 720);",
        "ctx.fillText('custom', 10, 10); return;",
    );
    let mut sim = load("halt", &files).unwrap();
    let frame = sim.frame().unwrap();
    assert_eq!(frame["devices"][0]["commands"][0][2], "custom");
    assert!(sim.pictures().is_empty());
}

#[test]
fn text720_doubles_each_glyph_pixel_and_underlines_the_cursor() {
    let mut data = vec![0u8; 2048 + 3600 * 4];
    data[65 * 8] = 128;
    data[2048] = 65;
    data[2049] = 0x21;
    let regs =
        json!({"control":3,"cursor":0, "color1":0xff0000,"color2":0x0033ff, "color15":0xffffff});
    let pixels = text720(&data, &regs).unwrap();
    assert_eq!(&pixels[..8], &[255, 0, 0, 255, 255, 0, 0, 255]);
    assert_eq!(&pixels[8..12], &[0, 51, 255, 255]);
    assert_eq!(&pixels[..64], &pixels[5120..5184]);
    assert!(pixels[15 * 5120..15 * 5120 + 64].iter().all(|v| *v == 255));
}
