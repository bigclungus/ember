use super::*;
use serde_json::json;
use std::{collections::HashMap, path::Path};

#[test]
fn paths_use_their_actual_clock_budgets_and_keep_cross_domain_paths_separate() {
    let route=serde_json::from_value(json!({
        "fmax":{"clk":{"constraint":100,"achieved":125},"clk2":{"constraint":200,"achieved":125}},
        "critical_paths":[
            {"from":"posedge clk","to":"posedge clk2","path":[{"type":"logic","delay":19}]},
            {"from":"negedge clk","to":"posedge clk","path":[{"type":"logic","delay":4}]},
            {"from":"posedge clk2","to":"posedge clk2","path":[{"type":"logic","delay":5},{"type":"routing","delay":3}]}
        ]
    })).unwrap();
    let mut r = Report {
        routed: true,
        ..Default::default()
    };
    r.parse_route(route, Path::new("/project"), &HashMap::new());
    assert_eq!(r.timing_met(), Some(false));
    assert_eq!(r.clocks[0].name, "clk2");
    assert_eq!(r.clocks[0].slack(), -3.);
    assert_eq!(r.clocks[1].slack(), 1.);
    assert_eq!(r.paths[0].slack, Some(-3.));
    assert_eq!(r.paths[0].routing(), 3.);
    assert_eq!(r.paths[1].slack, Some(1.));
    assert_eq!(r.paths[2].slack, None);
}

#[test]
fn missing_or_invalid_clock_is_not_a_timing_pass() {
    let route =
        serde_json::from_value(json!({"fmax":{"clk":{"constraint":50,"achieved":0}}})).unwrap();
    let mut r = Report {
        routed: true,
        ..Default::default()
    };
    r.parse_route(route, Path::new("/project"), &HashMap::new());
    assert_eq!(r.timing_met(), None);
}

#[test]
fn a_valid_clock_cannot_hide_missing_timing_for_another_clock() {
    let route = serde_json::from_value(json!({"fmax":{
        "core":{"constraint":50,"achieved":100},
        "bus":{"constraint":25,"achieved":null}
    }}))
    .unwrap();
    let mut r = Report {
        routed: true,
        ..Default::default()
    };
    r.parse_route(route, Path::new("/project"), &HashMap::new());
    assert_eq!(r.timing_met(), None);
    assert_eq!(r.summary(), "Incomplete timing");
    assert!(r.issues[0].message.contains("bus"));
}

#[test]
fn mapped_cells_and_device_resources_are_distinct() {
    let stats = json!({"design":{"num_cells":47,"num_cells_by_type":{"LUT1":4,"DFFRE":43}}});
    let s = parse::parse_stats(&stats, "project").unwrap();
    assert_eq!(s.cells, 47);
    assert_eq!(s.primitives[0], ("DFFRE".to_owned(), 43));
    let used = parse::placed_resources(
        "Info: Device utilisation:\nInfo:    DFF: 43/   15552    0%\nInfo:    LUT4: 3/ 20736   0%\n\n",
    );
    assert_eq!(used[1].used, 3);
    assert_eq!(used[1].available, 20736);
    assert_eq!(used[1].ratio(), Some(3.0 / 20736.0));
}

#[test]
fn prefer_project_sources_over_yosys_technology_maps() {
    let route = serde_json::from_value(json!({
    "critical_paths":[{"from":"posedge a","to":"<async>","path":[
        {"type":"routing","delay":0.12,"net":"sum","sources":[
            "/opt/homebrew/share/yosys/gowin/cells_map.v:40.8-40.26",
            "rtl/my design.sv:7.14-7.18"]},
        {"type":"logic","delay":0.2,"to":{"cell":"adder","port":"Q"}}
    ]}]}))
    .unwrap();
    let mut r = Report::default();
    let map = HashMap::from([(
        "adder".to_owned(),
        Source {
            file: "/cpu/rtl/alu.v".into(),
            line: 16,
        },
    )]);
    r.parse_route(route, Path::new("/cpu"), &map);
    let steps = &r.paths[0].stages;
    assert_eq!(
        steps[0].source,
        Some(Source {
            file: "/cpu/rtl/my design.sv".into(),
            line: 7
        })
    );
    assert_eq!(steps[1].source.as_ref().unwrap().line, 16);
}

#[test]
fn diagnostics_keep_filenames_with_spaces_and_skip_repeated_lines() {
    let mut r = Report::default();
    let line = "rtl/new core.sv:82: ERROR: syntax error";
    r.messages("Yosys", Path::new("/cpu"), &format!("{line}\n{line}"));
    assert_eq!(r.issues.len(), 1);
    assert_eq!(
        r.issues[0].source,
        Some(Source {
            file: "/cpu/rtl/new core.sv".into(),
            line: 82
        })
    );
}

#[test]
fn check_warnings_preserve_distinct_driver_details_and_rtl_links() {
    let mut r = Report::default();
    let log = "Warning: found logic loop in module warn:\n    cell a source: ./rtl/test warn.sv:4.17-4.21\n      A[0] --> Y[0]\nWarning: found logic loop in module warn:\n    cell b source: ./rtl/test warn.sv:5.17-5.21\nERROR: Found 2 problems in 'check -assert'.";
    r.messages("Yosys", Path::new("/cpu"), log);
    assert_eq!(r.issues.len(), 3);
    assert!(r.issues[0].message.contains("A[0] --> Y[0]"));
    let src = r.issues[0].source.as_ref().unwrap();
    assert_eq!(src.file, Path::new("/cpu/rtl/test warn.sv"));
    assert_eq!(src.line, 4);
    assert_eq!(r.issues[1].source.as_ref().unwrap().line, 5);
    assert!(r.issues[2].error);
}

#[test]
fn severities_distinguish_tool_messages_from_summaries_and_context() {
    let mut r = Report::default();
    let root = Path::new("/cpu");
    r.messages(
        "Yosys",
        root,
        "ABC: Warning: The network is combinational.\nWarnings: 1 unique messages, 1 total",
    );
    r.messages("nextpnr",root,"Info: warning: text in an echo\nWARNING: timing error: setup at alu.sv:12.1-12.6\n  error: Max frequency for clock 'clk': 30 MHz (FAIL at 50 MHz)\n1 warning, 1 error");
    assert_eq!(r.issues.len(), 3);
    assert_eq!(r.issues[0].message, "ABC: The network is combinational.");
    assert!(!r.issues[1].error);
    assert_eq!(r.issues[1].source.as_ref().unwrap().line, 12);
    assert!(r.issues[2].error);
    assert_eq!(r.issues[2].stage, "nextpnr");
}

#[test]
fn pin_constraint_errors_retain_every_unassigned_bit() {
    let mut r = Report::default();
    let lines = (0..256)
        .map(|i| format!("Assign a package pin to bus[{i}] (IO_LOC)"))
        .collect::<Vec<_>>();
    r.build_errors(
        Path::new("/cpu"),
        &format!("Pin constraints: {}", lines.join("\n")),
    );
    assert_eq!(r.issues.len(), 256);
    assert_eq!(r.issues[255].message, lines[255]);
    assert!(r.issues.iter().all(|i| i.error && i.stage == "Constraints"));
}

#[test]
fn memory_lowering_links_escaped_filenames() {
    let mut r = Report::default();
    r.messages(
        "Yosys",
        Path::new("/cpu"),
        r"Warning: Replacing memory \mem with list of registers. See test$20mem.sv:3",
    );
    let src = r.issues[0].source.as_ref().unwrap();
    assert_eq!(src.file, Path::new("/cpu/test mem.sv"));
    assert_eq!(src.line, 3);
}

#[test]
fn issue_counts_follow_packing_retries_and_keep_synthesis_warnings() {
    let root = Path::new("/test");
    let mut r = Report::default();
    assert_eq!(r.issue_counts(), (0, 0));
    r.messages("Yosys", root, "Warning: wire unused");
    r.update_packing(
        root,
        "Warning: extra pin\nERROR: packing failed",
        Some("Tool exited"),
    );
    assert_eq!(r.issue_counts(), (1, 2));
    assert_eq!(r.issues[0].message, "packing failed");
    assert_eq!(r.issues[0].stage, "Packing");
    r.update_packing(root, "", Some("Could not write file"));
    assert_eq!(r.issue_counts(), (1, 1));
    assert_eq!(r.issues[0].message, "Could not write file");
    r.update_packing(root, "", None);
    assert_eq!(r.issue_counts(), (0, 1));
    assert_eq!(r.issues[0].stage, "Yosys");
}

#[test]
fn failed_build_without_tool_output_is_an_issue() {
    let r = Report::aborted("Cannot stage buffers".into());
    assert_eq!(r.issue_counts(), (1, 0));
    assert_eq!(r.summary(), "Build failed");
    assert_eq!(r.issues[0].message, "Cannot stage buffers");
}
