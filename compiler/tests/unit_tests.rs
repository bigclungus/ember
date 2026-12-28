use ember_compiler::{compile, run_tests};

#[test]
fn library_cases_resolve_modules_and_isolate_state() {
    let tests = r#"static counter: Uint = 0
@test
fn mutate() {
    counter = 41
    assert(counter == 41, "write")
}
@test fn clean() { assert(counter == 0, "dirty") }
@test fn negative() { assert(false, "wrong value") }
@test fn after() { assert(true, "last") }
"#;
    let r = run_tests(
        "mod vector",
        |path| (path == "/vector.mbr").then(|| tests.into()),
        true,
        Default::default(),
    );
    assert!(r.diagnostics.is_empty(), "{r:?}");
    assert_eq!(r.cases.len(), 4);
    assert_eq!(r.cases[0].name, "vector::mutate");
    assert_eq!(
        r.cases
            .iter()
            .map(|c| c.failure.is_some())
            .collect::<Vec<_>>(),
        [false, false, true, false]
    );
    let err = r.cases[2].failure.as_ref().unwrap();
    assert_eq!(err.at.line, 8);
    assert_eq!(err.file.as_deref(), Some("/vector.mbr"));
    assert!(err.reason.contains("wrong value"));
}
#[test]
fn ordinary_builds_strip_tests_and_imported_cases_are_skipped() {
    let app = "fn main() { panic(\"not a test\") }";
    let src = format!("{app}\n@test fn ok() {{ assert(true,\"ok\") }}");
    let plain = compile(app, |_| None).program.unwrap();
    let built = compile(&src, |_| None).program.unwrap();
    assert_eq!(plain.words, built.words);
    let r = run_tests(&src, |_| None, false, Default::default());
    assert_eq!(r.cases.len(), 1, "{r:?}");
    assert!(r.cases[0].failure.is_none());
    let r = run_tests(
        "use lib::id; fn main() { id(); }",
        |p| (p == "/lib.mbr").then(|| "fn id() {}\n@test fn ignored() { panic() }".into()),
        false,
        Default::default(),
    );
    assert!(r.diagnostics.is_empty() && r.cases.is_empty(), "{r:?}");
}
#[test]
fn test_diagnostics_and_one_evaluation() {
    for (src, reason) in [
        ("@test fn f(n:Uint) {}", "Expected @test"),
        ("@test fn f() { 42 }", "return ()"),
        ("@test fn f() { assert(1, \"a\") }", "Bool"),
        ("@test fn f() { let msg=true; assert(true, msg) }", "&Char"),
    ] {
        let r = run_tests(src, |_| None, true, Default::default());
        assert!(
            r.diagnostics.iter().any(|d| d.reason.contains(reason)),
            "{src}: {r:?}"
        );
    }
    let src = r#"static n:Uint=0
fn bump(): Bool { n = n + 1; true }
@test fn check() { assert(bump(), "side effect"); assert(n == 1, "once") }
@test fn trap() { let n = 0; let ignored = 1 / n; }
@test fn panicCase() { panic("explicit panic") }
@test fn later() { assert(n == 0, "fresh") }"#;
    let r = run_tests(src, |_| None, true, Default::default());
    assert_eq!(
        r.cases
            .iter()
            .map(|c| c.failure.is_some())
            .collect::<Vec<_>>(),
        [false, true, true, false],
        "{r:?}"
    );
}

#[test]
fn annotation_names_arguments_and_targets_are_checked_together() {
    for (source, expected) in [
        ("@notReal fn main() {}", "Unknown annotation @notReal"),
        (
            "mod inner { @notReal(1) struct Thing }",
            "Unknown annotation @notReal",
        ),
        ("@test @typo fn f() {}", "Unknown annotation @typo"),
        (
            "fn main() { @missing let x = 1 }",
            "Unknown annotation @missing",
        ),
        ("@ fn main() {}", "Expected an annotation name"),
        ("@test() fn f() {}", "@test takes no arguments"),
        ("@test @test fn f() {}", "Duplicate @test"),
        ("@invalid struct Foo", "@invalid requires"),
        ("@invalid(0) fn f() {}", "@invalid applies only to a struct"),
        ("@test struct Bad", "@test applies only to a function"),
    ] {
        let report = run_tests(source, |_| None, true, Default::default());
        assert!(
            report
                .diagnostics
                .iter()
                .any(|e| e.reason.contains(expected)),
            "{source}: {report:?}"
        );
    }
    let report = run_tests(
        "mod cases { @invalid(Self { x: 0 }) struct Code { x: Byte } @test fn ok() { assert(sizeOf<Code>() == 1, \"wrong size\") } }",
        |_| None,
        true,
        Default::default(),
    );
    assert!(report.diagnostics.is_empty(), "{report:?}");
    assert_eq!(report.cases.len(), 1);
    assert!(report.cases[0].failure.is_none(), "{report:?}");
}

#[test]
fn runtime_messages_are_lazy_and_use_the_slice_at_the_halt() {
    let report = run_tests(
        r#"
    static calls: Uint = 0
    fn message(): &Char {
      calls = calls + 1
      if calls == 1 { "first" } else { "twice" }
    }
    @test fn success() { assert(true, message()); assert(calls == 0, "eager") }
    @test fn failed() { assert(false, message()) }
    @test fn sub() { let text = "xyzabc"; text[2] = 'A'; panic(text[2..4]) }
    @test fn empty() { let empty = ""; assert(false, empty) }
    @test fn bad() { let msg = "bad"; panic(msg) }
    "#,
        |_| None,
        true,
        Default::default(),
    );
    assert!(report.diagnostics.is_empty(), "{report:?}");
    assert_eq!(report.cases.len(), 5);
    assert!(report.cases[0].failure.is_none(), "{report:?}");
    for (case, msg) in report.cases[1..]
        .iter()
        .zip(["first", "Aa", "Assertion failed", "bad"])
    {
        assert_eq!(
            case.failure.as_ref().unwrap().reason,
            format!("Panic: {msg}")
        );
    }
}

#[test]
fn runtime_messages_reject_overflow_and_limit_reads() {
    let report = run_tests(
        r#"
asm fn raw(address: Uint, count: Uint): &Char { ret }
@test fn invalid() { panic(raw(0xffffffff, 2)) }
@test fn long() { panic(raw(0, 5000)) }
"#,
        |_| None,
        true,
        Default::default(),
    );
    assert!(report.diagnostics.is_empty(), "{report:?}");
    let reason = |i: usize| &report.cases[i].failure.as_ref().unwrap().reason;
    assert_eq!(reason(0), "Panic (invalid message slice)");
    assert!(reason(1).ends_with('…'));
    assert_eq!(reason(1).chars().count(), "Panic: ".len() + 4097);
}

#[test]
fn library_build_checks_local_tests_without_running_or_exporting_them() {
    use ember_compiler::check_library;
    let src = "mod m";
    let module = "fn id<T>(v: T): T = v\n@test fn local() { let n: Bool = id<Uint>(2) }";
    let read = |path: &str| (path == "/m.mbr").then(|| module.to_owned());
    let checked = check_library(src, read);
    let report = run_tests(src, read, true, Default::default());
    let error = checked
        .error
        .as_ref()
        .expect("missed type error in local test");
    assert_eq!(error.file.as_deref(), Some("/m.mbr"));
    assert_eq!(error.at.line, 2);
    assert_eq!(error.reason, report.diagnostics[0].reason);
    let ok = check_library("@test fn failAtRuntime() { panic() }", |_| None);
    assert!(ok.error.is_none(), "{:?}", ok.diagnostics);
    assert!(ok.program.is_none() && ok.assembly.is_none());
    assert!(!ok.analysis.unwrap().functions.contains_key("failAtRuntime"));
    let imported = compile("use lib::id; fn main() { id() }", |path| {
        (path == "/lib.mbr").then(|| "fn id() {}\n@test fn bad() { missing() }".to_owned())
    });
    assert!(imported.error.is_none(), "{:?}", imported.diagnostics);
}

#[test]
fn library_build_preserves_regular_errors_alongside_test_errors() {
    let src = "fn bad<T>(): Uint = true\nmod tests { @test fn verify() { Missing::new() } }";
    let checked = ember_compiler::check_library(src, |_| None);
    for expected in ["Expected Uint", "Missing"] {
        assert!(
            checked
                .diagnostics
                .iter()
                .any(|d| d.reason.contains(expected)),
            "{:?}",
            checked.diagnostics
        );
    }
}
