use super::*;

pub(super) struct Hover {
    pub range: Range<usize>,
    pub command: bool,
    pub shown: bool,
    anchor: Point<Pixels>,
    title: String,
    body: String,
    definition: bool,
}

fn explain(word: &str) -> Option<&'static str> {
    Some(match word {
        "module" => {
            "Declares a hardware unit with ports and optional parameters. Each instance has its own state."
        }
        "endmodule" => "Ends the current module definition.",
        "input" => "A port driven from outside this module.",
        "output" => "A port driven inside this module and visible to its parent.",
        "inout" => {
            "A bidirectional net port. An inactive driver typically drives high impedance (Z)."
        }
        "logic" => {
            "A four-state data type. Each bit can be 0, 1, unknown (X), or high impedance (Z)."
        }
        "wire" => {
            "A net driven by continuous assignments or module outputs. It does not store state."
        }
        "reg" => {
            "A Verilog variable assigned in procedural code. Its use alone does not imply a flip-flop."
        }
        "bit" => "A two-state type. Each bit can be 0 or 1.",
        "int" => "A 32-bit signed two-state integer by default.",
        "integer" => "A 32-bit signed four-state integer by default.",
        "byte" => "An 8-bit signed two-state integer by default.",
        "signed" => "Interpret the high bit as a sign bit for signed arithmetic.",
        "unsigned" => "Interpret the entire bit pattern as a nonnegative value.",
        "assign" => "Continuously drives the left side whenever a right-side input changes.",
        "always" => "A repeating procedural block. Its event control determines when it runs.",
        "always_ff" => {
            "Models edge-triggered storage. Use nonblocking assignments (<=) to update registers together."
        }
        "always_comb" => {
            "Models combinational logic. Assign every output on every path to avoid unintended latches."
        }
        "always_latch" => {
            "Models level-sensitive storage. A missing assignment path lets a value hold."
        }
        "posedge" => "Triggers on a rising edge, typically when a clock goes from 0 to 1.",
        "negedge" => "Triggers on a falling edge, typically when a clock goes from 1 to 0.",
        "begin" => "Groups statements into a block that closes with end.",
        "end" => "Closes a begin block.",
        "if" => "Executes the following statement or block when its condition is true.",
        "else" => "Selects the alternative when the preceding if condition is not true.",
        "case" => {
            "Selects a branch by matching an expression, including X and Z bits. Close with endcase."
        }
        "casez" => "A case comparison where Z and ? positions act as wildcards.",
        "casex" => {
            "A case comparison where X, Z and ? act as wildcards. This can hide unknown inputs."
        }
        "endcase" => "Closes a case selection.",
        "default" => "Fallback branch when no case item matches.",
        "unique" => "Checks for overlapping matches and, without a default, missing matches.",
        "priority" => {
            "Evaluates branches in order and checks for a match when no default is present."
        }
        "parameter" => {
            "A constant set during elaboration. An instance may override its default value."
        }
        "localparam" => {
            "An internal elaboration-time constant that cannot be overridden by an instance."
        }
        "initial" => {
            "Starts a process once at simulation time zero. Often used to drive a testbench."
        }
        "for" => "Repeats a statement with initialization, a condition and an update.",
        "foreach" => "Runs a statement for each index in an array.",
        "while" => "Repeats a statement while its condition is true.",
        "forever" => {
            "Repeats indefinitely. Include a delay or an event in simulation loops so time can advance."
        }
        "repeat" => "Repeats a statement the specified number of times.",
        "generate" => {
            "Starts a region that creates hardware instances or logic during elaboration."
        }
        "endgenerate" => "Closes a generate region.",
        "genvar" => "An elaboration-time loop index for a generate loop.",
        "typedef" => "Names a type for reuse, such as a packed instruction format.",
        "enum" => "Defines a set of named values, often used for state machines.",
        "struct" => "Groups named fields into a single value.",
        "packed" => "Stores the fields as contiguous bits that can be treated as a vector.",
        "union" => "Allows several fields to share the same storage.",
        "function" => "Declares a subroutine that executes without consuming simulation time.",
        "endfunction" => "Ends the current function.",
        "task" => "Declares a subroutine that can wait for events or consume simulation time.",
        "endtask" => "Ends the current task.",
        "return" => "Exits a task or function and optionally supplies a result.",
        "automatic" => "Allocates a separate set of local variables for each invocation.",
        "static" => "Retains a single set of variables across invocations.",
        "assert" => "Checks a condition or property and reports a failure if it does not hold.",
        "assume" => {
            "States a condition expected of the environment, often for formal verification."
        }
        "cover" => "Records whether a condition or sequence has occurred.",
        "property" => {
            "Describes a temporal relationship for an assertion, assumption or coverage check."
        }
        "endproperty" => "Ends a property declaration.",
        "package" => "Groups reusable types, constants and subroutines.",
        "endpackage" => "Closes a package.",
        "import" => "Makes names from a package available in this scope.",
        "interface" => "Bundles related signals and behavior into a reusable connection.",
        "endinterface" => "Closes an interface.",
        "modport" => "Specifies a particular view of an interface and its signal directions.",
        "timeunit" => "Sets the unit of delays in this scope.",
        "time" => "A 64-bit unsigned type commonly used to store simulation times.",
        "timeprecision" => "Sets the smallest simulation time increment in this scope.",
        "class" => "Declares an object type, often used for testbench components.",
        "endclass" => "Ends a class declaration.",
        "fork" => {
            "Starts concurrent processes. The join form controls which processes must finish first."
        }
        "join" => "Waits for all processes in the matching fork block to finish.",
        "join_any" => "Resumes when at least one process in the fork block finishes.",
        "join_none" => "Starts parallel processes without waiting for them to finish.",
        "wait" => "Suspends this process until its expression is true.",
        "disable" => "Stops the named task or block.",
        "break" => "Exits the current loop.",
        "continue" => "Skips to the next iteration of the current loop.",
        "const" => "Declares an object whose value cannot be reassigned after initialization.",
        "ref" => "Passes a variable by reference, so the callee accesses the caller's storage.",
        "string" => "A dynamically sized sequence of characters.",
        "include" => "Inserts the contents of a source file during preprocessing.",
        "define" => "Defines a preprocessor text macro.",
        "ifdef" => "Includes a section only when a named macro is defined.",
        "ifndef" => "Includes a section only when a named macro is undefined.",
        "endif" => "Ends conditional preprocessing.",
        "timescale" => {
            "Specifies the simulation time unit and precision for subsequent design units."
        }
        "$clog2" => "Returns the ceiling of log base two. Useful for sizing an address bus.",
        "$bits" => "Returns the number of bits in a type or expression.",
        "$display" => "Prints formatted values with a trailing newline when the statement runs.",
        "$monitor" => {
            "Prints values whenever an argument changes, at the end of that simulation step."
        }
        "$finish" => "Ends the simulation.",
        "$fatal" => "Reports a fatal error and terminates simulation.",
        "$error" => "Reports a simulation error.",
        "$warning" => "Reports a simulation warning.",
        "$readmemh" => "Loads hexadecimal words from a text file into a memory array.",
        "$readmemb" => "Loads binary words from a text file into a memory array.",
        "$dumpfile" => "Sets the waveform trace output filename.",
        "$dumpvars" => "Selects a hierarchy and depth for waveform tracing.",
        "$signed" => "Reinterprets a value as signed without changing its width.",
        "$unsigned" => "Reinterprets a value as unsigned without changing its width.",
        "$time" => "Returns the current simulation time as an integer in the local time unit.",
        _ => return None,
    })
}

impl Editor {
    pub(super) fn clear_tip(&mut self) {
        self.tip_task = None;
        self.tip = None;
    }
    pub(super) fn hover_symbol(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let command = ev.modifiers.platform;
        let pos = ev.position;
        let offset = self.offset_at(pos);
        let row = self.buf.row(offset);
        let range = symbols::word(&self.buf.text, offset);
        let x = pos.x - self.bounds.left() - self.gutter() + self.scroll.x;
        let over = self
            .visible
            .iter()
            .find(|(r, _)| *r == row)
            .is_some_and(|(_, line)| x >= px(0.) && x < line.width);
        if !over
            || self.completion.is_some()
            || ev.pressed_button.is_some()
            || range.is_empty()
            || self.buf.in_literal(range.start)
        {
            if self.tip.is_some() {
                self.clear_tip();
                cx.notify();
            }
            return;
        }
        if self
            .tip
            .as_ref()
            .is_some_and(|old| old.range == range && old.command == command)
        {
            return;
        }
        if self.tip.is_some() {
            self.clear_tip();
            cx.notify();
        }
        let name = &self.buf.text[range.clone()];
        let (title, body, definition) = if let Some(meaning) = explain(name) {
            (name.to_string(), meaning.to_owned(), false)
        } else if let Some(def) = self.buf.definition(offset, &self.project) {
            (def.label(), def.detail().to_owned(), true)
        } else {
            return;
        };
        self.tip = Some(Hover {
            range,
            command,
            shown: false,
            anchor: pos,
            title,
            body,
            definition,
        });
        self.tip_task = Some(cx.spawn(async move |entity, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            let _ = entity.update(cx, |editor, cx| {
                if let Some(tip) = &mut editor.tip {
                    tip.shown = true;
                    cx.notify();
                }
            });
        }));
        if command {
            cx.notify();
        }
    }
}

impl Hover {
    pub(super) fn linked(&self) -> bool {
        self.definition && self.command
    }
    pub(super) fn paint(
        &self,
        bounds: Bounds<Pixels>,
        p: Palette,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.shown || bounds.size.width < px(140.) || bounds.size.height < px(70.) {
            return;
        }
        let max_width = (bounds.size.width - px(24.)).min(px(372.));
        let shape = |value: String, color: Hsla, mono: bool, window: &Window| {
            let style = TextRun {
                len: value.len(),
                font: if mono {
                    font("Menlo")
                } else {
                    window.text_style().font()
                },
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(value.into(), px(12.), &[style], None)
        };
        let mut lines = vec![shape(
            self.title.replace(['\n', '\r'], " "),
            p.accent,
            true,
            window,
        )];
        let mut line = String::new();
        for word in self.body.split_whitespace() {
            let combined = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty()
                && shape(combined.clone(), p.ink, self.definition, window).width
                    > max_width - px(22.)
            {
                lines.push(shape(line, p.ink, self.definition, window));
                line = word.to_owned();
            } else {
                line = combined
            }
        }
        if !line.is_empty() {
            lines.push(shape(line, p.ink, self.definition, window));
        }
        if self.definition {
            lines.push(shape(
                "⌘ Click or F12 to go to definition".into(),
                p.sub,
                false,
                window,
            ));
        }
        let width =
            (lines.iter().map(|l| l.width).max().unwrap_or_default() + px(22.)).min(max_width);
        let height = px(18.) * lines.len() + px(14.);
        let x = (self.anchor.x - px(6.))
            .min(bounds.right() - width - px(6.))
            .max(bounds.left() + px(6.));
        let y = if self.anchor.y + height + px(22.) < bounds.bottom() {
            self.anchor.y + px(19.)
        } else {
            (self.anchor.y - height - px(15.)).max(bounds.top() + px(4.))
        };
        let rect = Bounds::new(point(x, y), size(width, height));
        window.paint_quad(fill(rect, p.rule).corner_radii(px(7.)));
        window.paint_quad(fill(rect.inset(px(1.)), p.bg).corner_radii(px(6.)));
        window.with_content_mask(
            Some(ContentMask {
                bounds: rect.inset(px(4.)),
            }),
            |win| {
                for (i, l) in lines.iter().enumerate() {
                    let _ = l.paint(
                        point(x + px(11.), y + px(7.) + px(18.) * i),
                        px(18.),
                        gpui::TextAlign::Left,
                        None,
                        win,
                        cx,
                    );
                }
            },
        );
    }
}
