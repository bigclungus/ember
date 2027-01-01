use super::*;
use std::time::Duration;

fn next(engine: &Engine) -> Event {
    match engine
        .events
        .recv_timeout(Duration::from_secs(8))
        .expect("worker reply")
        .1
    {
        Event::Error(e) | Event::SimulationError(e) => panic!("unexpected error: {e}"),
        other => other,
    }
}

fn build(engine: &Engine, files: &[(&str, &str)], run: Option<Step>) -> Arc<Output> {
    engine.send(Command::Build {
        entry: files[0].0.into(),
        files: files.iter().map(|&(k, v)| (k.into(), v.into())).collect(),
        run,
    });
    let Event::Built(output) = next(engine) else {
        panic!("missing build")
    };
    output
}

fn run_tests(engine: &Engine, files: &[(&str, &str)]) -> TestResults {
    engine.send(Command::Tests {
        entry: files[0].0.into(),
        files: files.iter().map(|&(k, v)| (k.into(), v.into())).collect(),
    });
    let Event::Tests(results) = next(engine) else {
        panic!("missing test results")
    };
    results
}

#[test]
fn test_snapshot_returns_navigable_failures_and_compiler_diagnostics() {
    let engine = Engine::new();
    let report = run_tests(
        &engine,
        &[(
            "math/lib.mbr",
            "@test fn check() {\n    assert(1 == 2, \"wrong value\");\n}",
        )],
    );
    assert_eq!(report.summary, "0/1 tests passed");
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert!(row.name.contains("check"));
    assert!(row.failure.is_some());
    assert_eq!(row.at.path, "math/lib.mbr");
    assert!(report.log().contains("FAIL"));

    let invalid = run_tests(
        &engine,
        &[("math/lib.mbr", "@test fn check() { missing(); }")],
    );
    assert!(!invalid.rows.is_empty());
    assert!(invalid.rows[0].failure.is_some());
    assert_eq!(invalid.rows[0].at.path, "math/lib.mbr");

    let empty = run_tests(&engine, &[("math/lib.mbr", "fn add() = 1;")]);
    assert!(empty.rows.is_empty());
    assert_eq!(empty.summary, "No @test cases found");
}

fn paused(engine: &Engine) -> Frame {
    loop {
        let Event::Frame(f) = next(engine) else {
            panic!("missing frame")
        };
        if !f.running {
            return f;
        }
    }
}

#[test]
fn assembly_breakpoints_continue_and_keep_snapshots_immutable() {
    let engine = Engine::new();
    engine.send(Command::Breakpoints([("main.s".into(), 2)].into()));
    let output = build(
        &engine,
        &[("main.s", "start: mov a, 42\nmov [512], a\nhalt")],
        Some(Step::Run),
    );
    assert!(output.diagnostics.is_empty());
    let initial = paused(&engine);
    assert_eq!(initial.status, "Breakpoint");
    assert_eq!(initial.lookup("Start"), Some(0));
    assert_eq!(initial.lookup("0x200"), Some(512));
    assert_eq!(initial.asm_line, Some(2));
    engine.send(Command::Step(Step::Instruction));
    let after = paused(&engine);
    assert_eq!(after.pc, 8);
    assert_eq!(after.byte(512), 42);
    assert_eq!(initial.word(512), 0);
    engine.send(Command::Step(Step::Run));
    assert!(paused(&engine).finished);
}

#[test]
fn recursive_frames_keep_distinct_call_sites_and_shadowed_locals() {
    let engine = Engine::new();
    let source = "fn descend(n: Uint): Uint {
    let x = n + 1
    let x = x + 10
    if n == 0 {
      return x
    }
    descend(n - 1)
  }
  fn main() {
    let result = descend(2)
  }";
    engine.send(Command::Breakpoints([("src/main.mbr".into(), 5)].into()));
    let out = build(&engine, &[("src/main.mbr", source)], Some(Step::Run));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let f = paused(&engine);
    assert_eq!(f.status, "Breakpoint");
    assert_eq!(
        f.stack
            .iter()
            .map(|s| s.location.as_ref().unwrap().line)
            .collect::<Vec<_>>(),
        [5, 7, 7, 10]
    );
    let locals = &f.stack[0].locals;
    assert_eq!(locals.len(), 2);
    assert_eq!(locals[1].value, "11");
    assert_eq!(f.stack[1].locals[1].value, "12");
    assert_eq!(f.stack[2].locals[1].value, "13");
    engine.send(Command::Step(Step::Out));
    let after = paused(&engine);
    assert_eq!(after.stack.len(), 3);
    assert_eq!(after.stack[1].locals[1].value, "13");
}

#[test]
fn nested_project_respects_manifest_and_reports_workspace_locations() {
    let engine = Engine::new();
    let mut files = [
        (
            "app/main.mbr",
            "use drivers::read; fn main() { let n = read(); }\n@test fn check(){ assert(read()==17, \"read failed\"); }",
        ),
        ("ember.toml", "invalid"),
        (
            "app/ember.toml",
            "[dependencies]\ndrivers = { path = \"drivers\" }",
        ),
        ("app/drivers/lib.ember", "mod sub; export sub::read;"),
        ("app/drivers/sub/mod.mbr", "fn read() = missing();"),
    ];
    let first = build(&engine, &files, None);
    assert_eq!(first.diagnostics[0].0.path, "app/drivers/sub/mod.mbr");
    files[4].1 = "fn read() = 17;";
    let second = build(&engine, &files, None);
    assert!(second.diagnostics.is_empty(), "{:?}", second.diagnostics);
    assert!(
        second
            .definitions
            .values()
            .any(|p| p.path == "app/drivers/sub/mod.mbr")
    );
    let result = run_tests(&engine, &files);
    assert_eq!(result.summary, "1/1 tests passed");
    assert!(result.log().contains("PASS"));
}

#[test]
fn workspace_aliases_navigate_in_the_callers_package() {
    let engine = Engine::new();
    let files = [
        (
            "app/main.mbr",
            "fn main(){ let a=std::read(); let b=drivers::read() }",
        ),
        (
            "app/ember.toml",
            "[dependencies]\nstd={path='new'}\ndrivers={path='drivers'}",
        ),
        ("app/new/lib.mbr", "fn read() = 11;"),
        ("app/drivers/lib.mbr", "fn read() = std::read();"),
        ("app/drivers/ember.toml", "[dependencies]\nstd={path='old'}"),
        ("app/drivers/old/lib.mbr", "fn read() = 22;"),
    ];
    let out = build(&engine, &files, None);
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert_eq!(
        out.definition("app/main.mbr", "std::read").unwrap().path,
        "app/new/lib.mbr"
    );
    assert_eq!(
        out.definition("app/drivers/lib.mbr", "std::read")
            .unwrap()
            .path,
        "app/drivers/old/lib.mbr"
    );
}

#[test]
fn workspace_edits_map_to_sibling_sources_for_build_tests_and_debug() {
    let engine = Engine::new();
    let mut files = [
        (
            "app/main.mbr",
            "fn main(){ let n=kit::read(); }\n@test fn check(){ assert(kit::read()==17, \"wrong\"); }",
        ),
        (
            "app/ember.toml",
            "[dependencies]\nkit={git='https://github.com/example/drivers'}",
        ),
        (
            "drivers/lib.mbr",
            "@!repo(base, https://github.com/example/std)\nfn read() = base::value();",
        ),
        ("std/lib.mbr", "fn value() = missing();"),
        (
            "ember.workspace.toml",
            r#"[workspace]
members = ["app", "drivers", "std"]
[[dependency-overrides]]
git = "https://github.com/example/drivers"
path = "./drivers"
[[dependency-overrides]]
git = "https://github.com/example/std"
rev = "master"
path = "./std"
"#,
        ),
    ];
    let first = build(&engine, &files, None);
    assert_eq!(first.diagnostics[0].0.path, "std/lib.mbr");
    files[3].1 = "fn value() = 17;";
    let fixed = build(&engine, &files, None);
    assert!(fixed.diagnostics.is_empty(), "{:?}", fixed.diagnostics);
    assert!(fixed.definitions.values().any(|p| p.path == "std/lib.mbr"));
    let report = run_tests(&engine, &files);
    assert_eq!(report.summary, "1/1 tests passed");
    engine.send(Command::Value("kit::read()".into()));
    let Event::Message(value) = next(&engine) else {
        panic!()
    };
    assert!(value.contains("= 17 "), "{value}");
    engine.send(Command::Breakpoints([("std/lib.mbr".into(), 1)].into()));
    build(&engine, &files, Some(Step::Run));
    let frame = paused(&engine);
    assert_eq!(frame.status, "Breakpoint");
    assert_eq!(frame.location.unwrap().path, "std/lib.mbr");
}

#[test]
fn invalid_workspace_is_reported_against_the_root_manifest() {
    let out = build(
        &Engine::new(),
        &[
            ("app/main.mbr", "fn main() {}"),
            ("ember.workspace.toml", "[workspace]\nmembers = 1"),
        ],
        None,
    );
    assert_eq!(out.diagnostics[0].0.path, "ember.workspace.toml");
    assert!(out.build.program.is_none());
}

#[test]
fn value_inspection_and_live_rebuild_do_not_clobber_debug_machine() {
    let engine = Engine::new();
    build(
        &engine,
        &[("main.asm", "mov a,55\nhalt")],
        Some(Step::Pause),
    );
    assert_eq!(paused(&engine).pc, 0);
    build(
        &engine,
        &[("lib.mbr", "struct Pair { x: Uint, name: &Char }")],
        None,
    );
    engine.send(Command::Value("Pair { x: 42, name: \"Alma\" }".into()));
    let Event::Message(result) = next(&engine) else {
        panic!()
    };
    assert!(
        result.contains("x: Uint = 42") && result.contains("Alma"),
        "{result}"
    );
    engine.send(Command::Step(Step::Run));
    let last = paused(&engine);
    assert!(last.finished);
    assert_eq!(last.regs[0].1, 55);
}

#[test]
fn errors_and_limits_remain_recoverable() {
    let engine = Engine::new();
    let bad = build(&engine, &[("bad.emberasm", "nop\ninvalid!")], None);
    assert_eq!(bad.diagnostics[0].0.line, 2);
    assert!(bad.build.program.is_none());
    build(
        &engine,
        &[("lib.mbr", "fn forever(): Uint { loop {} }")],
        None,
    );
    engine.send(Command::Value("forever()".into()));
    let Event::Error(e) = engine
        .events
        .recv_timeout(Duration::from_secs(8))
        .unwrap()
        .1
    else {
        panic!()
    };
    assert!(e.contains("100,000"), "{e}");
    build(&engine, &[("bad.s", "mov a,1\ndiv a,0")], Some(Step::Run));
    assert_eq!(paused(&engine).status, "Division by zero");
}

#[test]
fn inspect_pointer_to_struct_in_caller_and_static() {
    let engine = Engine::new();
    let src = r#"struct Player { name: &Char, hp: Uint, scores: &3 Uint }
static lives: Uint = 3
fn update(player: *Player, damage: Uint): Uint {
    let remaining = player.hp - damage
    let alive = remaining > 0
    player.hp = remaining
    remaining
}
fn turn(p: *Player): Uint {
    let amount = 8
    update(p, amount)
}
fn main() {
    let hero = Player { name: "Alma", hp: 50, scores: [1, 2, 3] }
    let score = turn(&hero)
}"#;
    engine.send(Command::Breakpoints([("main.mbr".into(), 6)].into()));
    let out = build(&engine, &[("main.mbr", src)], Some(Step::Run));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let f = paused(&engine);
    let player = f.stack[0].locals[0].children(&f, 0);
    assert_eq!(player[0].address, f.stack[2].locals[0].address);
    let fields = player[0].children(&f, 0);
    assert!(fields[0].value.contains("Alma"));
    assert_eq!(fields[1].value, "50");
    assert_eq!(fields[2].children(&f, 0)[2].value, "3");
    assert_eq!(f.statics[0].value, "3");
    engine.send(Command::Step(Step::Over));
    let after = paused(&engine);
    assert_eq!(after.word(fields[1].address), 42);
    assert_eq!(f.word(fields[1].address), 50);
}

#[test]
fn generated_breakpoint_maps_back_to_original_and_clock_remains_interruptible() {
    let engine = Engine::new();
    let files = [("main.mbr", "fn main() {\n    loop {}\n}")];
    let out = build(&engine, &files, None);
    let line = out
        .lines
        .iter()
        .enumerate()
        .find(|(i, src)| {
            src.as_ref().is_some_and(|p| p.line == 2)
                && out.build.program.as_ref().unwrap().addresses[*i].is_some()
        })
        .unwrap()
        .0
        + 1;
    engine.send(Command::Breakpoints([("<assembly>".into(), line)].into()));
    build(&engine, &files, Some(Step::Run));
    let stop = paused(&engine);
    assert_eq!(stop.asm_line, Some(line));
    assert_eq!(stop.location.unwrap().line, 2);
    engine.send(Command::Breakpoints(Default::default()));
    engine.send(Command::Speed(1));
    engine.send(Command::Step(Step::Run));
    engine.send(Command::Step(Step::Pause));
    let next = paused(&engine);
    assert_eq!(next.cycles, stop.cycles + 1);
}

#[test]
fn stop_invalidates_queued_frames_and_delayed_loads() {
    let engine = Engine::new();
    build(
        &engine,
        &[("infinite.s", "again: jmp again")],
        Some(Step::Run),
    );
    engine.send(Command::Stop);
    for _ in 0..40 {
        engine.send(Command::Build {
            entry: "stale.s".into(),
            files: [("stale.s".into(), "invalid".into())].into(),
            run: Some(Step::Run),
        });
    }
    engine.send(Command::Stop);
    engine.send(Command::Build {
        entry: "current.s".into(),
        files: [("current.s".into(), "halt".into())].into(),
        run: Some(Step::Run),
    });
    let timeout = std::time::Instant::now() + Duration::from_secs(8);
    let mut built = false;
    loop {
        if let Some(event) = engine.poll() {
            match event {
                Event::Built(o) => {
                    assert_eq!(o.entry, "current.s");
                    built = true;
                }
                Event::Frame(f) => {
                    assert!(built);
                    if f.finished {
                        assert_eq!(f.status, "Program halted");
                        break;
                    }
                }
                Event::Error(err) => panic!("{err}"),
                _ => unreachable!(),
            }
        }
        assert!(std::time::Instant::now() < timeout, "no result");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn welcome_program_drives_real_sdk_peripherals() {
    let engine = Engine::new();
    let mut files = crate::hardware::starter();
    files.insert("main.mbr".into(), crate::project::WELCOME.into());
    engine.send(Command::Build {
        files,
        entry: "main.mbr".into(),
        run: Some(Step::Run),
    });
    let Event::Built(output) = next(&engine) else {
        panic!("expected build")
    };
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let f = paused(&engine);
    assert!(f.finished, "{}", f.status);
    assert_eq!(f.hardware["devices"][2]["regs"]["pins"], 1);
    for (i, ch) in b"Hello, Ember!".iter().enumerate() {
        assert_eq!(f.byte(0xe1010 + i as u32 * 4), *ch);
    }
}

#[test]
fn inspect_compact_enum_array() {
    let engine = Engine::new();
    let src = r#"enum Maybe<T> { None, Some(T) }
static flags: &2 Maybe<Bool> = [Maybe<Bool>::None, Maybe::Some(true)]
fn main() { loop {} }"#;
    let output = build(&engine, &[("main.mbr", src)], Some(Step::Pause));
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let frame = paused(&engine);
    let flags = frame.statics[0].children(&frame, 0);
    assert_eq!(flags[0].value, "None");
    assert_eq!(flags[1].value, "Some");
    assert_eq!(flags[1].children(&frame, 0)[0].value, "true");
}

#[test]
fn runtime_assertion_includes_slice_and_location() {
    let engine = Engine::new();
    let src = r#"fn main() {
  let text = "wrong answer"
  assert(false, text[6..])
}"#;
    let output = build(&engine, &[("main.mbr", src)], Some(Step::Run));
    assert!(output.diagnostics.is_empty(), "{:?}", output.diagnostics);
    let frame = paused(&engine);
    assert!(frame.finished);
    assert!(frame.status.contains("main.mbr:3:"), "{}", frame.status);
    assert!(frame.status.ends_with("Panic: answer"), "{}", frame.status);
}
