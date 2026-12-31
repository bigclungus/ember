use super::*;

fn buffer(text: &str) -> Buffer {
    let pos = text.find('¦').expect("marker");
    let mut b = Buffer::new(text.replace('¦', ""));
    b.caret = Caret::at(pos);
    b
}
#[test]
fn home_skips_indent_first() {
    let b = buffer("module m;\n\t  assign y = a;¦\nendmodule");
    let at = b.caret.head;
    let first = b.smart_start(at);
    assert!(b.text[first..].starts_with("assign"));
    assert_eq!(b.smart_start(first), b.starts[1]);
    assert_eq!(b.smart_start(b.starts[1]), first);
}
#[test]
fn scoped_definition_and_cross_file_named_ports() {
    let other=Buffer::new("module adder(\n input logic [7:0] a, b,\n output logic [7:0] out);\n assign out=a+b;\nendmodule".into());
    let project = vec![(3, "adder.sv".to_owned(), other.symbols)];
    let main=Buffer::new("module top;\n logic [7:0] a,q;\n adder u0(.a(a),.out(q));\n function int f(input int a); return a + 1; endfunction\n assign q = a;\nendmodule".into());
    let def = |at| main.definition(at, &project).unwrap().target();
    assert_eq!(def(main.text.find("adder").unwrap()), (3, 1, 8));
    assert_eq!(def(main.text.find(".a(").unwrap() + 1), (3, 2, 20));
    assert_eq!(
        def(main.text.find(".a(a").unwrap() + 3),
        (usize::MAX, 2, 14)
    );
    assert_eq!(def(main.text.find("a + 1").unwrap()).1, 4);
    assert_eq!(def(main.text.rfind("a;").unwrap()).1, 2);
    let inherited = project[0].2.local("b", 38).unwrap();
    assert_eq!(inherited.detail, "input logic [7:0] b");
}
#[test]
fn completion_is_automatic_and_scoped() {
    let other = Buffer::new("module decoder(input logic instruction); endmodule".into());
    let project = vec![(2, "decoder.sv".to_owned(), other.symbols)];
    for (code, name) in [
        ("module m; alw¦ endmodule", "always_ff"),
        (
            "module m(input logic count); assign y = co¦; endmodule",
            "count",
        ),
        ("module m; dec¦ endmodule", "decoder"),
        ("module m; decoder d(.in¦()); endmodule", "instruction"),
        ("module m; decoder d(.¦); endmodule", "instruction"),
    ] {
        let b = buffer(code);
        let c =
            Completion::new(&b, &project, true).unwrap_or_else(|| panic!("no match for {code}"));
        assert!(
            c.choices.iter().any(|(s, _)| s == name),
            "{code} {:?}",
            c.choices
        );
    }
    for code in [
        "module m; // alw¦\nendmodule",
        "module m; initial $display(\"alw¦\"); endmodule",
        "module m; wire x=1'b¦0; endmodule",
        "module m; begin¦ end endmodule",
    ] {
        assert!(
            Completion::new(&buffer(code), &project, true).is_none(),
            "{code}"
        );
    }
}
#[test]
fn pair_skip_wrap_and_backspace() {
    let mut b = buffer("assign y = ¦;");
    let start = b.caret.head;
    assert_eq!(b.pair(b.caret.range(), '('), Some(true));
    assert_eq!(b.text, "assign y = ();");
    assert_eq!(b.smart_backspace(start + 1), Some(start..start + 2));
    assert_eq!(b.pair(b.caret.range(), ')'), Some(false));
    assert_eq!(b.caret.head, start + 2);
    let mut b = buffer("assign y = ¦a+b;");
    let start = b.caret.head;
    b.caret.head += 3;
    b.pair(b.caret.range(), '(');
    assert_eq!(b.text, "assign y = (a+b);");
    assert_eq!(b.caret.range(), start + 1..start + 4);
    assert!(b.history(false));
    assert_eq!(b.text, "assign y = a+b;");
    let mut b = buffer("initial $display(¦);");
    assert_eq!(b.pair(b.caret.range(), '"'), Some(true));
    assert_eq!(b.pair(b.caret.range(), '"'), Some(false));
    assert_eq!(b.text, "initial $display(\"\");");
    let mut b = buffer("wire [3:0] x = 4¦;");
    assert_eq!(b.pair(b.caret.range(), '\''), None);
    let mut b = buffer("// foo ¦");
    assert_eq!(b.pair(b.caret.range(), '('), None);
}
#[test]
fn nested_brackets_ignore_literals() {
    let b = buffer("module m; initial $display(¦\" )\", (a + b)); endmodule");
    let pair = b.matching_brackets().unwrap();
    assert_eq!(pair, [b.caret.head - 1, b.text.rfind(')').unwrap()]);
}
#[test]
fn newline_indents_sv_blocks_and_ports() {
    for (source, expected) in [
        ("module top;¦", "module top;\n  ¦"),
        ("module top(¦);", "module top(\n  ¦\n);"),
        (
            "module top(\n  input wire clk\n);¦",
            "module top(\n  input wire clk\n);\n  ¦",
        ),
        (
            "module m;\n  always_ff @(posedge clk) begin¦end",
            "module m;\n  always_ff @(posedge clk) begin\n    ¦\n  end",
        ),
        ("module m;\n  if (en)¦", "module m;\n  if (en)\n    ¦"),
        ("module m;\n  endmodule¦", "module m;\nendmodule\n¦"),
        ("module m;\r\n  // begin¦", "module m;\r\n  // begin\r\n  ¦"),
    ] {
        let mut b = buffer(source);
        b.newline();
        let pos = b.caret.head;
        b.text.insert(pos, '¦');
        assert_eq!(b.text, expected);
    }
}
#[test]
fn format_preserves_lexemes_and_is_undoable() {
    let source = "`define PLUS(x) x + 1\nmodule m(input wire clk,output logic a);\nalways_ff @(posedge clk) begin\nif(a)begin\na<=1'b0; // reset\nend else begin\na<=1'b1;\nend\nend\ninitial $display(\"begin (x=y)\");\nendmodule\n";
    let mut b = Buffer::new(source.into());
    assert!(b.reformat());
    assert!(b.text.contains("  always_ff @(posedge clk) begin\n    if (a) begin\n      a <= 1'b0;  // reset\n    end else begin\n      a <= 1'b1;\n    end\n  end\n  initial $display(\"begin (x=y)\");\nendmodule\n"),"{}",b.text);
    assert_eq!(b.text.lines().count(), source.lines().count());
    assert!(!b.reformat());
    assert!(b.history(false));
    assert_eq!(b.text, source);
}

#[test]
fn formatter_keeps_comments_macros_and_timing_literals() {
    let text = "`timescale 1ns/1ps\nmodule top;\n// delay\nreal x=3.0e-6;\nwire [7:0] data;\nassign data=flag?a:b;\n`define OWNER(x) {x,x}\n/* a+b */ assign p=q;\nendmodule\n";
    let formatted = format::formatted(text);
    for fragment in [
        "3.0e-6",
        "wire [7:0] data;",
        "assign data = flag ? a : b;",
        "`define OWNER(x) {x,x}",
        "/* a+b */ assign p=q;",
    ] {
        assert!(formatted.contains(fragment), "{formatted}");
    }
    assert_eq!(formatted, format::formatted(&formatted));
}

#[test]
fn format_respects_wildcards_and_compound_assignment() {
    let source = "module m;\ncasez (x)\n4'b01??: y>>=1;\nendcase\ninitial x%=2;\nendmodule\n";
    let next = format::formatted(source);
    assert!(next.contains("4'b01??"));
    assert!(next.contains(">>="));
    assert!(next.contains("x %= 2"));
}
