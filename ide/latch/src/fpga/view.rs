use super::*;
use crate::ui::{btn, col, dot, glyph, icon, mono, row, rule, space};
use gpui_component::{input::Textarea, tooltip::Tooltip};

fn button(
    id: impl Into<ElementId>,
    action: Action,
    title: &'static str,
    c: &Context<Latch>,
) -> Stateful<Div> {
    btn(id, Op::Hw(action), c)
        .h(px(25.))
        .text_size(px(12.))
        .child(title)
}
fn picker(
    id: impl Into<ElementId>,
    kind: Pick,
    title: impl Into<SharedString>,
    c: &Context<Latch>,
) -> Stateful<Div> {
    let t = theme(c);
    btn(id, Op::Modal(Popup::Hardware(kind)), c)
        .h(px(25.))
        .text_size(px(12.))
        .bg(t.dim)
        .border_1()
        .border_color(t.rule)
        .child(div().truncate().child(title.into()))
        .child(space())
        .child(glyph("@chevron-down", 12., t.sub))
}
fn heading(text: &'static str, t: Palette) -> Div {
    row()
        .flex_none()
        .h(px(25.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.sub)
        .child(text)
}
fn section(id: &'static str, t: Palette) -> Stateful<Div> {
    col()
        .id(id)
        .overflow_y_scroll()
        .flex_1()
        .min_w_0()
        .h_full()
        .gap(px(5.))
        .px(px(15.))
        .py(px(9.))
        .border_r_1()
        .border_color(t.rule)
}
impl Latch {
    pub(crate) fn hardware_controls(&self, c: &Context<Self>) -> Div {
        let p = &self.fpga;
        let t = theme(c);
        let on = p.config.enabled;
        let route = p.config.route;
        let auto = p.auto;
        let reason = if p.stale() {
            "Rebuild after your edits".to_owned()
        } else {
            p.last
                .as_ref()
                .and_then(|r| r.build.pack_blocker.clone())
                .and_then(|s| s.lines().next().map(str::to_owned))
                .unwrap_or_else(|| {
                    if p.ready() {
                        "Pack and save .fs…".into()
                    } else {
                        "Complete place and route first".into()
                    }
                })
        };
        row()
            .flex_none()
            .gap(px(4.))
            .pr(px(6.))
            .when(!on, |b| {
                b.child(
                    button("enable-hw", Action::Enable, "Enable hardware", c)
                        .px(px(12.))
                        .text_color(t.accent)
                        .bg(t.select),
                )
            })
            .when(on, |b| {
                b.child(
                    button("route-mode", Action::Route, "Place & route", c)
                        .when(route, |b| b.bg(t.select).text_color(t.accent))
                        .child(dot(if route { t.green } else { t.faint }, 6.))
                        .tooltip(|w, c| {
                            Tooltip::new("Include nextpnr after synthesis").build(w, c)
                        }),
                )
                .child(
                    button(
                        "auto-hw",
                        Action::Auto,
                        if auto { "Auto on" } else { "Auto off" },
                        c,
                    )
                    .when(auto, |b| b.bg(t.select).text_color(t.accent))
                    .tooltip(|w, c| {
                        Tooltip::new("Build on idle using the current editor buffers").build(w, c)
                    }),
                )
                .child(
                    btn("build-hw", Op::Hw(Action::Build(route)), c)
                        .h(px(26.))
                        .px(px(10.))
                        .text_size(px(12.))
                        .bg(t.select)
                        .text_color(t.ink)
                        .child(glyph("hammer", 14., t.active))
                        .child(if p.queued {
                            "Queued"
                        } else if route {
                            "Build & route"
                        } else {
                            "Synthesize"
                        }),
                )
                .child(
                    button("pack-lab", Action::PackLab, "Pack → Lab", c)
                        .text_color(if p.ready() { t.accent } else { t.faint })
                        .tooltip(|w, c| {
                            Tooltip::new("Pack the current route for review and programming")
                                .build(w, c)
                        }),
                )
                .child(
                    button("pack-hw", Action::Pack, "Save .fs…", c)
                        .text_color(if p.ready() { t.accent } else { t.faint })
                        .tooltip(move |w, c| Tooltip::new(reason.clone()).build(w, c)),
                )
            })
    }
    pub(crate) fn hardware_body(&self, width: f32, c: &Context<Self>) -> Div {
        let p = &self.fpga;
        let t = theme(c);
        let mut head = row()
            .flex_none()
            .h(px(36.))
            .px(px(9.))
            .gap(px(3.))
            .border_b_1()
            .border_color(t.rule);
        for (i, (name, page)) in [
            ("Setup", Page::Setup),
            ("Board", Page::Board),
            ("Pins", Page::Pins),
            ("Results", Page::Summary),
            ("Issues", Page::Issues),
            ("Timing", Page::Timing),
            ("Log", Page::Logs),
            ("Outputs", Page::Files),
        ]
        .into_iter()
        .enumerate()
        {
            head = head.child(
                button(("hw-page", i), Action::Page(page), name, c)
                    .text_color(t.sub)
                    .when(page == Page::Issues, |mut b| {
                        let (errors, warnings) = p
                            .report()
                            .map(reports::Report::issue_counts)
                            .unwrap_or_default();
                        for (count, icon, color) in [
                            (errors, "@circle-x", t.red),
                            (warnings, "@triangle-alert", t.amber),
                        ] {
                            if count > 0 {
                                b = b.child(
                                    row()
                                        .gap(px(3.))
                                        .text_color(color)
                                        .child(glyph(icon, 13., color))
                                        .child(count.to_string()),
                                );
                            }
                        }
                        b.tooltip(|w, c| Tooltip::new("Hardware errors and warnings").build(w, c))
                    })
                    .when(p.page == page, |b| {
                        b.bg(t.select)
                            .text_color(t.accent)
                            .font_weight(FontWeight::MEDIUM)
                    }),
            )
        }
        let clock = format!("{} MHz", p.config.board.clock_mhz);
        head = head.child(space()).when(p.config.enabled, |b| {
            b.child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(p.indicator(t).unwrap_or(t.sub))
                    .child(p.status()),
            )
            .child(
                picker(
                    "hw-top",
                    Pick::Top,
                    if p.config.top.is_empty() {
                        "Choose top".to_owned()
                    } else {
                        p.config.top.clone()
                    },
                    c,
                )
                .max_w(px(144.))
                .tooltip(|w, c| Tooltip::new("Hardware top").build(w, c)),
            )
            .child(picker("hw-mhz", Pick::Frequency, clock, c).max_w(px(100.)))
        });
        let mut out = col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .text_size(px(12.5))
            .child(head);
        if let Some(msg) = p.error.as_deref().or(p.notice.as_deref()) {
            let error = p.error.is_some();
            let detail = msg.chars().take(440).collect::<String>();
            out = out.child(
                row()
                    .flex_none()
                    .h(px(26.))
                    .gap(px(7.))
                    .px(px(13.))
                    .bg(if error { t.warm } else { t.select })
                    .child(dot(if error { t.red } else { t.green }, 6.))
                    .child(
                        div()
                            .truncate()
                            .child(msg.lines().next().unwrap_or_default().to_owned()),
                    )
                    .child(space())
                    .child(
                        button("hw-notice", Action::Page(Page::Logs), "Log", c)
                            .text_color(t.accent)
                            .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c)),
                    ),
            );
        }
        if p.stale()
            && matches!(
                p.page,
                Page::Summary | Page::Issues | Page::Timing | Page::Logs | Page::Files
            )
        {
            out = out.child(
                row()
                    .flex_none()
                    .h(px(23.))
                    .px(px(14.))
                    .bg(t.warm)
                    .text_color(t.amber)
                    .child("Previous build · Design or settings changed"),
            );
        }
        match p.page {
            Page::Setup => out.child(self.hardware_setup(c)),
            Page::Board => out.child(self.board_library(width, c)),
            Page::Pins => out.child(self.pin_table(c)),
            Page::Logs => {
                let log = p.log();
                if log.is_empty() {
                    return out.child(self.no_report(c));
                }
                let mut lines = col()
                    .id("hw-log")
                    .overflow_y_scroll()
                    .overflow_x_scroll()
                    .flex_1()
                    .py(px(7.))
                    .px(px(14.))
                    .text_size(px(11.5))
                    .font_family(MONO);
                for line in log
                    .lines()
                    .rev()
                    .take(3000)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    let color = if line.contains("ERROR") || line.contains("FAIL") {
                        t.red
                    } else if line.contains("Warning") {
                        t.amber
                    } else {
                        t.sub
                    };
                    lines = lines.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(color)
                            .child(line.to_owned()),
                    );
                }
                out.child(
                    row()
                        .flex_none()
                        .px(px(12.))
                        .child("Last 3,000 lines")
                        .child(space())
                        .child(
                            button("copy-hw", Action::CopyLog, "Copy full log", c)
                                .text_color(t.accent),
                        ),
                )
                .child(lines)
            }
            Page::Files => out.child(self.build_artifacts(c)),
            Page::Summary | Page::Timing | Page::Issues => {
                if let Some(report) = p.report() {
                    if p.page == Page::Issues {
                        out.child(self.render_issues(report, c))
                    } else {
                        out.child(self.render_report(report, p.page == Page::Timing, c))
                    }
                } else {
                    out.child(self.no_report(c))
                }
            }
        }
    }
    fn hardware_setup(&self, c: &Context<Self>) -> Div {
        let p = &self.fpga;
        let t = theme(c);
        let d = p.dev();
        let board = &p.config.board;
        let setup=section("hardware-setup",t).child(heading("TARGET",t))
            .child(picker("hw-part",Pick::Device,d.part,c))
            .child(picker("hw-profile",Pick::Board,if board.name.is_empty(){"Select board profile…".to_owned()}else{board.name.clone()},c))
            .child(row().flex_none().gap(px(5.)).child(button("edit-board",Action::Page(Page::Board),"Board library",c).text_color(t.accent))
                .child(button("edit-pins",Action::Page(Page::Pins),"Pin constraints",c).text_color(t.accent)))
            .child(rule(t))
            .child(div().flex_none().text_color(t.sub).child(if p.config.enabled{
                "Choose your RTL top and target clock above. Synthesize to list ports, then assign pins to route."
            }else{"Enable hardware to build from your editor buffers. Hardware builds leave the simulation top and trace in place."}))
            .when(p.config.enabled,|b|b.child(button("disable-hw",Action::Enable,"Disable hardware",c).text_color(t.sub)));
        let mut metadata = section("hw-metadata", t).child(
            heading("DEVICE", t)
                .child(space())
                .child(format!("{} · {}", d.family, d.package)),
        );
        for (key, value) in d.resources {
            metadata = metadata.child(
                row()
                    .flex_none()
                    .child(div().text_color(t.sub).child(*key))
                    .child(space())
                    .child(mono(*value)),
            )
        }
        let mut tools = section("toolchain", t).child(heading("LOCAL TOOLCHAIN", t));
        for (i, (name, tool)) in [
            ("Yosys", &p.tools.yosys),
            ("nextpnr-himbaechel", &p.tools.nextpnr),
            ("gowin_pack", &p.tools.pack),
        ]
        .into_iter()
        .enumerate()
        {
            let detail = tool.as_ref().map_or_else(
                || "Missing · See setup-hardware.sh".into(),
                |path| path.display().to_string(),
            );
            tools = tools.child(
                row()
                    .id(("tool-path", i))
                    .flex_none()
                    .gap(px(7.))
                    .child(dot(if tool.is_some() { t.green } else { t.red }, 7.))
                    .child(name)
                    .child(space())
                    .child(div().text_color(t.sub).child(if tool.is_some() {
                        "Ready"
                    } else {
                        "Missing"
                    }))
                    .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c)),
            )
        }
        tools=tools.child(rule(t)).child(heading("WORKFLOW",t))
            .child(div().flex_none().text_color(t.sub).child("Place & route uses the selected device, CST and target clock. Packing is a separate export. Use Pack → Lab for manual programming, or Build & Flash to include the current firmware."))
            .child(div().flex_none().text_color(t.sub).child("Only build trusted projects."));
        row()
            .flex_1()
            .min_h_0()
            .child(setup)
            .child(metadata)
            .child(tools)
    }
    fn no_report(&self, c: &Context<Self>) -> Div {
        let p = &self.fpga;
        row()
            .flex_1()
            .justify_center()
            .gap(px(12.))
            .text_color(theme(c).sub)
            .child(if p.running.is_some() {
                p.status()
            } else {
                "Build to see hardware results.".to_owned()
            })
            .when(p.running.is_none(), |d| {
                d.child(
                    button("begin-synth", Action::Build(false), "Synthesize   ⌥⌘B", c)
                        .bg(theme(c).select)
                        .text_color(theme(c).accent),
                )
            })
    }
    fn board_library(&self, width: f32, c: &Context<Self>) -> Div {
        let t = theme(c);
        let p = &self.fpga;
        let profile = &p.config.board;
        let split = board_split(width, width * p.board_fraction);
        let profile_name = if profile.name.is_empty() {
            "Select a profile…".to_owned()
        } else {
            profile.name.clone()
        };
        // section() uses a zero flex basis. Override it explicitly so the
        // library receives its share of the dock even with long pin names.
        let library = section("board-library", t)
            .flex_none()
            .flex_basis(px(split))
            .child(heading("BOARD PROFILE", t))
            .child(picker("library-board", Pick::Board, profile_name, c))
            .child(
                row().flex_none().gap(px(4.))
                    .child(btn("save-profile", Op::Modal(Popup::Hardware(Pick::Store)), c)
                        .child("Save as…").bg(t.select).text_color(t.accent))
                    .child(button("load-profile", Action::Import(true), "Import JSON…", c))
                    .child(icon("open-library", "@folder-open", "Open boards folder", Op::Hw(Action::Library), c))
            )
            .child(div().text_color(t.sub).flex_none()
                .child(format!("{} · {} MHz", profile.device, profile.clock_mhz)))
            .when(!profile.notes.is_empty(), |b| b.child(div().flex_none().child(profile.notes.clone())))
            .child(rule(t))
            .child(div().text_color(t.sub).flex_none()
                .child("Click a package pin to label it. Save a profile with these labels, clock, part and your current CST to use it in other projects."))
            .child(div().text_color(t.sub).flex_none()
                .child("Selecting a profile never assigns ports. Use Pins to match names or wire them manually."));
        let mut pins = section("board-pins", t).child(
            heading("PACKAGE PINS", t)
                .child(space())
                .child(format!("{} labeled", profile.labels.len())),
        );
        let mut items = device::pins(p.dev()).iter().collect::<Vec<_>>();
        items.sort_by_key(|pin| {
            (
                !profile.labels.contains_key(pin.name),
                pin.name.parse::<u32>().unwrap_or(0),
            )
        });
        for (i, pin) in items.into_iter().enumerate() {
            let label = profile.labels.get(pin.name);
            pins = pins.child(
                btn(
                    ("label", i),
                    Op::Modal(Popup::Hardware(Pick::Label(pin.name.into()))),
                    c,
                )
                .h(px(25.))
                .gap(px(10.))
                .child(mono(pin.name).w(px(30.)))
                .child(
                    div()
                        .w(px(49.))
                        .text_color(t.sub)
                        .child(format!("Bank {}", pin.bank)),
                )
                .child(div().w(px(48.)).text_color(t.violet).child(if pin.clock {
                    "GCLK"
                } else {
                    ""
                }))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_color(if label.is_some() { t.accent } else { t.faint })
                        .child(label.cloned().unwrap_or_else(|| "Add label…".into())),
                )
                .child(
                    div()
                        .truncate()
                        .max_w(px(165.))
                        .text_color(t.sub)
                        .child(pin.function),
                ),
            );
        }
        row()
            .relative()
            .min_h_0()
            .flex_1()
            .child(library)
            .child(pins)
            .child(self.vertical_divider("board-split", Divider::Board, split, c))
    }

    fn pin_table(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let p = &self.fpga;
        let assignments = device::parse_cst(p.text());
        let count = p
            .ports()
            .iter()
            .filter(|port| {
                assignments
                    .iter()
                    .any(|a| a.port == port.name && !a.pin.is_empty() && !a.standard.is_empty())
            })
            .count();
        let mut panel=section("pin-table",t).child(heading("PORTS",t)
            .child(space()).child(format!("{} / {} assigned",count,p.ports().len())))
            .child(row().flex_none().gap(px(6.))
                .child(button("refresh-io",Action::Build(false),"Synthesize",c).bg(t.select).text_color(t.accent))
                .when(!p.config.board.cst.is_empty(),|b|b.child(button("apply-board",Action::Apply,"Apply matching names",c).text_color(t.accent)
                    .tooltip(|w,c|Tooltip::new("Fill free pins for matching port names in this board profile").build(w,c)))));
        if p.ports().is_empty() {
            panel=panel.child(div().flex_none().pt(px(15.)).text_color(t.sub).child("Synthesize the hardware top to list individual port bits. You can also paste or import constraints first."));
        }
        for (i, port) in p.ports().iter().enumerate() {
            let a = assignments.iter().find(|a| a.port == port.name);
            let pin = a.map_or("", |v| v.pin.as_str());
            let std = a.map_or("", |v| v.standard.as_str());
            let title = if pin.is_empty() {
                "Pin…".to_string()
            } else if let Some(label) = p.config.board.labels.get(pin) {
                format!("{pin} · {label}")
            } else {
                pin.to_owned()
            };
            let port_name = port.name.clone();
            panel = panel.child(
                row()
                    .flex_none()
                    .gap(px(6.))
                    .child(dot(
                        if std.is_empty() || pin.is_empty() {
                            t.amber
                        } else {
                            t.green
                        },
                        6.,
                    ))
                    .child(
                        mono(port_name.clone())
                            .flex_1()
                            .min_w_0()
                            .id(("pin-name", i))
                            .tooltip(move |w, c| Tooltip::new(port_name.clone()).build(w, c)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.sub)
                            .child(port.direction.clone()),
                    )
                    .child(
                        picker(("port-pin", i), Pick::Pin(port.name.clone()), title, c).w(px(123.)),
                    )
                    .child(
                        picker(
                            ("port-std", i),
                            Pick::Standard(port.name.clone()),
                            if std.is_empty() {
                                "IO_TYPE…".into()
                            } else {
                                std.to_owned()
                            },
                            c,
                        )
                        .w(px(112.)),
                    ),
            );
        }
        for issue in p.problems().into_iter().take(16) {
            panel = panel.child(div().flex_none().text_color(t.amber).child(issue))
        }
        let cst = section("constraints", t)
            .child(
                heading("GOWIN CST", t)
                    .child(space())
                    .child(
                        button("import-cst", Action::Import(false), "Import…", c)
                            .text_color(t.accent),
                    )
                    .child(
                        button("save-cst", Action::ExportCst, "Save as…", c).text_color(t.accent),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(97.))
                    .font_family("Menlo")
                    .text_size(px(12.))
                    .child(Textarea::new(&p.field).h_full()),
            )
            .child(div().text_color(t.sub).flex_none().child(
                "Saved per top. Check the board wiring and bank voltages before programming.",
            ));
        row().flex_1().min_h_0().child(panel).child(cst)
    }
    fn build_artifacts(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let Some(r) = &self.fpga.last else {
            return self.no_report(c);
        };
        let mut files = section("artifacts", t).child(
            heading("BUILD OUTPUTS", t).child(space()).child(format!(
                "{}  ·  {}  ·  {:.2} s",
                r.build.top, r.build.device, r.elapsed
            )),
        );
        for (i, (name, description)) in [
            ("synth.v", "Mapped Verilog"),
            ("synth.json", "Yosys netlist"),
            ("stats.json", "Cell statistics"),
            ("synth.ys", "Synthesis script"),
            ("synth.log", "Synthesis log"),
            ("pins.cst", "Staged constraints"),
            ("route.json", "Routed design"),
            ("report.json", "Timing and utilization"),
            ("design.svg", "Routed device view"),
            ("timing.sdf", "Delay annotation"),
            ("route.log", "Place and route log"),
            ("pack.log", "Packing log"),
            ("design.fs", "Bitstream"),
        ]
        .into_iter()
        .enumerate()
        {
            let Ok(info) = r.build.path(name).metadata() else {
                continue;
            };
            files = files.child(
                row()
                    .flex_none()
                    .gap(px(10.))
                    .child(mono(name).w(px(132.)))
                    .child(div().text_color(t.sub).child(description))
                    .child(space())
                    .child(mono(format!("{} KiB", info.len().div_ceil(1024))).text_color(t.sub))
                    .child(button(
                        ("file-reveal", i),
                        Action::Reveal(name),
                        "Reveal",
                        c,
                    ))
                    .when(name != "design.fs" && name != "pins.cst", |b| {
                        b.child(
                            button(("artifact", i), Action::Save(name), "Save as…", c)
                                .text_color(t.accent),
                        )
                    }),
            );
        }
        files = files.child(div().text_color(t.sub).flex_none().child(
            "These are temporary build files. Save a copy to keep it after the next build.",
        ));
        row().flex_1().min_h_0().child(files)
    }
}
