use super::*;

#[test]
fn stage_nested_sources_without_a_toolchain() {
    let root = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let src = root.path().join("rtl files").join("design.sv");
    let inc = root.path().join("header files").join("defs.svh");
    for file in [&src, &inc] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
    }
    fs::write(
        &src,
        "module top(input a, output b); assign b = a; endmodule",
    )
    .unwrap();
    fs::write(&inc, "`define WIDTH 8").unwrap();
    let dirs = stage(dir.path(), root.path(), "top", &[src.clone(), inc.clone()]).unwrap();
    let index = dirs
        .iter()
        .position(|p| p == Path::new("header files"))
        .unwrap();
    let script = fs::read_to_string(dir.path().join("synth.ys")).unwrap();
    assert!(script.contains(r#""./rtl files/design.sv""#), "{script}");
    assert!(script.contains(&format!(" -I../inc{index}")));
    fs::write(&inc, "changed").unwrap();
    let alias = dir.path().join(format!("inc{index}")).join("defs.svh");
    assert_eq!(fs::read_to_string(alias).unwrap(), "`define WIDTH 8");

    let unsafe_name = root.path().join("bad;name.sv");
    fs::rename(src, &unsafe_name).unwrap();
    let other = tempfile::tempdir().unwrap();
    assert!(stage(other.path(), root.path(), "top", &[unsafe_name]).is_err());
    assert!(!other.path().join("synth.ys").exists());
}

fn request(files: Vec<PathBuf>, top: &str) -> Request {
    Request {
        root: None,
        files,
        top: top.into(),
        cst: None,
        freq_mhz: 27.0,
        route: false,
        device: "GW2AR-LV18QN88C8/I7".into(),
    }
}

#[test]
fn synthesis_handles_spaces_includes_memory_images_and_mixed_benches() {
    if tools().yosys.is_none() {
        return;
    }
    let temp = tempfile::Builder::new()
        .prefix("Hardware project ")
        .tempdir()
        .unwrap();
    let files = [
        "test space/design file.sv",
        "lib space/params.svh",
        "data/init.mem",
        "test/odd_name.v",
    ]
    .map(|name| temp.path().join(name));
    for path in &files {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
    }
    let source = r#"`include "params.svh"
module rom(input logic [1:0] a, output logic [`WIDTH-1:0] q);
  logic [`WIDTH-1:0] data [0:3];
  initial $readmemh("data/init.mem", data);
  assign q = data[a];
endmodule
module tests; initial begin #30 $finish; end endmodule
"#;
    fs::write(&files[0], source).unwrap();
    fs::write(&files[1], "`define WIDTH 8\n").unwrap();
    fs::write(&files[2], "2a\n2b\n44\n55\n").unwrap();
    fs::write(
        &files[3],
        "module run_me; initial begin #1 $fatal(1); end endmodule",
    )
    .unwrap();
    let mut stages = Vec::new();
    let req = request(files.to_vec(), "rom");
    let b = build(req.clone(), |s| stages.push(s)).unwrap();
    assert!(b.success, "{}", b.log);
    assert_eq!(stages, [Stage::Synthesis]);
    assert_eq!(fs::read_to_string(&files[0]).unwrap(), source);
    assert!(
        !fs::read_to_string(b.path("synth.ys"))
            .unwrap()
            .contains("odd_name")
    );
    assert!(b.path("stats.json").is_file());
    assert!(b.path("synth.v").is_file());
    assert!(pack(&b).is_err());
    let failed = build(
        Request {
            top: "bad; invalid".into(),
            ..req
        },
        |_| {},
    )
    .unwrap();
    assert!(!failed.success && !failed.path("synth.json").exists());
}

#[test]
fn syntax_errors_keep_yosys_log_and_source_location() {
    if tools().yosys.is_none() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("typo.v");
    fs::write(
        &file,
        "module typo(input a,output b);\n assign b=;\nendmodule",
    )
    .unwrap();
    let b = build(request(vec![file], "typo"), |_| {}).unwrap();
    assert!(!b.success && !b.routed);
    assert!(b.synth_log.contains("typo.v:2"), "{}", b.log);
    assert!(b.error.as_deref().unwrap().contains("ERROR"));
    assert!(pack(&b).is_err());
}

/// An offline fixture matching the upstream Apicula Tang Nano 20K example.
/// This test only writes temporary files and never connects to hardware.
#[test]
fn gowin_flow_requires_explicit_pins_and_passing_timing_before_pack() {
    if tools().yosys.is_none() {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/Counter");
    let mut req = request(
        vec![root.join("rtl/counter.v"), root.join("sim/tb_counter.sv")],
        "counter",
    );
    req.route = true;
    let missing = build(req.clone(), |_| {}).unwrap();
    assert!(!missing.success && !missing.routed);
    assert!(missing.path("synth.json").is_file());
    assert!(pack(&missing).is_err());
    if tools().nextpnr.is_none() {
        return;
    }
    req.cst = Some(
        [
            ("clk", 4),
            ("rst", 88),
            ("en", 87),
            ("count[0]", 15),
            ("count[1]", 16),
            ("count[2]", 17),
            ("count[3]", 18),
        ]
        .into_iter()
        .map(|(name, pin)| {
            format!("  IO_LOC \"{name}\" {pin};\nIO_PORT \"{name}\" IO_TYPE=LVCMOS33;\n")
        })
        .collect(),
    );
    let mut stages = vec![];
    let routed = build(req.clone(), |stage| stages.push(stage)).unwrap();
    assert!(
        routed.routed && routed.success,
        "{:?}\n{}",
        routed.error,
        routed.route_log
    );
    assert_eq!(stages, [Stage::Synthesis, Stage::Route]);
    assert!(routed.path("report.json").is_file());
    assert!(!routed.path("design.fs").exists());
    if tools().pack.is_some() {
        let file = pack(&routed).unwrap();
        assert!(file.metadata().unwrap().len() > 100);
    }
    req.freq_mhz = 1100.0;
    let slow = build(req, |_| {}).unwrap();
    assert!(!slow.success);
    assert!(slow.path("report.json").is_file());
    assert!(slow.route_log.contains("FAIL"));
    assert!(pack(&slow).is_err());
}

/// Build the optional serial bring-up example with the actual UI pipeline.
/// Only the board service can deploy it, never this test.
#[test]
#[ignore = "requires local Verilator and Gowin tools"]
fn verify_uart_probe() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/UartProbe");
    let files = vec![dir.join("uart_probe.v"), dir.join("tb_uart_probe.sv")];
    let test = sim::test(sim::Request {
        root: Some(dir.clone()),
        files: files.clone(),
        top: "tb_uart_probe".into(),
        cycles: 6000,
        drives: vec![],
    });
    assert_eq!(test.verdict, sim::Verdict::Pass, "{}", test.log);
    let mut req = request(files, "uart_probe");
    req.route = true;
    req.cst = Some(fs::read_to_string(dir.join("uart_probe.cst")).unwrap());
    let run = build(req, |_| {}).unwrap();
    assert!(run.success && run.routed, "{:?}", run.error);
    assert_ne!(
        crate::reports::Report::parse(&run).timing_met(),
        Some(false)
    );
    let data = fs::read(pack(&run).unwrap()).unwrap();
    if let Some(path) = std::env::var_os("EMBER_PROBE_OUTPUT") {
        use std::io::Write;
        File::create_new(path).unwrap().write_all(&data).unwrap();
    }
}

#[test]
fn synthesis_keeps_the_workspace_root_for_nested_rtl() {
    if tools().yosys.is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let rtl = dir.path().join("rtl");
    fs::create_dir(&rtl).unwrap();
    let source = rtl.join("top.v");
    let header = rtl.join("params.vh");
    fs::write(&header, "`define WIDTH 4\n").unwrap();
    fs::write(
        &source,
        r#"`include "rtl/params.vh"
module top(input [`WIDTH-1:0] a, output [`WIDTH-1:0] b);
  assign b = ~a;
endmodule"#,
    )
    .unwrap();
    let mut req = request(vec![source, header], "top");
    req.root = Some(dir.path().to_owned());
    let b = build(req, |_| {}).unwrap();
    assert!(b.success, "{}", b.log);
    assert!(b.path("project/rtl/top.v").is_file());
}
