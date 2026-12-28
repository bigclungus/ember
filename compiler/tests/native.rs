use ember_compiler::compile;
use ember_cpu::{Cpu, EncodedInstruction, Instruction};
use std::{fs, process::Command};

const SOURCE: &str = "@!include(/math)\nfn main(){ *(4000 as *Uint) = id<Uint>(factorial(5)); }";
const MATH: &str =
    "fn id<T>(n:T):T {n}\nfn factorial(n:Uint):Uint { if n <= 1 {1} else {n * factorial(n - 1)} }";

#[test]
fn run_native_image() {
    let b = compile(SOURCE, |path| (path == "/math").then(|| MATH.into()));
    assert!(b.error.is_none(), "{:?}", b.error);
    let p = b.program.unwrap();
    let analysis = b.analysis.unwrap();
    assert!(analysis.functions.contains_key("id<Uint>"));
    assert_eq!(
        ember_asm::assemble(&b.assembly.unwrap()).unwrap().words,
        p.words
    );
    let cpu = execute(p);
    assert_eq!(cpu.memory.read(4000).unwrap(), 120);
}

fn execute(p: ember_asm::Program) -> Cpu {
    let mut cpu = Cpu::configured(p.memory_bytes, p.stack_bytes).unwrap();
    assert!(p.stack_enabled && cpu.enable_stack());
    for (i, word) in p.words.into_iter().enumerate() {
        cpu.memory.write(i as u32 * 4, word).unwrap()
    }
    for _ in 0..1000 {
        if cpu.halted {
            break;
        }
        let word = cpu.memory.read(cpu.pc).unwrap();
        cpu = EncodedInstruction::decode(word)
            .unwrap()
            .execute(&cpu)
            .unwrap();
    }
    assert!(cpu.halted);
    cpu
}

#[test]
fn aggregate_method_returns_directly_into_the_let_binding() {
    let b = compile(
        r#"struct String { chars: &Char, len: Uint }
        impl &Char {
            fn toString(self): String = String { chars: *self, len: (*self).size };
        }
        fn main() {
            let hi = "Hello".toString();
            *(4000 as *Uint) = hi.len;
            *(4004 as *Char) = hi.chars[1];
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let analysis = b.analysis.unwrap();
    let main = &analysis.functions["main"];
    let hi = &analysis.variables[&main.variables[0]];
    // Two words for the borrowed slice, three for the result.
    assert_eq!(main.slots, 5);
    assert_eq!(hi.offset, -20);
    let call = b.nodes[hi.node].children[0];
    assert_eq!(analysis.temps[&call], hi.offset);
    let asm = b.assembly.unwrap();
    let caller = asm
        .split_once("fn_main:")
        .unwrap()
        .1
        .split_once("; end fn main")
        .unwrap()
        .0;
    assert!(caller.contains("sub e, 20"));
    assert!(
        !caller.contains("push d"),
        "unexpected aggregate copy: {caller}"
    );
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 5);
    assert_eq!(cpu.memory.read(4004).unwrap(), u32::from(b'e'));
}

#[test]
fn indirect_aggregate_returns_keep_shadowed_locals_distinct() {
    let b = compile(
        "fn pair(x:Uint): (Uint, Uint) = (x, x+1);
        fn main() {
            let f: (Uint) -> (Uint, Uint) = pair;
            let p = f(20);
            let old = &p;
            let p = f(p.0 + 1);
            *(4000 as *Uint) = (*old).0 + p.1;
        }",
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(b.analysis.unwrap().functions["main"].slots, 6);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn cli_project_artifacts_and_errors() {
    let path = std::env::temp_dir().join(format!("ember-test-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    fs::write(path.join("math"), MATH).unwrap();
    fs::write(path.join("demo.ember"), SOURCE).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_emberc"))
            .current_dir(&path)
            .arg("demo.ember")
            .args(args)
            .output()
            .unwrap()
    };
    let output = invoke(&[]);
    assert!(
        output.status.success(),
        "{:?}",
        String::from_utf8_lossy(&output.stderr)
    );
    let program = fs::read(path.join("demo.bin")).unwrap();
    let out = invoke(&["--emit", "asm", "-o", "-"]);
    let p = ember_asm::assemble(&String::from_utf8(out.stdout).unwrap()).unwrap();
    assert_eq!(
        program,
        p.words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>()
    );
    let json: serde_json::Value =
        serde_json::from_slice(&invoke(&["--emit", "json", "-o", "-"]).stdout).unwrap();
    assert_eq!(json["origins"][0]["file"], "/math");
    assert_eq!(json["program"]["words"], serde_json::json!(p.words));
    fs::write(path.join("math"), "\nfn error(){ missing(); }").unwrap();
    let bad = invoke(&[]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("/math:2:"));
    assert_eq!(fs::read(path.join("demo.bin")).unwrap(), program);
    fs::remove_dir_all(&path).unwrap();
}
#[test]
fn aliases_share_methods_across_a_library_boundary() {
    let lib = "mod data { typealias IntMap<V> = Map<Int, V>; struct Map<K,V> { key: K, value: V }
        impl<V> IntMap<V> { fn get(self): V = self.value; }
        impl<K> Map<K, Uint> { fn add(self,n:Uint) { self.value = self.value+n; } } }
        export data::{Map,IntMap};";
    let program = "use lib::{IntMap, Map};
        fn main() {
            let m:Map<Int,Uint> = IntMap {key:0,value:41};
            m.add(1);
            *(4000 as *Uint) = IntMap<Uint>::get(m);
        }";
    let b = compile(program, |path| (path == "/lib.mbr").then(|| lib.into()));
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn cli_reports_all_diagnostics_and_preserves_previous_output() {
    let root = std::env::temp_dir().join(format!("ember-errors-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(
        root.join("main.mbr"),
        "mod part;\nfn main(){first(); second();}",
    )
    .unwrap();
    fs::write(root.join("part.mbr"), "fn f(){missing();}").unwrap();
    fs::write(root.join("main.bin"), "previous").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_emberc"))
        .arg(root.join("main.mbr"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    let errors = String::from_utf8(out.stderr).unwrap();
    assert_eq!(errors.lines().count(), 3, "{errors}");
    assert!(
        errors.contains("main.mbr:2:11: Unknown function first"),
        "{errors}"
    );
    assert!(
        errors.contains("main.mbr:2:20: Unknown function second"),
        "{errors}"
    );
    assert!(
        errors.contains("part.mbr:1:8: Unknown function part::missing"),
        "{errors}"
    );
    assert_eq!(fs::read(root.join("main.bin")).unwrap(), b"previous");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn receiver_and_method_parameters_specialize_independently() {
    let b = compile(
        r#"
struct Something {}
impl Something {
    fn doThing<T>(): Uint = sizeOf<T>()
    fn identity<U>(x: U): U = x
}
fn Something::standalone<T>(): Uint = Self::doThing<T>()

struct Vector<T> { item: T }
impl<T> Vector<T> {
    inline fn map<U>(self, f: (T) -> U): Vector<U> = Vector<U> {item: f(self.item)}
    fn get(self): T = self.item
    fn new<U>(x: T, unused: U): Self = Self { item: x }
}
fn Vector<T>::pick<U>(self, other: U): U = other
fn main() {
    let a = Something::doThing<Uint>()
    let b = Something::standalone<Byte>()
    let f: (Uint) -> Uint = Something::identity
    let v = Vector::new<Bool>(f(35), true)
    let extra = 2
    let w = v.map<Uint> { it + extra }
    let z = (&w).map { it as Byte }
    let x = Vector<Byte>::pick<Uint>(z, z.get() as Uint)
    *(4000 as *Uint) = x + a + b
}
"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let a = b.analysis.unwrap();
    for name in [
        "Something::doThing<Uint>",
        "Something::doThing<Byte>",
        "Something::identity<Uint>",
        "Vector<Uint>::new<Bool>",
        "Vector<Uint>::map<Uint>",
        "Vector<Uint>::map<Byte>",
        "Vector<Byte>::pick<Uint>",
    ] {
        assert!(a.functions.contains_key(name), "{name}");
    }
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn method_type_parameters_are_local_and_have_their_own_arity() {
    for (src, msg) in [
        (
            "struct A<T> impl<T> A<T>{fn f<T>(){}} fn main(){}",
            "Duplicate type parameter T",
        ),
        (
            "struct A{} impl A{fn f<T>(){} fn g(x:T){} } fn main(){}",
            "Expected a type, found T",
        ),
        (
            "struct A{} impl A{fn f<T>(){}} fn main(){A::f()}",
            "A::f<T>",
        ),
        (
            "struct A{} impl A{fn f<T>(){}} fn main(){A::f<Uint,Byte>()}",
            "expects 1 method type argument",
        ),
        (
            "struct A<T>{x:T} fn A<T>::f<U>(self){} fn main(){let a=A{x:1}; a.f<Byte,Uint>()}",
            "expects 1 method type argument",
        ),
        (
            "struct A<T>{x:T} fn A<T>::f(self){} fn main(){let a=A{x:1}; a.f<Byte>()}",
            "not a generic method",
        ),
        (
            "struct A<T>{x:T} fn A<T>::f<U>(self){} fn main(){let a=A{x:1}; a.f()}",
            "A<T>::f<U>",
        ),
    ] {
        let err = compile(src, |_| None)
            .error
            .unwrap_or_else(|| panic!("accepted {src}"));
        assert!(err.reason.contains(msg), "{src} => {err}");
    }
}

#[test]
fn typed_methods_with_caller_storage() {
    let build = compile(include_str!("../../examples/vec.ember"), |_| None);
    assert!(build.error.is_none(), "{:?}", build.error);
    let p = build.program.unwrap();
    assert!(!p.symbols.contains_key("__HEAP"));
    let cpu = execute(p);
    assert_eq!(
        cpu.memory.read(4000).unwrap(),
        u16::from_le_bytes(*b"ok") as u32
    );
}

#[test]
fn shared_dependency_is_read_once_per_build() {
    let main =
        "@!include(/std/string)\n@!include(/std/mem)\nfn main(){ *(4000 as *Uint) = string(); }";
    for value in [11, 42] {
        let mut reads = Vec::new();
        let build = compile(main, |path| {
            reads.push(path.to_owned());
            match path {
                "/std/string" => Some("@!include(/std/mem)\nfn string():Uint { mem() }".into()),
                "/std/mem" => Some(format!("fn mem():Uint {{ {value} }}")),
                _ => None,
            }
        });
        assert!(build.error.is_none(), "{:?}", build.error);
        assert_eq!(reads, ["/std/string", "/std/mem"]);
        let cpu = execute(build.program.unwrap());
        assert_eq!(cpu.memory.read(4000).unwrap(), value);
    }
}

#[test]
fn only_file_scope_can_request_an_include() {
    for (prefix, suffix) in [
        ("fn main() {", "}"),
        ("fn main() { loop {", "} }"),
        ("fn main(", ") {}"),
        ("fn main()", "{}"),
        ("struct S {", "}"),
        ("enum E {", "a }"),
        ("struct S\nimpl S {", "}"),
        ("static x: Uint =", "1;"),
        ("struct S { field: [Uint;", "4] }"),
    ] {
        let source = format!("{prefix}\n  @!include(/snippet)\n{suffix}");
        let build = compile(&source, |_| {
            panic!("misplaced include must not read a file")
        });
        let error = build.error.unwrap();
        assert!(error.reason.contains("top level"), "{source}: {error}");
        assert_eq!(error.file.as_deref(), Some("/main"));
        assert_eq!(error.at.start, source.find('@').unwrap());
        assert!(build.included.is_empty());
    }
}

#[test]
fn function_comments_preserve_addresses_and_map_to_declarations() {
    let source = r#"
fn on_press() {}
asm fn identity(n: Uint): Uint { ret }
fn id<T>(x: T): T { x }
fn main() { let x = id<Uint>(identity(42)); }"#;
    let build = compile(source, |_| None);
    assert!(build.error.is_none(), "{:?}", build.error);
    let program = build.program.unwrap();
    let rows: Vec<_> = build.assembly.as_ref().unwrap().lines().collect();
    assert_eq!(rows.len(), build.lines.len());
    assert_eq!(rows.len(), program.addresses.len());
    assert!(!rows.iter().any(|row| row.contains("interrupt wrapper")));
    assert!(rows.contains(&"; === asm fn identity(n: Uint): Uint ==="));
    assert!(rows.contains(&"; === fn id<Uint>(x: Uint): Uint ==="));
    for (name, f) in build.analysis.unwrap().functions {
        let label = format!("{}:", f.label);
        let start = rows.iter().position(|r| *r == label).unwrap() - 1;
        let end = rows
            .iter()
            .position(|r| *r == format!("; end fn {name}"))
            .unwrap();
        assert!(rows[start].contains(&format!("fn {name}(")));
        for i in [start, end] {
            assert_eq!(build.lines[i], f.node);
            assert!(program.addresses[i].is_none());
        }
        let code = program.addresses[start..end]
            .iter()
            .flatten()
            .map(|r| r.start);
        assert!(code.eq((f.entry..f.end).step_by(4)), "{name}");
    }
    let plain = rows
        .into_iter()
        .filter(|r| !r.starts_with(';'))
        .collect::<Vec<_>>()
        .join("\n");
    let stripped = ember_asm::assemble(&plain).unwrap();
    assert_eq!(stripped.words, program.words);
    assert_eq!(stripped.symbols, program.symbols);
}

#[test]
fn infer_across_nested_calls_and_record_fields() {
    let source = r#"
        fn id<T>(x:T):T {x}
        fn pick<T>(a:T, b:T):T {a}
        fn make<T>():T {0}
        struct Cell<T>{ item:T }
        fn main(){
            let x:Byte = 5;
            let a=pick(1,id(x));
            let b=pick(id(2),id(x));
            let c=pick(make(),id(x));
            let d=pick(Cell { item:3 },Cell { item:x });
            let e=pick([4,4],[x,x]);
            let f=pick(&[x,x],&[3,4]);
            *(4000 as *Uint)=(a as Uint)+(b as Uint)+(c as Uint) +
              (d.item as Uint)+(e[0] as Uint)+((*f)[0] as Uint);
        }"#;
    let build = compile(source, |_| None);
    assert!(build.error.is_none(), "{:?}", build.error);
    let a = build.analysis.unwrap();
    assert_eq!(a.functions["pick<Byte>"].sites.len(), 3);
    assert!(a.functions.contains_key("pick<Cell<Byte>>"));
    assert!(a.functions.contains_key("pick<&2 Byte>"));
    let cpu = execute(build.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 15);
}

#[test]
fn inferred_calls_preserve_recursion_and_binding_shadowing() {
    let source = r#"
        fn sum<T>(n:T):T { if n == 0 { 0 } else { n + sum(n - 1) } }
        fn main(){
            let value = sum(5);
            let sum = { x:Uint -> x + 1 };
            *(4000 as *Uint) = sum(value);
        }"#;
    let build = compile(source, |_| None);
    assert!(build.error.is_none(), "{:?}", build.error);
    assert_eq!(
        build.analysis.unwrap().functions["sum<Uint>"].sites.len(),
        2
    );
    assert_eq!(
        execute(build.program.unwrap()).memory.read(4000).unwrap(),
        16
    );
}

#[test]
fn nested_sequence_types_keep_their_layout_and_address_semantics() {
    let source = r#"
        fn head<T>(s: &T): T { s[0] }
        fn main() {
            let matrix: &3 &4 Uint = [[1,2,3,4];3];
            let rows: & &4 Uint = matrix[..];
            let p: *& &4 Uint = &rows;
            let item: *Uint = &matrix[0][3];
            *item = 42;
            let names: &2 &Char = ["hello","world"];
            let words: &&Char = names[..];
            let ok = head(words)[0] == 'h' && words[1][0] == 'w';
            *(4000 as *Uint) = head(*p)[3];
            *(4004 as *Uint) = sizeOf<&3 &4 Uint>() + sizeOf<& &4 Uint>();
            *(4008 as *Uint) = sizeOf<&2 &Char>() + (ok as Uint);
        }"#;
    let build = compile(source, |_| None);
    assert!(build.error.is_none(), "{:?}", build.error);
    let a = build.analysis.unwrap();
    assert!(a.functions.contains_key("head<&4 Uint>"));
    assert!(a.functions.contains_key("head<&Char>"));
    let cpu = execute(build.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 42);
    assert_eq!(cpu.memory.read(4004).unwrap(), 56);
    assert_eq!(cpu.memory.read(4008).unwrap(), 17);
}

#[test]
fn library_check_accepts_static_callbacks_without_an_entry_point() {
    let src = "static inc:(Uint)->Uint={it+1}; fn answer():Uint{inc(41)}";
    let checked = ember_compiler::check_library(src, |_| None);
    assert!(checked.error.is_none(), "{:?}", checked.error);
    assert!(checked.program.is_none());
    let b = compile(
        "use lib::answer; fn main(){*(4000 as *Uint)=answer();}",
        |path| (path == "/lib.mbr").then(|| src.into()),
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn cli_module_and_library_roots() {
    let dir = std::env::temp_dir().join(format!("ember-module-test-{}", std::process::id()));
    fs::create_dir_all(dir.join("outer/inner")).unwrap();
    fs::write(
        dir.join("lib.mbr"),
        "mod outer {mod inner;} export outer::inner::value;",
    )
    .unwrap();
    fs::write(dir.join("outer/inner/mod.ember"), "fn value():Uint{42}").unwrap();
    fs::write(
        dir.join("main.ember"),
        "use ::lib::value; fn main(){let v=::value();}",
    )
    .unwrap();
    let check = |name: &str| {
        Command::new(env!("CARGO_BIN_EXE_emberc"))
            .arg("--check")
            .arg(dir.join(name))
            .output()
            .unwrap()
    };
    for entry in ["main.ember", "lib.mbr"] {
        let out = check(entry);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fs::write(dir.join("outer/inner/mod.ember"), "// test\nio x:Lamp;").unwrap();
    let out = check("lib.mbr");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("mod.ember:2:1: The io declaration was removed")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn newline_program() {
    let s = r#"
mod math
use math::answer
typealias Count = Uint
static base: Count = 30
impl Uint {
    infix fn plus(self, n: Uint) = *self + n
}
fn visit(f: (Uint)->()) { f(1) }
fn write(n: Count) {
    let p = 4000 as *Count
    *p = n
}
fn main() {
    let a = [base; 4]
    let n = a[0] plus
        answer()
    visit { write(it) }
    write(n)
}"#;
    let b = compile(s, |p| {
        (p == "/math.mbr").then(|| "fn answer(): Uint = 3 * 4".into())
    });
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 42);
}

#[test]
fn newline_tail_vs_discard() {
    for (expr, ok) in [("f()", false), ("f();", true), ("f()\n()", true)] {
        let b = compile(&format!("fn f() = 1\nfn main(): () {{\n{expr}\n}}"), |_| {
            None
        });
        assert_eq!(b.error.is_none(), ok, "{expr} {:?}", b.diagnostics);
    }
}

#[test]
fn newline_return_and_loop() {
    let b = compile(
        r#"fn run(): Uint {
        let x = 0
        loop {
            x = x +
                1
            if x < 2 { continue }
            break
        }
        return x
    }
    fn main() {
        *(4000 as *Uint) = run()
        return
    }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 2);
}

#[test]
fn newline_continuation() {
    let src = r#"impl Uint {
        infix fn minus(self, n: Uint) = *self - n
    }
    fn seven(): Uint {
        return \
            10 - 3
    }
    fn main() {
        let separate = 10
            - 3;
        let explicit = 10 \
            - 3
        let implicit = 10 -
            3
        let named = 10 minus
            3
        let continued = 10 \
            minus 3
        let words = [seven(); 8]
        *(4000 as *Uint) = separate
        *(4004 as *Uint) = explicit
        *(4008 as *Uint) = implicit
        *(4012 as *Uint) = named
        *(4016 as *Uint) = continued
        *(4020 as *Uint) = words[7]
    }"#;
    for text in [src.to_owned(), src.replace('\n', "\r\n")] {
        let b = compile(&text, |_| None);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
        let cpu = execute(b.program.unwrap());
        assert_eq!(cpu.memory.read(4000).unwrap(), 10);
        for addr in (4004..=4020).step_by(4) {
            assert_eq!(cpu.memory.read(addr).unwrap(), 7);
        }
    }
}

#[test]
fn newline_boundaries_preserve_locations() {
    let b = compile("fn main(){\n let n = 10 \\\n  - missing\n}", |_| None);
    let err = b.error.unwrap();
    assert_eq!((err.at.line, err.at.col), (3, 5));
    assert!(err.reason.contains("missing"), "{err}");
    for source in [
        "fn main(){ let n = 10 \\ - 3 }",
        "fn main(){ let n = 10\n + 3 }",
        "fn main(){ let a = [0: 8] }",
        "fn main(){ let a = 10 \\\n\n + 3 }",
    ] {
        assert!(compile(source, |_| None).error.is_some(), "{source}");
    }
}

#[test]
fn newline_file_directives_between_complete_declarations() {
    let src = r#"
@!repo(ext, https://github.com/example/code.git)
mod math
@!include(/types)
use math::{
    answer,
}
@!include(/functions)
fn result(): Count = answer() +
    offset()
@!include(/write)
fn main() {
    let value = result()
    let n = value
    ::write(n)
}"#;
    let b = compile(src, |path| {
        Some(
            match path {
                "/math.mbr" => "mod inner { fn answer() = 40 }\nexport inner::answer",
                "/types" => "typealias Count =\n  Uint",
                "/functions" => "fn offset() = 2",
                "/write" => "fn write(n:Count) { *(4000 as *Count) = n }",
                _ => return None,
            }
            .into(),
        )
    });
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn newline_qualified_calls_and_inline_modules() {
    let src = r#"mod a { fn get() = 17 } mod b { fn get() = 25 }
fn main() {
    let n = ::a::
        get()
    *(4000 as *Uint) = n +
        b::
        get()
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn newline_incomplete_declarations_cannot_include() {
    for prefix in [
        "fn f() = 1 +",
        "static x: Uint =",
        "typealias T =",
        "use math::",
        "fn f() = 1 \\",
    ] {
        let src = format!("{prefix}\n@!include(/bad)\nfn main() {{}}");
        let b = compile(&src, |_| panic!("misplaced include should not load"));
        assert!(b.error.unwrap().reason.contains("top level"), "{prefix}");
    }
}

#[test]
fn inline_loop_captures_and_returns_to_lexical_targets() {
    let source = r#"@!memory(512 KiB)
@!stack(32 KiB)
inline fn foreach(count: Uint, action: (Uint) -> ()) {
  let i = 0
  while i < count {
    action(i)
    i = i + 1
  }
}
fn sum(): Uint {
  let n = 0
  foreach(10) {
    if it == 2 { return@foreach }
    if it == 6 { return n }
    n = n + it
  }
  999
}
fn main() { *(4000 as *Uint) = sum(); }"#;
    let b = compile(source, |_| None);
    assert!(b.error.is_none(), "{:?}", b.error);
    let asm = b.assembly.unwrap();
    assert!(
        !asm.contains("call fn_foreach") && !asm.contains("__lambda_") && !asm.contains("__invoke")
    );
    let p = b.program.unwrap();
    assert_eq!((p.memory_bytes, p.stack_bytes), (524288, 32768));
    assert_eq!(execute(p).memory.read(4000).unwrap(), 13);
}

#[test]
fn inline_forwarding_and_pointers() {
    let src = r#"
        static count:Uint=0;
        fn next():Uint { count=count+1; count }
        inline fn twice(x:Uint):Uint=x+x;
        inline fn apply<T>(x:T, action:(T)->T):T=action(x);
        inline fn forward(x:Uint, action:(Uint)->Uint):Uint=apply(x,action);
        inline fn store(noinline f:(Uint)->Uint):(Uint)->Uint=f;
        fn indirect(g:(Uint)->Uint):Uint = apply(5,g);
        fn main(){
            let value=10;
            let result=forward(twice(next())) { it + value };
            let f=store(twice);
            *(4000 as *Uint)=result + indirect(f) + count;
        }"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.error);
    let asm = b.assembly.unwrap();
    assert!(asm.contains("fn_twice:") && asm.contains("call __invoke"));
    assert!(!asm.contains("call fn_twice") && !asm.contains("__lambda_"));
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 23);
}

#[test]
fn inline_methods_preserve_captures_and_shadowing() {
    let src = r#"
    struct Box<T> { item:T }
    impl<T> Box<T> {
        inline fn visit(self,action:(T)->()) {action(self.item);}
    }
    inline fn once(body:()->()){body();}
    fn main(){
        let b=Box<Uint>{item:7};
        let sum=0;
        b.visit {
           let v=it;
           once { sum=sum+v; }
           once { let v=2; sum=sum+v; }
        }
        b.visit { sum=sum+it; }
        *(4000 as *Uint)=sum;
    }"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 16);
}

#[test]
fn inline_asm_rewrites_labels_and_returns() {
    let src = r#"inline asm fn last(a:Uint,b:Uint,c:Uint,d:Uint):Uint {
        mov a, [sp + 4]
        jmp done
        done: ret
    }
    fn main(){*(4000 as *Uint)=last(0,0,0,10)+last(1,1,1,32);}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(!b.assembly.unwrap().contains("call fn_last"));
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn inline_diagnostics() {
    for (src, err) in [
        (
            "inline fn bad(f:()->Uint):()->Uint=f; fn main(){}",
            "cannot escape",
        ),
        (
            "inline fn bad(f:()->Uint){let saved=f;} fn main(){}",
            "cannot escape",
        ),
        ("inline fn bad(noinline f:Uint){} fn main(){}", "noinline"),
        (
            "inline fn run(noinline f:()->Uint)=f(); fn main(){let a=1; run {a};}",
            "cannot capture",
        ),
        (
            "inline fn a(){b();} inline fn b(){a();} fn main(){}",
            "Recursive inline",
        ),
        (
            "inline fn run(f:()->()){f();} fn main(){run {return@wrong;}}",
            "return@wrong",
        ),
        (
            "inline fn run(f:()->()){f();} fn main(){loop{run {break;}}}",
            "outside a loop",
        ),
        (
            "inline fn run(f:()->()){f();} fn store(f:()->()){} inline fn bad(f:()->()){store(f);} fn main(){}",
            "cannot escape",
        ),
    ] {
        let b = compile(src, |_| None);
        assert!(
            b.error.as_ref().is_some_and(|d| d.reason.contains(err)),
            "{src}: {:?}",
            b.error
        );
    }
}

#[test]
fn target_limits_and_layout() {
    use ember_compiler::{Target, compile_for};
    let target = Target {
        memory: Some(8192),
        stack: Some(1024),
    };
    for (src, reason) in [
        ("@!memory(16 KiB)\nfn main(){}", "target limit"),
        ("@!stack(2 KiB)\nfn main(){}", "target limit"),
        (
            "@!memory(128)\n@!stack(120)\nfn main(){}",
            "exceeds available memory",
        ),
        ("@!stack(8)\nfn main(){let x=1;}", "Frame needs"),
        ("@!stack(9)\nfn main(){}", "aligned"),
        ("@!memory(1 KiB)\n@!memory(1 KiB)\nfn main(){}", "Duplicate"),
        ("fn main(){\n@!stack(8)\n}", "top level"),
    ] {
        let b = compile_for(src, |_| None, target);
        assert!(
            b.program.is_none() && b.error.as_ref().is_some_and(|e| e.reason.contains(reason)),
            "{src}: {:?}",
            b.error
        );
    }
    let p = compile_for("fn main(){}", |_| None, target)
        .program
        .unwrap();
    assert_eq!((p.memory_bytes, p.stack_bytes), (8192, 1024));
}

#[test]
fn scalar_switch_compares_full_words_and_preserves_mutable_bindings() {
    let b = compile(
        r#"fn classify(code: Uint): Uint {
            switch code {
                0xFFFFFFFF -> 1,
                0x100000 -> 2,
                0b100 -> 3,
                _ -> 4,
            }
        }
        fn signed(n: Int): Uint {
            switch n { -2147483648 -> 5, -1 -> 6, 2147483647 -> 7, _ -> 0 }
        }
        fn main() {
            *(4000 as *Uint) = classify(4294967295)
            *(4004 as *Uint) = classify(1048576)
            *(4008 as *Uint) = classify(4)
            *(4012 as *Uint) = classify(0)
            *(4016 as *Uint) = signed(-2147483648)
            *(4020 as *Uint) = signed(-1)
            *(4024 as *Uint) = signed(2147483647)
            let key: Byte = 255
            switch key { 255 -> { key = 8 } _ -> {} }
            *(4028 as *Uint) = key as Uint
            let c = '\n'
            *(4032 as *Uint) = switch c { 'a' -> 0, '\n' -> 9, _ -> 1 }
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    for i in 0..9 {
        assert_eq!(cpu.memory.read(4000 + 4 * i).unwrap(), i + 1);
    }
}

#[test]
fn inline_critical_section_can_return_unit() {
    let b = compile(
        r#"asm fn _get_s_disable_interrupts(): Uint {
    mov a, s
    disableint
    ret
}
asm fn _set_s(bits: Uint) {
    mov s, a
    ret
}
inline fn critical_section<T>(action: () -> T): T {
    let s = _get_s_disable_interrupts()
    let ret = action()
    _set_s(s)
    ret
}
fn main() {
    asm { enableint }
    let value = 40
    let result: () = critical_section<()> {
        value = value + 1
        *(4000 as *Uint) = asm -> a { mov a, s } & 4
    }
    *(4004 as *Uint) = asm -> a { mov a, s } & 4
    critical_section { value = value + 1 }
    *(4008 as *Uint) = critical_section { value }
    *(4012 as *Uint) = sizeOf<()>()
    result
}"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    for (addr, expected) in [(4000, 0), (4004, 4), (4008, 42), (4012, 0)] {
        assert_eq!(cpu.memory.read(addr), Ok(expected));
    }
}

#[test]
fn switch_on_enum_receiver_narrows_self() {
    let b = compile(
        r#"enum Interrupt { Hardware(Uint), Software(Uint) }
impl Interrupt {
    fn vector(self): Uint = switch self {
        Interrupt::Hardware -> self.0,
        Interrupt::Software -> self.0,
    }
}
fn main() {
    let hw = Interrupt::Hardware(1)
    let sw = Interrupt::Software(255)
    *(4000 as *Uint) = hw.vector()
    *(4004 as *Uint) = sw.vector()
}"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 1);
    assert_eq!(cpu.memory.read(4004).unwrap(), 255);
}

#[test]
fn unit_pointer_callback_round_trip() {
    let b = compile(
        r#"struct InterruptHandler {
    handler: (*()) -> (),
    context: *(),
}

fn increment(context: *()) {
    let counter = context as *Uint
    *counter = *counter + 1
}

fn main() {
    let count = 41
    let entry = InterruptHandler { handler: increment, context: &count as *() }
    let invoke = entry.handler
    invoke(entry.context)
    *(4000 as *Uint) = count
    *(4004 as *Uint) = sizeOf<*()>()
}"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 42);
    assert_eq!(cpu.memory.read(4004).unwrap(), 4);
}

#[test]
fn repository_aliases_are_fallbacks_in_child_modules_only_for_unqualified_paths() {
    let app = r#"!@repo(std, https://github.com/example/stdlib.git)
mod std { fn answer() = 1; }
mod keyboard;
mod sibling {
    mod std { fn answer() = 2; }
    fn local() = std::answer();
}
fn main() {
    *(4000 as *Uint) = keyboard::run() + sibling::local()
}"#;
    let b = compile(app, |p| {
        Some(
            match p {
                "/keyboard.mbr" => {
                    "use std::answer; fn run() = answer() + std::answer() + ::std::answer();"
                }
                "https://github.com/example/stdlib.git#/lib.mbr" => {
                    "fn answer() = ::data::value(); mod data { fn value() = 20; }"
                }
                _ => return None,
            }
            .into(),
        )
    });
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 43);
}

#[test]
fn dependencies_resolve_their_own_repository_aliases() {
    let app = r#"!@repo(a, https://github.com/example/a.git)
!@repo(data, https://github.com/example/first.git)
fn main() { *(4000 as *Uint) = data::value() + a::get() }"#;
    let b = compile(app, |p| {
        Some(match p {
        "https://github.com/example/a.git#/lib.mbr" =>
            "!@repo(data, https://github.com/example/second.git)\nmod inner { use data::value; fn get() = value(); } export inner::get;",
        "https://github.com/example/first.git#/lib.mbr" => "fn value() = 9;",
        "https://github.com/example/second.git#/lib.mbr" => "fn value() = 33;",
        _ => return None,
    }.into())
    });
    assert!(b.error.is_none(), "{:?}", b.error);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn word_bits_and_layout() {
    let b = compile(
        r#"
        typealias Flags = Word
        static bits: Word = 0x80000001
        fn id<T>(x: T): T = x
        impl Word {
            fn masked(self): Word = *self & 255
        }
        fn main() {
            let arr: &2 Word = [bits, 0xFFFFFFFF]
            let slice: &Word = arr[..]
            let out = 4000 as *Word
            out[0] = (id<Word>(slice[0]) >> 1) | (1 << 4)
            out[1] = (slice[1] as Int) as Word
            let flags: Flags = slice[0] ^ 1
            out[2] = switch flags { 0x80000000 -> flags >> 31, _ -> 0 }
            if flags != bits && 1 == bits.masked() {
                out[3] = sizeOf<Word>() as Word
            }
        }
    "#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 0x40000010);
    assert_eq!(cpu.memory.read(4004).unwrap(), 0xffffffff);
    assert_eq!(cpu.memory.read(4008).unwrap(), 1);
    assert_eq!(cpu.memory.read(4012).unwrap(), 4);
}

#[test]
fn word_casts_emit_no_instructions() {
    let image = |expr: &str| {
        let src = format!(
            "fn f(x: Uint): Uint {{ {expr} }} fn main() {{ *(4000 as *Uint) = f(0x80000001); }}"
        );
        compile(&src, |_| None).program.unwrap().words
    };
    assert_eq!(image("x"), image("x as Word as Int as Word as Uint"));
}

#[test]
fn byte_and_bool_widen_to_word() {
    let b = compile(
        r#"
        static enabled: Word = true as Word
        static mask: Word = 0xFF as Byte as Word
        fn widen(b: Byte, flag: Bool): Word = (b as Word) | ((flag as Word) << 8)
        fn main() {
            let out = 4000 as *Word
            out[0] = enabled
            out[1] = mask
            out[2] = widen(255, false)
            out[3] = widen(128, true)
        }
    "#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 1);
    assert_eq!(cpu.memory.read(4004).unwrap(), 255);
    assert_eq!(cpu.memory.read(4008).unwrap(), 0xff);
    assert_eq!(cpu.memory.read(4012).unwrap(), 0x180);
}

#[test]
fn word_casts_take_the_low_byte_or_test_all_bits() {
    let b = compile(
        r#"
        static low: Byte = 0xABCD1234 as Word as Byte
        static high: Bool = 0x80000000 as Word as Bool
        fn main() {
            let out = 4000 as *Word
            out[0] = low as Word
            out[1] = high as Word
            let bits: Word = 0x80000100
            out[2] = bits as Byte as Word
            out[3] = bits as Bool as Word
            out[4] = (bits & 255) as Bool as Word
            out[5] = (bits | 255) as Byte as Word
        }
    "#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 0x34);
    assert_eq!(cpu.memory.read(4004).unwrap(), 1);
    assert_eq!(cpu.memory.read(4008).unwrap(), 0);
    assert_eq!(cpu.memory.read(4012).unwrap(), 1);
    assert_eq!(cpu.memory.read(4016).unwrap(), 0);
    assert_eq!(cpu.memory.read(4020).unwrap(), 255);
}

#[test]
fn word_is_not_numeric() {
    for stmt in [
        "let x: Word = n",
        "let x: Word = true",
        "let x: Word = 255 as Byte",
        "let x: Uint = w",
        "let x: Byte = w",
        "let x: Bool = w",
        "let x: Int = w",
        "let x = w + 1",
        "let x = 1 - w",
        "let x = w * w",
        "let x = w / w",
        "let x = w % 2",
        "let x = -w",
        "let x = w < w",
        "let x = w >= 0",
        "let x = w == n",
        "let x = w & n",
        "let x = n | w",
        "let x = w << w",
        "let x = w as *Word",
        "let x = (4000 as *Word)[w]",
    ] {
        let src = format!("fn main() {{ let w: Word = 1; let n = 1; {stmt}; }}");
        assert!(compile(&src, |_| None).error.is_some(), "accepted {stmt}");
    }
}

#[test]
fn static_pointer_is_resolved_in_the_image_before_main() {
    let b = compile(
        r#"
        static ptr: *Uint = &myStatic
        static myStatic: Uint = 42
        static indirect: **Uint = &ptr
        fn main() {
            **indirect = 73
            *(4000 as *Uint) = myStatic
        }
    "#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let p = b.program.unwrap();
    let address = |name: &str| {
        p.symbols[&b.analysis.as_ref().unwrap().global_labels[name].to_ascii_uppercase()]
    };
    assert_eq!(p.words[address("ptr") as usize / 4], address("myStatic"));
    assert_eq!(p.words[address("indirect") as usize / 4], address("ptr"));
    assert_eq!(execute(p).memory.read(4000).unwrap(), 73);
}

#[test]
fn asm_static_operands_use_the_definition_scope() {
    let b = compile(
        r#"
mod device {
    asm fn address(): *Uint {
        mov a, counter
        ret
    }
    inline fn read(): Uint = asm -> a { mov a, [counter] }
    static counter: Uint = 42
}
use device::counter as imported
static counter: Uint = 7
static a: Uint = 11
static flag: Byte = 0
asm fn store(n: Uint) {
    mov [imported], a
    mov byte [flag], a
    ret
}
fn main() {
    *(4000 as *Uint) = device::read()
    store(55)
    *(4004 as *Uint) = *device::address()
    *(4008 as *Uint) = asm -> a { mov a, [device::counter] }
    *(4012 as *Uint) = asm -> a { mov a, [counter] }
    *(4016 as *Uint) = asm -> a { mov a, byte [flag] }
    *(4020 as *Uint) = asm -> a { mov a, [::a] }
}
"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    for (i, value) in [42, 55, 55, 7, 55, 11].into_iter().enumerate() {
        assert_eq!(cpu.memory.read(4000 + i as u32 * 4).unwrap(), value);
    }
}

#[test]
fn generic_copy_accepts_unit_pointers_without_accessing_their_targets() {
    // The unit pointers are misaligned and one is outside memory. A load
    // or store through either would fault. The same loop must copy words.
    let b = compile(
        r#"fn copy<T>(src: *T, dest: *T, n: Uint) {
  let i = 0
  while i < n {
    dest[i] = src[i]
    i = i + 1
  }
}

fn main() {
  let p = 1 as *()
  let q = 0xffffffff as *()
  *p = ()
  let value: () = *p
  copy(p, q, 3)
  assert(p + 1 == p && p - 1 == p, "unit stride")
  assert(&q[9] == q, "unit index")
  let word = 4000 as *Word
  *word = 42
  copy(word, word + 1, 1)
  assert(word[1] == 42, "word copy")
}"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4004).unwrap(), 42);
}

#[test]
fn destination_reaches_named_and_literal_initializers() {
    let b = compile(
        r#"struct Buffer { data: &Char, len: Uint }
        impl Buffer {
          fn empty(): Self = Self::new("abc")
          fn new(s: &Char): Self {
            return Self { data: s, len: 0 }
          }
        }
        inline fn initAt<T>(address: Uint, init: () -> T): *T {
          let ptr = address as *T
          *ptr = init()
          ptr
        }
        fn main() {
          let a = initAt(4000, Buffer::empty)
          let b = initAt(4012) { Buffer::new("xyzq") }
          *(4024 as *Char) = a.data[1]
          *(4028 as *Char) = b.data[3]
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let analysis = b.analysis.unwrap();
    let main = &analysis.functions["main"];
    // Two results (pointers), two addresses and two local pointers.
    assert_eq!(main.slots, 6);
    let asm = b.assembly.unwrap();
    assert!(!asm.contains("push d"), "unexpected copy loop: {asm}");
    assert_eq!(asm.matches("mov e, [sp + ").count(), 2, "{asm}");
    let cpu = execute(b.program.unwrap());
    for (addr, expected) in [
        (4004, 3),
        (4008, 0),
        (4016, 4),
        (4020, 0),
        (4024, 98),
        (4028, 113),
    ] {
        assert_eq!(cpu.memory.read(addr).unwrap(), expected);
    }
}

#[test]
fn destination_keeps_old_fields_visible_until_initialization_finishes() {
    let b = compile(
        r#"struct Pair { a: Uint, b: Uint }
        static order: Uint = 0
        fn read(id: Uint, value: Uint): Uint {
          order = order * 10 + id
          value
        }
        fn swap(p: *Pair): Pair = Pair { b: read(1, p.a), a: read(2, p.b) }
        fn main() {
          let p = 4000 as *Pair
          *p = Pair { a: 7, b: 8 }
          *p = swap(p)
          *(4008 as *Uint) = order
          *(4012 as *(Uint, Uint)) = (p.b, p.a)
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    for (i, expected) in [8, 7, 12, 7, 8].into_iter().enumerate() {
        assert_eq!(cpu.memory.read(4000 + 4 * i as u32).unwrap(), expected);
    }
}

#[test]
fn destination_isolates_indirect_asm_and_handles_inline_early_exit() {
    let b = compile(
        r#"struct Pair { a: Uint, b: Uint }
        asm fn raw(): Pair {
          mov a, 42
          mov [e], a
          mov b, [4000]
          mov [e + 4], b
          mov a, e
          ret
        }
        inline fn fill(p: *Pair, init: () -> Pair) { *p = init() }
        fn abort(p: *Pair) {
          fill(p) { Pair { a: 111, b: { return
                                        222 } } }
        }
        fn main() {
          let p = 4000 as *Pair
          *p = Pair { a: 10, b: 20 }
          fill(p, raw)
          *(4008 as *Uint) = p.b
          p.a = 77
          let f: () -> Pair = raw
          fill(p, f)
          abort(p)
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 42);
    assert_eq!(cpu.memory.read(4004).unwrap(), 77);
    assert_eq!(cpu.memory.read(4008).unwrap(), 10);
}

#[test]
fn destination_can_exceed_the_stack_and_preserves_adjacent_bytes() {
    let b = compile(
        r#"@!stack(64)
        fn make(): &67 Byte = [9 as Byte; 67]
        inline fn fill(init: () -> &67 Byte) { *(4000 as *&67 Byte) = init() }
        fn main() {
          *(4064 as *Uint) = 0xffffffff
          fill { make() }
        }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.error);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 0x09090909);
    assert_eq!(cpu.memory.read(4064).unwrap(), 0xff090909);
}

#[test]
fn unused_generics_check_independent_errors_without_instances() {
    use ember_compiler::check_library;
    let lib = r#"fn takes(n: Uint) {}
fn missingVar<T>(): Uint = missing
fn missingFn<T>(a:T) { unknown(a) }
fn wrongArity<T>() { takes() }
fn wrongArg<T>() { takes(true) }
fn id<T>(x: T): T = x
fn wrongTypes<T>(x: T): T = id<T, T>(x)
fn badScope<T>() { if true { let n = 1 }
  takes(n)
}
fn wrongReturn<T>(): Bool = sizeOf<T>()"#;
    let b = check_library(lib, |_| None);
    for (line, reason) in [
        (2, "Unknown variable missing"),
        (3, "Unknown function unknown"),
        (4, "expects 1 argument"),
        (5, "Expected Uint, got Bool"),
        (7, "expects 1 type argument"),
        (9, "Unknown variable n"),
        (11, "Expected Bool, got Uint"),
    ] {
        assert!(
            b.diagnostics
                .iter()
                .any(|d| d.at.line == line && d.reason.contains(reason)),
            "{:?}",
            b.diagnostics
        );
    }
}

#[test]
fn unused_generics_check_allocator_shapes_and_inline_forwarding() {
    use ember_compiler::check_library;
    let lib = r#"fn alloc<T>(size: Uint): *T = 0 as *T
fn free<T>(p: *T) {}
fn make<T>(init: () -> T): T = init()
inline fn forward<T>(init: () -> T): T = make(init)
fn old<T>(s: &T) { free(s) }
fn slice<T>(): &T = alloc<T>(1)
fn ptr<T>(): *T = alloc<Byte>(sizeOf<T>()).ptr
fn range<T>(p: *T): &T = p[1..]"#;
    let b = check_library(lib, |_| None);
    for (line, reason) in [
        (4, "Inline"),
        (5, "Expected *T"),
        (6, "Expected &T"),
        (7, "no field"),
        (8, "raw pointer"),
    ] {
        assert!(
            b.diagnostics
                .iter()
                .any(|d| d.at.line == line && d.reason.contains(reason)),
            "{:?}",
            b.diagnostics
        );
    }
}

#[test]
fn unused_generics_keep_dependent_operations_and_scopes_deferred() {
    let src = r#"fn id<T>(x:T):T = x
inline fn apply<T>(f:(T)->T,x:T):T = f(x)
fn uses<T>(x:T): T {
  let (a,b) = (x,x)
  let a = apply({ it + a }, b)
  let f: (T) -> T = { v -> v }
  let id = f
  id(a)
}
fn future<T>(x:T) = x.someMethod(x.field)
fn recurse<T>(p: T) { recurse<*T>(&p) }
fn main() {}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(b.analysis.unwrap().functions.len(), 1);
}

#[test]
fn fieldless_enum_conditions_compare_values() {
    let b = compile(
        r#"enum State { Running, Waiting }
struct Counter { value: Uint }

fn main() {
  let state = State::Running
  let counter = Counter { value: 0 }

  if state == State::Running {
    counter.value = 1
  }
  while state != State::Waiting {
    counter.value = counter.value + 2
    state = State::Waiting
  }
  if state == State::Running { counter.value = 100 }
  if State::Waiting == state { counter.value = counter.value + 4 }
  *(4000 as *Uint) = counter.value
}"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 7);
}

#[test]
fn fieldless_enum_equality_reads_each_operand_once_in_order() {
    let b = compile(
        r#"fn main() {
  let state = State::Running
  if state != change(&state) { *(4000 as *Uint) = 1 }
  if State::Waiting == state {}
  if Choice::Named { flag: true }.get() { *(4004 as *Uint) = 2 }
}
fn change(p: *State): State {
  *p = State::Waiting
  *p
}
enum State { Running, Waiting }
enum Choice { Named { flag: Bool } }
fn Choice::get(self): Bool = switch self { Choice::Named -> self.flag }"#,
        |_| None,
    );
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 1);
    assert_eq!(cpu.memory.read(4004).unwrap(), 2);
}

#[test]
fn fieldless_enum_equality_rejects_ordering_mixed_types_and_payloads() {
    for expr in [
        "E::A < E::B",
        "E::A == Other::A",
        "E::A == 0",
        "Payload::A == Payload::A",
        "Payload::B(1) != Payload::B(2)",
        "Z::A == Z::A",
    ] {
        let src = format!(
            "enum E {{ A, B }} enum Other {{ A }} enum Payload {{ A, B(Uint) }} enum Z {{ A, B(()) }} fn main() {{ let b = {expr} }}"
        );
        let b = compile(&src, |_| None);
        assert!(b.error.is_some(), "{expr}");
    }
}

#[test]
fn niche_patterns_specialize_and_use_no_extra_tag() {
    let src = r#"
@invalid(Self { t: 0 as *T })
struct NotNullPtr<T> { t: *T }
enum Maybe<T> { Some(T), None }
static absent: Maybe<NotNullPtr<Uint>> = Maybe::None
fn read(p: *Maybe<NotNullPtr<Uint>>): Uint = switch p {
  Maybe::Some -> p.0.t as Uint,
  Maybe::None -> 17,
}
fn main() {
  let x = Maybe::Some(NotNullPtr<Uint> { t: 8120 as *Uint })
  *(4000 as *Uint) = sizeOf<Maybe<NotNullPtr<Uint>>>()
  *(4004 as *Uint) = sizeOf<Maybe<*Uint>>()
  *(4008 as *Uint) = sizeOf<Maybe<Maybe<NotNullPtr<Uint>>>>()
  *(4012 as *Uint) = read(&absent)
  *(4016 as *Uint) = read(&x)
  *(4020 as *Uint) = *(&x as *Uint)
  *(4024 as *Uint) = *(&absent as *Uint)
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    let cpu = execute(b.program.unwrap());
    for (i, value) in [4, 8, 8, 17, 8120, 8120, 0].into_iter().enumerate() {
        assert_eq!(cpu.memory.read(4000 + 4 * i as u32).unwrap(), value);
    }
}

#[test]
fn niche_byte_storage_nested_options_and_multiple_patterns() {
    let src = r#"
@invalid(Self { value: 0 })
@invalid(Self { value: 255 })
struct Code { value: Byte }
enum Maybe<T> { None, Some(T) }
enum Status { Closed, Open { code: Code }, Error }
static flags: &3 Maybe<Bool> = [Maybe<Bool>::Some(false), Maybe<Bool>::None, Maybe<Bool>::Some(true)]
fn decode(x: Maybe<Bool>): Uint = switch x {
  Maybe::Some -> x.0 as Uint,
  Maybe::None -> 8,
}
fn main() {
  let pair = [Status::Closed, Status::Error]
  pair[0] = Status::Open { code: Code { value: 7 } }
  let x = pair[0]
  let n: Maybe<Maybe<Bool>> = Maybe::None
  *(4000 as *Uint) = sizeOf<Maybe<Maybe<Code>>>()
  *(4004 as *Uint) = sizeOf<Maybe<Maybe<Bool>>>()
  *(4008 as *Uint) = sizeOf<Maybe<Byte>>()
  *(4012 as *Uint) = *(&n as *Byte) as Uint
  *(4016 as *Uint) = decode(flags[1])
  *(4020 as *Uint) = decode(flags[2])
  *(4024 as *Uint) = switch x { Status::Open -> x.code.value as Uint, _ -> 0 }
  *(4028 as *Uint) = *(pair.ptr as *Byte + 1) as Uint
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    let cpu = execute(b.program.unwrap());
    for (i, value) in [1, 1, 8, 3, 8, 1, 7, 255].into_iter().enumerate() {
        assert_eq!(cpu.memory.read(4000 + 4 * i as u32).unwrap(), value, "{i}");
    }
}

#[test]
fn niche_patterns_require_typed_constants() {
    for bad in [
        "Self { x: read() }",
        "Self { y: 1 }",
        "Self { x: 256 }",
        "Self { x: true }",
        "0",
    ] {
        let src = format!(
            "@invalid({bad})\nstruct Code {{ x: Byte }}\nfn read(): Byte = 0\nfn main() {{}}"
        );
        let b = compile(&src, |_| None);
        assert!(b.error.is_some(), "{bad}");
    }
}

#[test]
fn glob_priority_is_independent_of_declaration_order() {
    let definitions = "mod modA { mod someMod { fn x() = 1 } fn f() = 7; struct Item { a: Uint } }
      mod modB { fn f() = 8 }
      mod someMod { fn x() = 2 }
      struct Item { b: Uint }";
    for imports in ["use modA::*; use modB::f;", "use modB::f; use modA::*;"] {
        let src = format!(
            "{imports} {definitions}
          fn main() {{
            let v = Item {{ b: 4 }}
            *(4000 as *Uint) = someMod::x() + modA::someMod::x() + f() + v.b
          }}"
        );
        let b = compile(&src, |_| None);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
        assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 15);
    }
}

#[test]
fn glob_ambiguity_is_reported_only_on_use() {
    let src = "mod a { fn f() = 1; mod inner {} struct T }
               mod b { fn f() = 2; mod inner {} struct T }
               use a::*; use b::*;";
    for body in ["", "let f = 4; let n = f", "let x = a::f() + b::f()"] {
        let b = compile(&format!("{src} fn main() {{ {body} }}"), |_| None);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
    }
    for body in ["f()", "inner::test()", "let n: T = a::T"] {
        let b = compile(&format!("{src} fn main() {{ {body} }}"), |_| None);
        assert!(b.error.unwrap().reason.contains("Ambiguous"), "{body}");
    }
}

#[test]
fn glob_discard_filters_only_the_named_source_and_binds_nothing() {
    let defs = "mod some {
      mod path { struct Banana { a: Uint } fn apple() = 1 }
      mod other { mod path { struct Banana { b: Uint } } }
    }";
    for imports in [
        "use ::some::path::*\nuse ::some::path::Banana as _\nuse ::some::other::path::*",
        "use ::some::other::path::*\nuse ::some::path::{Banana as _, *}",
        "use ::some::path::{*, Banana as _}\nuse ::some::other::path::*",
    ] {
        let src = format!(
            "{defs}\n{imports}\nfn main() {{
          let a = ::some::path::Banana {{ a: 2 }}
          let b = Banana {{ b: 4 }}
          *(4000 as *Uint) = a.a + b.b + apple()
        }}"
        );
        let b = compile(&src, |_| None);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
        assert!(!b.definitions.contains_key("_"));
        assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 7);
    }
    for line in ["use some::path::missing as _;", "use some::path::* as _;"] {
        let b = compile(&format!("{defs} {line} fn main() {{}}"), |_| None);
        assert!(b.error.is_some());
    }
    let b = compile(
        &format!("{defs} use some::path::{{*, apple as _}}; fn main() {{ apple() }}"),
        |_| None,
    );
    assert!(b.error.unwrap().reason.contains("Unknown function apple"));
}

#[test]
fn associated_paths_require_colons_and_value_calls_take_self() {
    let declarations = r#"
struct SomeType { value: Uint }
impl SomeType {
  fn banana() = 20
  fn wr(self) { self.value = self.value + 1 }
}
"#;
    for rejected in [
        "fn main() { let x = SomeType.banana() }",
        "fn main() { let f = SomeType.banana }",
        "fn main() { let st = SomeType { value: 1 }; SomeType.wr(st) }",
        "fn SomeType.extra() {} fn main() {}",
        "fn Word.extra(self) {} fn main() {}",
        "struct Holder<T> { x: T } fn Holder<T>.extra(self) {} fn main() {}",
        "impl SomeType { fn extra() = Self.banana() } fn main() {}",
    ] {
        let b = compile(&format!("{declarations}\n{rejected}"), |_| None);
        assert!(
            b.diagnostics.iter().any(|d| d.reason.contains("::")),
            "{rejected}: {:?}",
            b.diagnostics
        );
    }
    let b = compile(
        &format!("{declarations}\nfn main() {{ let st = SomeType {{ value: 1 }}; st.banana() }}"),
        |_| None,
    );
    assert!(b.error.unwrap().reason.contains("no self"));
    let valid = r#"
fn SomeType::read(self) = self.value
fn Uint::double(self) = *self + *self
fn main() {
  let f: () -> Uint = SomeType::banana
  let st = SomeType { value: f() + SomeType::banana() }
  SomeType::wr(st)
  st.wr()
  let read: (*SomeType) -> Uint = SomeType::read
  *(4000 as *Uint) = read(&st)
  *(4004 as *Uint) = st.read().double()
}
"#;
    let b = compile(&format!("{declarations}\n{valid}"), |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    let cpu = execute(b.program.unwrap());
    assert_eq!(cpu.memory.read(4000).unwrap(), 42);
    assert_eq!(cpu.memory.read(4004).unwrap(), 84);
}

#[test]
fn unused_generics_check_symbolic_record_fields_and_payloads() {
    let lib = r#"enum Maybe<V> { None, Some(V) }
struct Ptr<T> { value: *T }
typealias Link<T> = Maybe<Ptr<T>>
struct List<T> { head: Link<T> }
impl<T> List<T> {
  fn bad(self) { self.head.next = self.head }
  fn viaLocal(self) { let p = self.head; let v = p.value }
  fn badMethod(self) { self.head.missing() }
}
fn wrap<T>(p: *T): Link<T> = if true { Maybe::Some(p) } else { Maybe::None }
fn broken<T>(p: *T) = Ptr<T> { val: p }
fn castBad<T>(p: Link<T>): Uint = p as Uint
fn badIndex<T>(values: &List<T>) = values[0].headd
fn badCompare<T>(p: Link<T>): Bool = p == Maybe::None
fn badAssociated<T>() = List<T>::noSuchFunction()
fn deferred<T>(t: T) = t.f(notDefined())
"#;
    let b = ember_compiler::check_library(lib, |_| None);
    for (line, reason) in [
        (6, "next"),
        (7, "value"),
        (8, "missing"),
        (10, "Expected Ptr<T>"),
        (11, "val"),
        (12, "Cannot cast"),
        (13, "headd"),
        (14, "Cannot compare"),
        (15, "noSuchFunction"),
        (16, "notDefined"),
    ] {
        assert!(
            b.diagnostics
                .iter()
                .any(|d| d.at.line == line && d.reason.contains(reason)),
            "{:?}",
            b.diagnostics
        );
    }
}

#[test]
fn unused_generics_narrow_enum_payloads_and_defer_unknown_receivers() {
    let lib = r#"enum Maybe<V> { Some(V), None }
struct Ptr<T> { value: *T }
typealias Link<T> = Maybe<Ptr<T>>
fn wrap<T>(p: *T): Link<T> = Maybe::Some(Ptr<T> { value: p })
fn read<T>(p: Link<T>): *T = switch p {
  Maybe::Some -> p.0.value,
  Maybe::None -> 0 as *T,
}
fn unknown<T>(p: T) = p.someMethod(p.field)
fn dependent<T>(p: T): Uint = p as Uint
fn generic<T>(p: *T) = p.someMethod()
"#;
    let b = ember_compiler::check_library(lib, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
}

#[test]
fn unimported_generic_owner_points_at_the_type() {
    let b = ember_compiler::check_library("fn run() { let x = Missing<Uint>::new() }", |_| None);
    let d = b.error.unwrap();
    assert!(d.reason.contains("Unknown module or type Missing"), "{d:?}");
    assert_eq!(d.at.col, 20);
}

#[test]
fn glob_module_and_function_resolve_by_use() {
    for imports in [
        "use super::*; use super::b::*;",
        "use super::b::*; use super::*;",
    ] {
        let src = format!(
            r#"
mod a {{ fn item() = 40 }}
mod b {{ fn a() = 2 }}
mod c {{
  {imports}
  fn z() = a() + a::item()
  fn qualified() = self::a() + self::a::item()
  fn callback(): () -> Uint = a
  fn generic<T>(x: T) = a()
  fn shadow() {{ let a = 5; a }}
}}
fn main() {{
  let f = c::callback()
  *(4000 as *Uint) = c::z() + f() + c::shadow() + c::qualified()
}}"#
        );
        let b = compile(&src, |_| None);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
        assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 91);
    }
}

#[test]
fn glob_use_still_requires_one_matching_target() {
    let src = "mod m { mod a { fn f() = 41 } }
               mod n { mod a { fn f() = 7 } }
               mod p { fn a() = 1 }
               mod q { fn a() = 2 }
               use m::*; use p::*;";
    for (extra, valid, conflict) in [
        ("use q::*;", "a::f()", "a()"),
        ("use n::*;", "a()", "a::f()"),
    ] {
        let build = |expr| {
            compile(
                &format!("{src} {extra} fn main() {{ let x = {expr} }}"),
                |_| None,
            )
        };
        let b = build(valid);
        assert!(b.error.is_none(), "{:?}", b.diagnostics);
        assert!(build(conflict).error.unwrap().reason.contains("Ambiguous"));
    }
}

#[test]
fn match_pointer_returns_the_original_payload_from_inline_code() {
    let src = r#"
enum Option<T> { Some(T), None }
impl<T> Option<T> {
  inline fn getOrInsert(self, init: () -> T): *T {
    if let Option::None = self { *self = Option::Some(init()) }
    let Option::Some(value) = self else { panic("empty") }
    value
  }
}
fn main() {
  let n = Option<Uint>::None
  let calls = 0
  let p = n.getOrInsert { calls = calls + 1; 26 }
  *p = *p + 15
  let q = n.getOrInsert { calls = calls + 1; 9 }
  let answer = match n { Option::Some(x) -> x, Option::None -> 0 }
  if p == q { *(4000 as *Uint) = answer + calls }
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn match_named_patterns_and_nested_payloads_obey_storage_rules() {
    let src = r#"
enum E { Pair { pos: (Uint, Uint), data: &2 Byte }, Empty }
fn main() {
  let v = E::Pair { pos: (1, 2), data: [3 as Byte, 4 as Byte] }
  let p = &v
  match p {
    E::Pair { data: [_, last], pos: (x, _) } -> { *x = 40; *last = 2 }
    E::Empty -> { *p = E::Empty }
  }
  if let E::Pair { pos: (a, _), data: _ } = v { a = 0 }
  let E::Pair { pos, data } = v else { return }
  *(4000 as *Uint) = pos.0 + (data[1] as Uint)
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn match_packed_pointer_and_single_evaluation() {
    let src = r#"
enum Maybe<T> { None, Some(T) }
static calls: Uint = 0
fn once(p: *Maybe<Bool>): *Maybe<Bool> { calls = calls + 1; p }
fn main() {
  let values = [Maybe<Bool>::Some(false), Maybe<Bool>::None]
  match once(&values[0]) {
    Maybe::Some(flag) -> { *flag = true }
    _ -> {}
  }
  if let Maybe::Some(flag) = values[0] {
    if flag { *(4000 as *Uint) = calls }
  }
  if let Maybe::Some(_) = values[1] { *(4000 as *Uint) = 0 }
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 1);
}

#[test]
fn match_scope_and_exhaustiveness_errors() {
    for (stmt, reason) in [
        ("match x { M::Y(y) -> y }", "Missing"),
        ("match x { M::Y(y) -> y, M::N -> y }", "Unknown variable y"),
        ("if let M::Y(y) = x {}\nlet z = y", "Unknown variable y"),
        ("let M::Y(y) = x else {}", "must diverge"),
        (
            "let M::Y(y) = x else { let z = y; return }",
            "Unknown variable y",
        ),
        ("match x { M::Y(a, b) -> {}, _ -> {} }", "field"),
        ("match x { M::N -> {}, M::N -> {}, _ -> {} }", "duplicate"),
        ("match x { M::Y(a, a) -> {}, _ -> {} }", "Duplicate binding"),
    ] {
        let src = format!("enum M {{ Y(Uint), N }} fn main() {{ let x = M::N; {stmt} }}");
        let b = compile(&src, |_| None);
        assert!(
            b.diagnostics.iter().any(|d| d.reason.contains(reason)),
            "{stmt}: {:?}",
            b.diagnostics
        );
    }
}

#[test]
fn match_self_and_let_else_keep_the_right_binding() {
    let src = r#"
enum Maybe<T> { Some(T), None }
impl<T> Maybe<T> {
  fn get(self, fallback: T): T {
    let value = fallback
    let Self::Some(value) = self else { return value }
    *value
  }
}
fn main() {
  let n = Maybe<Uint>::None
  let a = n.get(40)
  if let Maybe::None = &n { n = Maybe::Some(2) }
  let b = match a == 40 { true -> n.get(0), false -> 0 }
  *(4000 as *Uint) = match b { 2 -> a + b, _ -> 0 }
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn match_patterns_in_unused_generic_functions() {
    let lib = r#"enum E<T> { Some(T), None }
struct S<T> { item: T }
fn bad<T>(e: E<T>) = match e { E::Some() -> {}, E::None -> {} }
fn missing<T>(e: *E<S<T>>) {
  let E::Some(s) = e else { return }
  let a = s.missing
}
"#;
    let b = ember_compiler::check_library(lib, |_| None);
    for reason in ["Missing fields", "missing"] {
        assert!(
            b.diagnostics.iter().any(|d| d.reason.contains(reason)),
            "{:?}",
            b.diagnostics
        );
    }
}

#[test]
fn deref_generic_wrappers_preserve_storage_and_inline_calls() {
    let src = r#"
@invalid(Self { ptr: 0 as *T })
struct NotNullPtr<T> { ptr: *T }
impl<T> NotNullPtr<T> {
  @deref
  inline fn deref(self): *T = self.ptr
}
enum Option<T> { None, Some(T) }
struct Counter { count: Uint }
fn Counter::add(self, n: Uint) { self.count = self.count + n }
fn main() {
  let c = Counter { count: 0 }
  let p = NotNullPtr { ptr: &c }
  let pp = NotNullPtr { ptr: &p }
  *p = Counter { count: 7 }
  p.count = p.count + 4
  pp.add(30)
  let addr: *Counter = &*p
  let raw = &p
  let wrapper: NotNullPtr<Counter> = *raw
  raw.add(1)
  let option = Option::Some(p)
  if let Option::Some(q) = &option {
    if addr == &c && wrapper.ptr == addr && sizeOf<Option<NotNullPtr<Counter>>>() == 4 {
      *(4000 as *Uint) = q.count
    }
  }
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert!(
        !b.assembly
            .as_ref()
            .unwrap()
            .lines()
            .any(|line| line.contains("call ") && line.contains("deref"))
    );
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn deref_uses_wrapper_members_first_and_evaluates_once() {
    let src = r#"
struct Target { ptr: Uint, count: Uint }
fn Target::id(self): Uint = 99
struct Handle { ptr: *Target }
static calls: Uint = 0
@deref fn Handle::get(self): *Target {
  calls = calls + 1
  self.ptr
}
fn Handle::id(self): Uint = 2
fn make(x: *Target): Handle = Handle { ptr: x }
fn main() {
  let t = Target { ptr: 10, count: 0 }
  let h = make(&t)
  make(&t).count = 39
  if h.ptr == &t { *(4000 as *Uint) = t.count + h.id() + calls }
}"#;
    let b = compile(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
    assert_eq!(execute(b.program.unwrap()).memory.read(4000).unwrap(), 42);
}

#[test]
fn deref_rejects_invalid_contracts_cycles_and_implicit_conversions() {
    for (code, expected) in [
        ("@deref fn f(): *Uint = 0 as *Uint", "self"),
        (
            "@deref() fn W::get(self): *Uint = self.p",
            "takes no arguments",
        ),
        ("@deref fn W::get(self, n: Uint): *Uint = self.p", "self"),
        ("@deref fn W::get(self): Uint = 1", "pointer"),
        (
            "@deref fn W::get<T>(self): *T = self.p as *T",
            "type parameters",
        ),
        (
            "@deref fn W::a(self): *Uint = self.p\n@deref fn W::b(self): *Uint = self.p",
            "Overlapping",
        ),
        (
            "@deref fn W::get(self): *W = self\nfn bad(w: W) = w.missing",
            "cycle",
        ),
        (
            "@deref fn W::get(self): *Uint = self.p\nfn needs(n: *Uint) {}\nfn bad(w: W) { needs(w) }",
            "Expected *Uint",
        ),
    ] {
        let src = format!("struct W {{ p: *Uint }}\n{code}\nfn main() {{}}");
        let b = compile(&src, |_| None);
        assert!(
            b.diagnostics.iter().any(|e| e.reason.contains(expected)),
            "{code}: {:?}",
            b.diagnostics
        );
    }
}

#[test]
fn deref_in_unused_generic_body_only_defers_dependent_members() {
    let src = r#"
struct Ptr<T> { ptr: *T }
impl<T> Ptr<T> { @deref fn get(self): *T = self.ptr }
struct Item<T> { value: T }
fn get<T>(p: Ptr<Item<T>>): T = p.value
fn call<T>(p: Ptr<T>) = p.doSomething()
"#;
    let b = ember_compiler::check_library(src, |_| None);
    assert!(b.error.is_none(), "{:?}", b.diagnostics);
}
