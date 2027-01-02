use super::*;

#[cfg(unix)]
#[test]
fn chat_tools_receive_only_toolchain_environment() {
    let dir = tempfile::tempdir().unwrap();
    let mut cmd = Command::new("/usr/bin/env");
    cmd.env("PATH", "/usr/bin:/bin")
        .env("PRIVATE_TEST_MARKER", "marker");
    let output = invoke(
        &mut cmd,
        dir.path(),
        5,
        "env",
        Some(&AtomicBool::new(false)),
    )
    .unwrap();
    assert!(!output.contains("PRIVATE_TEST_MARKER"));
    assert!(output.lines().any(|line| line == "PATH=/usr/bin:/bin"));
    assert!(
        output
            .lines()
            .any(|line| line == format!("HOME={}", dir.path().display()))
    );
}

#[test]
fn discover_only_native_executables() {
    let dir = tempfile::tempdir().unwrap();
    let name = dir.path().join("tool");
    let exe = name.with_extension(env::consts::EXE_EXTENSION);
    assert!(executable("tool".into()).is_none());
    assert!(executable(dir.path().to_owned()).is_none());
    fs::write(&exe, b"").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(executable(name.clone()).is_none());
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    #[cfg(windows)]
    {
        let batch = name.with_extension("cmd");
        fs::write(&batch, b"").unwrap();
        assert!(executable(batch).is_none());
    }
    assert_eq!(executable(name), Some(exe.clone()));
    assert_eq!(executable(exe.clone()), Some(exe));
}

#[test]
fn discovers_modules_and_inputs() {
    assert_eq!(
        modules(
            r#"
// module ignored;
module automatic main();
    initial $display("module ignored;");
endmodule
/* module ignored; */ module other_2; endmodule"#
        ),
        ["main", "other_2"]
    );
    let (ports, _, _) = driver("VL_IN8(&x,7,4);\nVL_IN64(&data,63,0);\nVL_OUT(&q,15,0);");
    assert_eq!(ports.len(), 2);
    assert_eq!(ports[0].width, 4);
    assert_eq!(ports[1].width, 64);
    assert_eq!(default_value("rst_n", 5), 0);
    assert_eq!(default_value("rst_n", 15), 1);
    assert_eq!(default_value("clk", 15), 1);
    assert_eq!(default_value("en", 15), 1);
}

#[test]
fn parses_vcd_aliases_and_fractional_time() {
    let text = r#"$timescale 10 ps $end
        $scope module tb $end
        $var wire 1 ! clk $end
        $var reg 4 a count [3:0] $end
        $scope module dut $end
        $var reg 4 a count [3:0] $end
        $upscope $end $upscope $end
        $enddefinitions $end
        #0 $dumpvars 0! bx a $end
        #500 1! b1 a
        #550 b11 a
        #1000 0! bz a
        #1500 1! b0 a"#;
    let t = vcd::parse(text, "").unwrap();
    assert_eq!(t.duration_ns, 15);
    assert_eq!(t.edges, [5, 15]);
    assert_eq!(t.signals[2].path, "tb.dut.count");
    assert_eq!(t.signals[1].changes, t.signals[2].changes);
    assert_eq!(t.signals[1].value_at(0), "xxxx");
    assert_eq!(t.signals[2].value_at(6), "0011");
    assert_eq!(t.signals[2].value_at(10), "zzzz");
    assert_eq!(t.signals[2].value_at(15), "0000");
    assert!(vcd::parse("$var wire 99999999 ! bad $end", "").is_err());
}

#[test]
fn real_verilator_examples() {
    if available().is_none() {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples");
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example with spaces/counter.v");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::copy(root.join("Counter/rtl/counter.v"), &file).unwrap();
    let mut request = Request {
        root: None,
        files: vec![file.clone()],
        top: "counter".into(),
        cycles: 20,
        drives: vec![],
    };
    let counter = run(request.clone()).unwrap();
    assert_eq!(counter.edges.len(), 20);
    assert_eq!(counter.duration_ns, 200);
    assert_eq!(counter.inputs.len(), 3);
    assert_eq!(counter.hits_at(&file, 11), [5], "{:?}", counter.hits);
    assert_eq!(counter.hits_at(&file, 13).first(), Some(&15));
    let count = counter.signals.iter().find(|s| s.name == "count").unwrap();
    assert_eq!(count.value_at(25), "0010");
    request.drives.push(Drive {
        signal: "en".into(),
        at_ns: 25,
        value: 0,
    });
    let held = run(request.clone()).unwrap();
    assert_eq!(held.hits_at(&file, 13), [15, 25]);
    assert_eq!(
        held.signals
            .iter()
            .find(|s| s.name == "count")
            .unwrap()
            .value_at(85),
        "0010"
    );
    let export = dir.path().join("export.vcd");
    fs::write(&export, &held.vcd).unwrap();
    assert!(
        !fs::read_to_string(&export)
            .unwrap()
            .contains("vlCoverageLineTrace")
    );
    assert_eq!(read_vcd(&export).unwrap().edges, held.edges);
    fs::write(&file, "module counter (bad syntax").unwrap();
    assert!(lint(&request).unwrap_err().contains("counter.v"));
    let request = Request {
        root: None,
        files: vec![
            root.join("Counter/rtl/counter.v"),
            root.join("Counter/sim/tb_counter.sv"),
        ],
        top: "tb_counter".into(),
        cycles: 20,
        drives: vec![],
    };
    let result = run(request).unwrap();
    assert_eq!(result.duration_ns, 200);
    assert_eq!(
        result
            .signals
            .iter()
            .find(|s| s.path == "tb_counter.dut.count")
            .unwrap()
            .value_at(95),
        "0111"
    );
    clear_cache();
}

#[test]
fn missing_include_and_same_length_edits_invalidate_the_model() {
    if available().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rtl/unit.sv");
    let header = dir.path().join("shared headers/drive.svh");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::create_dir_all(header.parent().unwrap()).unwrap();
    fs::write(
        &file,
        r#"`include "drive.svh"
module unit(input clk, output logic q);
  assign q = `DRIVE;
endmodule"#,
    )
    .unwrap();
    let mut request = Request {
        root: None,
        files: vec![file],
        top: "unit".into(),
        cycles: 1,
        drives: vec![],
    };
    let error = run(request.clone()).unwrap_err();
    assert!(
        error.contains("unit.sv:1") && error.contains("drive.svh"),
        "{error}"
    );
    request.files.push(header.clone());
    for value in [0, 1, 0] {
        fs::write(&header, format!("`define DRIVE {value}\n")).unwrap();
        let trace = run(request.clone()).unwrap();
        let q = trace.signals.iter().find(|s| s.name == "q").unwrap();
        assert_eq!(q.value_at(5), value.to_string());
    }
    clear_cache();
}

#[test]
fn finds_benches_by_structure_and_links_nested_instances() {
    let src = r#"
// module false_positive; endmodule
module primitive_unit (input logic a); endmodule
module wrapper # (parameter W=1) (input logic [W-1:0] a);
  primitive_unit child (a[0]);
endmodule
module builds_a_clock # (parameter W=1) ();
  logic a;
  wrapper #(.W(W)) instance_1(.a(a));
  initial begin a=1; #20 $finish; end
endmodule
module tb_looks_like_a_bench(a); input a; endmodule
module second; initial $finish; endmodule
"#;
    let found = benches(&[(PathBuf::from("odd.sv"), src.into())]);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0].top, "builds_a_clock");
    assert_eq!(found[0].line, 7);
    assert_eq!(found[0].targets, ["wrapper", "primitive_unit"]);
    assert_eq!(found[1].top, "second");
    assert_eq!(module_lines(src)[2], ("builds_a_clock".into(), 7));
}

#[test]
fn tracks_testbench_checks_and_preserves_design_files() {
    if available().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("weird name.sv");
    let source = r#"module weird;
  int x;
  initial begin
    repeat (4) begin
      x = x + 1;
      assert (x > 0);
    end
    if (x != 4) $fatal(1, "mismatch");
    #20 assert (x == 4) else $fatal(1, "wrong count");
    #10 $finish;
  end
endmodule"#;
    fs::write(&file, source).unwrap();
    let request = Request {
        root: None,
        files: vec![file.clone()],
        top: "weird".into(),
        cycles: 4,
        drives: vec![],
    };
    let result = test(request.clone());
    assert_eq!(result.verdict, Verdict::Pass, "{}", result.log);
    assert_eq!((result.passed, result.failed, result.untested), (6, 0, 0));
    assert_eq!(result.assertions[0].passed, 4);
    assert_eq!(result.assertions[1].line, 8);
    assert_eq!(result.assertions[2].path, file);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    let truncated = test(Request {
        cycles: 1,
        ..request.clone()
    });
    assert_eq!(truncated.verdict, Verdict::Incomplete, "{}", truncated.log);
    assert_eq!(truncated.untested, 1);
    fs::write(&file, source.replace("x == 4", "x == 5")).unwrap();
    let bad = test(request.clone());
    assert_eq!(bad.verdict, Verdict::Fail, "{}", bad.log);
    assert_eq!(bad.failed, 1);
    assert!(bad.log.contains("wrong count"));
    assert!(bad.log.contains("weird name.sv:9:"));
    fs::write(&file, "module weird; initial begin $finish; end endmodule").unwrap();
    let empty = test(request.clone());
    assert_eq!(empty.verdict, Verdict::Incomplete, "{}", empty.log);
    fs::write(
        &file,
        "module weird; initial begin $display(\"PASS\"); $finish; end endmodule",
    )
    .unwrap();
    let explicit = test(request.clone());
    assert_eq!(explicit.verdict, Verdict::Pass, "{}", explicit.log);
    assert_eq!(explicit.passed, 0);
    fs::write(&file, "module weird; initial broken % syntax endmodule").unwrap();
    let invalid = test(request);
    assert_eq!(invalid.verdict, Verdict::Error);
    clear_cache();
}

#[test]
fn exposes_unpacked_memory_beyond_the_default_trace_depth() {
    if available().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("memory.sv");
    fs::write(
        &file,
        r#"module memory(input logic clk, output logic [7:0] last);
  logic [7:0] words [0:511];
  always_ff @(posedge clk) words[511] <= 8'hA5;
  assign last = words[511];
endmodule"#,
    )
    .unwrap();
    let trace = run(Request {
        root: None,
        files: vec![file],
        top: "memory".into(),
        cycles: 2,
        drives: vec![],
    })
    .unwrap();
    let cells: Vec<_> = trace
        .signals
        .iter()
        .filter(|s| s.name.starts_with("words["))
        .collect();
    assert_eq!(cells.len(), 512);
    let (memories, _) = crate::memory_trace::index(&trace);
    let words = memories
        .iter()
        .find(|m| m.path.rsplit('.').next() == Some("words"))
        .unwrap();
    assert_eq!((words.entries.len(), words.width), (512, 8));
    let last = words.find(&[511]).unwrap();
    assert_eq!(trace.signals[words.entries[last].0].name, "words[511]");
    assert_eq!(words.bits(&trace, last, 5), "10100101");
    clear_cache();
}

#[test]
fn unrelated_bench_cannot_block_interactive_rtl_but_lint_checks_the_project() {
    if available().is_none() {
        return;
    }
    let dir = tempfile::Builder::new()
        .prefix("My HDL workspace ")
        .tempdir()
        .unwrap();
    let rtl = dir.path().join("inverter.sv");
    let bench = dir.path().join("odd name.sv");
    fs::write(
        &rtl,
        "module inverter(input logic a, output logic y); assign y = !a; endmodule",
    )
    .unwrap();
    fs::write(
        &bench,
        r#"`include "missing_helpers.svh"
module my_experiment;
  logic a, y;
  inverter dut(.*);
  initial begin
    #10 if (!y) $fatal(1);
    $finish;
  end
endmodule"#,
    )
    .unwrap();
    let request = Request {
        root: None,
        files: vec![rtl, bench.clone()],
        top: "inverter".into(),
        cycles: 2,
        drives: vec![],
    };
    let trace = run(request.clone()).unwrap();
    assert_eq!(
        trace
            .signals
            .iter()
            .find(|s| s.name == "y")
            .unwrap()
            .value_at(10),
        "1"
    );
    assert!(lint(&request).unwrap_err().contains("missing_helpers.svh"));
    let request = Request {
        top: "my_experiment".into(),
        ..request
    };
    assert_eq!(test(request.clone()).verdict, Verdict::Error);
    fs::write(dir.path().join("missing_helpers.svh"), "// helpers").unwrap();
    let result = test(request);
    assert_eq!(result.verdict, Verdict::Pass, "{}", result.log);
    assert_eq!(result.assertions[0].path, bench);
    assert_eq!(result.assertions[0].line, 6);
    assert_eq!(result.passed, 1);
    clear_cache();
}

#[test]
fn nested_rtl_uses_workspace_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let rtl = dir.path().join("rtl");
    fs::create_dir(&rtl).unwrap();
    let source = rtl.join("top.sv");
    let defs = rtl.join("params.svh");
    let data = rtl.join("init.hex");
    fs::write(&defs, "`define WIDTH 8\n").unwrap();
    fs::write(&data, "2a\n2b\n2c\n2d\n").unwrap();
    fs::write(
        &source,
        r#"`include "rtl/params.svh"
module top(input [1:0] address, output [`WIDTH-1:0] value);
  reg [`WIDTH-1:0] data [0:3];
  initial $readmemh("rtl/init.hex", data);
  assign value = data[address];
endmodule"#,
    )
    .unwrap();
    let files = vec![source, defs, data];
    let work = tempfile::tempdir().unwrap();
    stage_images(&files, Some(dir.path()), work.path()).unwrap();
    assert_eq!(
        fs::read_to_string(work.path().join("rtl/init.hex")).unwrap(),
        "2a\n2b\n2c\n2d\n"
    );
    if available().is_some() {
        let request = Request {
            root: Some(dir.path().to_owned()),
            files,
            top: "top".into(),
            cycles: 2,
            drives: vec![],
        };
        lint(&request).unwrap();
        let trace = run(request).unwrap();
        let output = trace.signals.iter().find(|s| s.name == "value").unwrap();
        assert_eq!(output.value_at(10), "00101010");
    }
}

#[test]
fn missing_build_inputs_name_the_path_and_stage() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("missing.sv");
    let error = paths(&[file]).unwrap_err();
    assert!(error.contains("missing.sv"), "{error}");
    let mut cmd = Command::new(dir.path().join("missing-verilator"));
    let error = invoke(&mut cmd, dir.path(), 1, "Verilator", None).unwrap_err();
    assert!(
        error.contains("Verilator") && error.contains("missing-verilator"),
        "{error}"
    );
}

#[test]
fn tool_helpers_are_discoverable_outside_the_launcher_path() {
    let install = tempfile::tempdir().unwrap();
    let exe = install.path().join("verilator");
    let cmd = tool_command(&exe).unwrap();
    let path = cmd
        .get_envs()
        .find(|(key, _)| *key == "PATH")
        .unwrap()
        .1
        .unwrap();
    assert_eq!(
        env::split_paths(path).next().as_deref(),
        Some(install.path())
    );
    assert!(env::split_paths(path).all(|p| p.is_absolute()));
    #[cfg(unix)]
    assert!(env::split_paths(path).any(|p| p == Path::new("/opt/homebrew/bin")));
}

// Run in a subprocess so no other test ever sees a changed working directory.
#[cfg(target_os = "linux")]
#[test]
fn absolute_inputs_survive_removal_of_the_launch_directory() {
    const CHILD: &str = "EMBER_TEST_REMOVED_CWD";
    if env::var_os(CHILD).is_some() {
        let original = env::current_dir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("top.v");
        fs::write(&source, "module top; endmodule").unwrap();
        let launch = dir.path().join("launch");
        fs::create_dir(&launch).unwrap();
        env::set_current_dir(&launch).unwrap();
        fs::remove_dir(&launch).unwrap();
        assert!(env::current_dir().is_err());
        assert_eq!(paths(std::slice::from_ref(&source)).unwrap(), [source]);
        env::set_current_dir(original).unwrap();
        return;
    }
    let output = Command::new(env::current_exe().unwrap())
        .arg("absolute_inputs_survive_removal_of_the_launch_directory")
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}
