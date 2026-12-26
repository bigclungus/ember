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
        (
            "@test fn f() { let msg=\"x\"; assert(true, msg) }",
            "literal",
        ),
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
