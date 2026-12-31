use super::*;
use crate::{
    Latch, Op, Palette, label, theme,
    ui::{btn, col, dot, glyph, mono, row, rule, space},
};
use gpui::{prelude::*, *};
use gpui_component::{scroll::Scrollbar, tooltip::Tooltip};

fn heading(label: &'static str, p: Palette) -> Div {
    row()
        .flex_none()
        .h(px(30.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
        .text_color(p.ink)
        .child(label)
}

fn number(value: impl Into<SharedString>, width: f32, color: Hsla) -> Div {
    mono(value)
        .text_size(px(11.))
        .text_color(color)
        .text_right()
        .flex_none()
        .w(px(width))
}

fn tint(values: f64, p: Palette) -> Hsla {
    if values < 0. { p.red } else { p.green }
}

fn meter(fraction: f64, color: Hsla, p: Palette) -> Div {
    let f = fraction.clamp(0., 1.) as f32;
    div()
        .h(px(6.))
        .flex_1()
        .bg(p.soft)
        .rounded(px(3.))
        .overflow_hidden()
        .when(f > 0., |d| {
            d.child(
                div()
                    .h_full()
                    .min_w(px(1.))
                    .w(relative(f))
                    .rounded(px(3.))
                    .bg(color),
            )
        })
}

fn clip(key: String, text: String) -> Stateful<Div> {
    div()
        .id(SharedString::from(key))
        .min_w_0()
        .flex_1()
        .overflow_hidden()
        .child(mono(text.clone()).text_size(px(11.5)))
        .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c))
}

fn clock_tag(clock: &Clock, p: Palette) -> Div {
    let color = tint(clock.slack(), p);
    row()
        .gap(px(5.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(dot(color, 6.))
        .child(if clock.slack() >= 0. { "Met" } else { "Missed" })
}

fn percent(f: f64) -> String {
    if f == 0. {
        "0%".to_owned()
    } else if f < 0.001 {
        "<0.1%".to_owned()
    } else {
        format!("{:.1}%", f * 100.)
    }
}

fn split(path: &CriticalPath, p: Palette) -> Div {
    let total = path.total();
    let route = path.routing();
    let f = if total > 0. {
        (route / total).clamp(0., 1.)
    } else {
        0.
    };
    col()
        .gap(px(5.))
        .flex_none()
        .child(
            div()
                .w_full()
                .rounded(px(3.))
                .h(px(6.))
                .overflow_hidden()
                .bg(p.violet)
                .child(div().bg(p.bus).h_full().w(relative(f as f32))),
        )
        .child(
            row()
                .text_size(px(11.))
                .text_color(p.sub)
                .gap(px(4.))
                .child(dot(p.bus, 6.))
                .child(format!("Route {route:.3} ns"))
                .child(space())
                .child(dot(p.violet, 6.))
                .child(format!("Other {:.3} ns", total - route)),
        )
}

impl Latch {
    fn source_link(&self, src: &Source, key: String, c: &Context<Self>) -> Div {
        let p = theme(c);
        let file = format!("{}:{}", label(&src.file), src.line);
        let full = format!("{}:{}", src.file.display(), src.line);
        let title = mono(file).min_w_0().flex_1().text_size(px(11.));
        let mut slot = div().flex_none().w(px(122.)).min_w_0();
        if let Some(i) = self.docs.iter().position(|d| d.path == src.file) {
            slot = slot.child(
                btn(SharedString::from(key), Op::Line(i, src.line), c)
                    .h(px(21.))
                    .w_full()
                    .text_color(p.accent)
                    .child(title)
                    .tooltip(move |w, c| Tooltip::new(full.clone()).build(w, c)),
            );
        } else {
            slot = slot.child(title.text_color(p.sub));
        }
        slot
    }

    fn place_usage(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let section = if r.routed {
            "Device utilization"
        } else {
            "Resource estimates"
        };
        let mut left = col().min_w_0().flex_1().px(px(14.)).pb(px(9.)).child(
            heading(section, p).child(space()).child(
                div()
                    .text_size(px(11.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.sub)
                    .child("Used / total"),
            ),
        );
        if r.resources.is_empty() {
            return left.child(
                div()
                    .p_1()
                    .text_color(p.sub)
                    .child("Device counts appear after place and route."),
            );
        }
        let show = self.collapsed.contains("report-show-all");
        let mut hidden = 0;
        for (i, resource) in r.resources.iter().enumerate() {
            if !show
                && (resource.used == 0 || matches!(resource.name.as_str(), "GND" | "GSR" | "VCC"))
            {
                hidden += 1;
                continue;
            }
            let f = resource.ratio();
            let color = match f {
                Some(x) if x > 1. => p.red,
                Some(x) if x > 0.85 => p.amber,
                _ => p.accent,
            };
            let amount = format!("{} / {}", resource.used, resource.available);
            left = left.child(
                row()
                    .flex_none()
                    .h(px(24.))
                    .gap(px(7.))
                    .child(
                        div()
                            .w(px(78.))
                            .min_w_0()
                            .child(clip(format!("resource-{i}"), resource.name.clone())),
                    )
                    .child(meter(f.unwrap_or(0.), color, p))
                    .child(number(amount, 93., p.ink))
                    .child(number(
                        f.map(percent).unwrap_or_else(|| "—".into()),
                        48.,
                        p.sub,
                    )),
            );
        }
        if hidden != 0 || show {
            left = left.child(
                row().child(
                    btn("report-unused", Op::Folder("report-show-all".into()), c)
                        .h(px(25.))
                        .text_color(p.accent)
                        .text_size(px(11.5))
                        .child(glyph(
                            if show { "@chevron-up" } else { "@chevron-down" },
                            12.,
                            p.accent,
                        ))
                        .child(if show {
                            "Show active resources".into()
                        } else {
                            format!("{hidden} more resources")
                        }),
                ),
            );
        }
        left
    }

    fn clock_overview(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let mut center = col()
            .flex_1()
            .min_w_0()
            .border_l_1()
            .border_r_1()
            .border_color(p.rule)
            .px(px(14.))
            .pb(px(10.));
        let Some(clock) = r.clocks.first() else {
            center = center
                .child(heading("Timing", p))
                .child(div().text_color(p.sub).child(if r.routed {
                    "No clock-to-clock path reported."
                } else {
                    "No routed timing data."
                }));
            if let Some(path) = r.paths.first() {
                center = center
                    .child(
                        row()
                            .h(px(31.))
                            .child("Longest path")
                            .child(space())
                            .child(number(format!("{:.3} ns", path.total()), 90., p.ink)),
                    )
                    .child(split(path, p));
            }
            return center;
        };
        let header = if r.clocks.len() > 1 {
            "Worst slack"
        } else {
            "Clock timing"
        };
        center = center
            .child(heading(header, p).child(space()).child(clock_tag(clock, p)))
            .child(
                row()
                    .gap(px(8.))
                    .text_color(p.sub)
                    .child(clip("worst-clock".into(), clock.name.clone()))
                    .child(number(
                        format!("{:.2} MHz target", clock.target),
                        124.,
                        p.sub,
                    )),
            )
            .child(
                row()
                    .gap(px(7.))
                    .flex_none()
                    .h(px(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(format!("{:.2} MHz", clock.achieved))
                    .child(space())
                    .child(
                        div()
                            .text_color(tint(clock.slack(), p))
                            .child(format!("{:+.3} ns", clock.slack())),
                    ),
            )
            .child(
                row()
                    .text_size(px(11.))
                    .text_color(p.sub)
                    .child("Fmax")
                    .child(space())
                    .child(if clock.opposite_edges {
                        "Half-cycle slack"
                    } else {
                        "Setup slack"
                    }),
            );
        if let Some(path) = r
            .paths
            .iter()
            .find(|v| v.slack.is_some() && parse::event(&v.from).1 == clock.name)
        {
            center = center
                .child(
                    row()
                        .flex_none()
                        .h(px(31.))
                        .child("Critical path")
                        .child(space())
                        .child(number(format!("{:.3} ns", path.total()), 88., p.ink)),
                )
                .child(split(path, p));
            if let Some(stage) = path.max_stage() {
                let what = if stage.net.is_empty() {
                    &stage.to
                } else {
                    &stage.net
                };
                let detail = format!("{}   ·   {} → {}", what, stage.from, stage.to);
                center = center.child(
                    row()
                        .h(px(28.))
                        .gap(px(5.))
                        .text_color(p.sub)
                        .child(
                            div()
                                .id("report-max-stage")
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(11.))
                                .child(format!("Slowest {} · {:.3} ns", stage.kind, stage.delay))
                                .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c)),
                        )
                        .when_some(stage.source.as_ref(), |d, src| {
                            d.child(self.source_link(src, "report-peak-link".into(), c))
                        }),
                );
            }
        }
        center
    }

    fn synthesis_stats(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let mut right = col().min_w_0().flex_1().px(px(14.)).pb(px(10.));
        let Some(s) = &r.stats else {
            return right.child(heading("Synthesis", p)).child(
                div()
                    .text_color(p.sub)
                    .child("No mapped netlist statistics."),
            );
        };
        right = right
            .child(
                heading("Yosys", p)
                    .child(space())
                    .child(format!("{} cells", s.cells)),
            )
            .child(
                row()
                    .h(px(23.))
                    .text_size(px(11.5))
                    .text_color(p.sub)
                    .child(format!("{} wires · {} bits", s.wires, s.wire_bits))
                    .child(space())
                    .child(format!("{} ports · {} bits", s.ports, s.port_bits)),
            );
        for (i, (kind, count)) in s.primitives.iter().enumerate() {
            right = right.child(
                row()
                    .h(px(22.))
                    .flex_none()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(90.))
                            .child(clip(format!("primitive-{i}"), kind.clone())),
                    )
                    .child(meter(*count as f64 / s.cells.max(1) as f64, p.bus, p))
                    .child(number(count.to_string(), 58., p.ink)),
            );
        }
        right
    }

    fn source_counts(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let total = r.stats.as_ref().map(|s| s.cells.max(1)).unwrap_or(1);
        let mut lines = col()
            .flex_1()
            .min_w_0()
            .border_l_1()
            .border_r_1()
            .border_color(p.rule)
            .px(px(14.))
            .pb(px(10.))
            .child(heading("Cells by RTL line", p));
        if r.sources.is_empty() {
            return lines.child(
                div()
                    .text_color(p.sub)
                    .child("No mapped cells have an RTL source location."),
            );
        }
        let count: usize = r.sources.iter().map(|(_, n)| *n).sum();
        lines = lines.child(
            row()
                .h(px(23.))
                .text_size(px(11.5))
                .text_color(p.sub)
                .child(format!("{count} of {total} cells linked to source")),
        );
        for (i, (source, n)) in r.sources.iter().enumerate().take(100) {
            lines = lines.child(
                row()
                    .h(px(24.))
                    .gap(px(5.))
                    .child(self.source_link(source, format!("mapped-src-{i}"), c))
                    .child(meter(*n as f64 / total as f64, p.violet, p))
                    .child(number(n.to_string(), 47., p.ink)),
            );
        }
        if r.sources.len() > 100 {
            lines = lines.child(
                div()
                    .text_size(px(11.))
                    .text_color(p.sub)
                    .child("Showing the 100 lines with the most cells."),
            );
        }
        lines
    }

    fn mapped_ports(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let mut ports = col()
            .flex_1()
            .min_w_0()
            .px(px(14.))
            .pb(px(10.))
            .child(heading("Top-level ports", p));
        if r.ports.is_empty() {
            return ports.child(div().text_color(p.sub).child("No ports reported."));
        }
        for (i, (name, direction, bits, loc)) in r.ports.iter().enumerate() {
            let title = if *bits > 1 {
                format!("{name} · {bits} bits")
            } else {
                name.clone()
            };
            ports = ports.child(
                row()
                    .h(px(24.))
                    .gap(px(4.))
                    .child(
                        div()
                            .text_color(p.sub)
                            .w(px(47.))
                            .text_size(px(11.))
                            .child(direction.clone()),
                    )
                    .child(clip(format!("mapped-port-{i}"), title))
                    .when_some(loc.as_ref(), |d, src| {
                        d.child(self.source_link(src, format!("mapped-io-{i}"), c))
                    }),
            );
        }
        ports
    }

    pub(crate) fn render_issues(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let body = col().flex_1().min_w_0().overflow_hidden();
        if r.issues.is_empty() {
            return body
                .items_center()
                .justify_center()
                .text_color(p.sub)
                .child("No errors or warnings in this build.");
        }
        let state = &self.fpga.issue_list;
        let rows = list(
            state.clone(),
            c.processor(|s, i, _, c| s.issue_row(i, c).into_any_element()),
        )
        .size_full();
        body.relative()
            .child(rows)
            .child(Scrollbar::vertical(state))
    }

    fn issue_row(&self, i: usize, c: &Context<Self>) -> Div {
        let p = theme(c);
        let Some(issue) = self.fpga.report().and_then(|r| r.issues.get(i)) else {
            return div();
        };
        let (severity, icon, color) = if issue.error {
            ("Error", "@circle-x", p.red)
        } else {
            ("Warning", "@triangle-alert", p.amber)
        };
        row()
            .flex_none()
            .w_full()
            .items_start()
            .px(px(14.))
            .py(px(6.))
            .gap(px(10.))
            .border_b_1()
            .border_color(p.rule)
            .child(
                row()
                    .flex_none()
                    .w(px(74.))
                    .gap(px(5.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(glyph(icon, 14., color))
                    .child(severity),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(78.))
                    .text_color(p.sub)
                    .child(issue.stage),
            )
            .child(div().min_w_0().flex_1().child(issue.message.clone()))
            .when_some(issue.source.as_ref(), |d, s| {
                d.child(self.source_link(s, format!("issue-{i}"), c))
            })
    }

    fn report_summary(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let stack = col().flex_none().w_full();
        if r.resources.is_empty() && r.clocks.is_empty() && r.paths.is_empty() {
            if r.stats.is_none() && r.failed {
                return stack.child(
                    row()
                        .px(px(14.))
                        .py(px(12.))
                        .gap(px(8.))
                        .text_color(p.sub)
                        .child("Build stopped before results were available.")
                        .child(
                            btn(
                                "view-issues",
                                Op::Hw(crate::fpga::Action::Page(crate::fpga::Page::Issues)),
                                c,
                            )
                            .bg(p.select)
                            .text_color(p.accent)
                            .child("View issues"),
                        ),
                );
            }
            return stack.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .w_full()
                    .child(self.synthesis_stats(r, c))
                    .child(self.source_counts(r, c))
                    .child(self.mapped_ports(r, c)),
            );
        }
        stack.child(
            div()
                .flex()
                .flex_row()
                .flex_none()
                .w_full()
                .child(self.place_usage(r, c))
                .child(self.clock_overview(r, c))
                .child(self.synthesis_stats(r, c)),
        )
    }

    fn timing_view(&self, r: &Report, c: &Context<Self>) -> Div {
        let p = theme(c);
        let mut stack = col().w_full().flex_none();
        if !r.clocks.is_empty() {
            stack = stack.child(
                row()
                    .px(px(14.))
                    .h(px(26.))
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(p.sub)
                    .child(div().flex_1().child("Clock domain"))
                    .child(number("Target (MHz)", 118., p.sub))
                    .child(number("Fmax (MHz)", 118., p.sub))
                    .child(number("Budget (ns)", 118., p.sub))
                    .child(number("Slack (ns)", 118., p.sub))
                    .child(div().w(px(97.))),
            );
        }
        for (i, clock) in r.clocks.iter().enumerate() {
            stack = stack.child(
                row()
                    .h(px(27.))
                    .px(px(14.))
                    .flex_none()
                    .child(clip(format!("clock-{i}"), clock.name.clone()))
                    .child(number(format!("{:.2}", clock.target), 118., p.sub))
                    .child(number(format!("{:.2}", clock.achieved), 118., p.ink))
                    .child(number(format!("{:.3}", clock.budget()), 118., p.sub))
                    .child(number(
                        format!("{:+.3}", clock.slack()),
                        118.,
                        tint(clock.slack(), p),
                    ))
                    .child(row().w(px(97.)).justify_end().child(clock_tag(clock, p))),
            );
        }
        if r.clocks.is_empty() {
            stack = stack.child(div().px(px(14.)).py(px(8.)).text_color(p.sub).child(
                if r.routed {
                    "No synchronous path was timed. Asynchronous paths have no setup slack."
                } else {
                    "Timing data requires a routed design. Check the build log."
                },
            ));
        }
        stack = stack.child(rule(p));
        for (i, path) in r.paths.iter().enumerate() {
            let key = format!("report-path-{i}");
            let open = (i == 0) != self.collapsed.contains(&key);
            let title = format!("{} → {}", path.from, path.to);
            let summary = format!("{:.3} ns", path.total());
            stack = stack.child(
                btn(("report-path", i), Op::Folder(key), c)
                    .rounded_none()
                    .h(px(31.))
                    .px(px(12.))
                    .w_full()
                    .bg(p.dim)
                    .child(glyph(
                        if open {
                            "@chevron-down"
                        } else {
                            "@chevron-right"
                        },
                        13.,
                        p.sub,
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("Path {}", i + 1)),
                    )
                    .child(clip(format!("path-clock-{i}"), title))
                    .child(dot(p.bus, 6.))
                    .child(format!("Route {:.3} ns", path.routing()))
                    .child(number(summary, 92., p.ink))
                    .child(if let Some(slack) = path.slack {
                        number(format!("{slack:+.3} ns slack"), 125., tint(slack, p))
                    } else {
                        number("Unconstrained", 125., p.sub)
                    }),
            );
            if !open {
                continue;
            }
            let peak = path.max_stage().map_or(1., |s| s.delay.max(0.001));
            let mut elapsed = 0.;
            for (j, stage) in path.stages.iter().enumerate() {
                elapsed += stage.delay;
                let color = if stage.kind == "routing" {
                    p.bus
                } else {
                    p.violet
                };
                let name = if stage.net.is_empty() {
                    stage.to.clone()
                } else {
                    stage.net.clone()
                };
                let detail = format!("{} → {}", stage.from, stage.to);
                let info = if stage.net.is_empty() {
                    detail
                } else {
                    format!("{}  ·  {detail}", stage.net)
                };
                stack = stack.child(
                    row()
                        .h(px(26.))
                        .px(px(14.))
                        .flex_none()
                        .gap(px(8.))
                        .when(stage.delay == peak, |d| d.bg(p.select))
                        .child(number((j + 1).to_string(), 22., p.faint))
                        .child(
                            mono(stage.kind.clone())
                                .text_size(px(11.))
                                .text_color(color)
                                .w(px(75.)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("step-{i}-{j}")))
                                .flex_1()
                                .min_w_0()
                                .child(mono(name))
                                .tooltip(move |w, c| Tooltip::new(info.clone()).build(w, c)),
                        )
                        .child(row().w(px(105.)).child(meter(stage.delay / peak, color, p)))
                        .child(number(format!("{:.3} ns", stage.delay), 83., p.ink))
                        .child(number(format!("Σ {elapsed:.3} ns"), 99., p.sub))
                        .child(if let Some(src) = &stage.source {
                            self.source_link(src, format!("path-src-{i}-{j}"), c)
                        } else {
                            div().w(px(122.))
                        }),
                );
            }
        }
        stack
    }

    pub(crate) fn render_report(&self, r: &Report, timing: bool, c: &Context<Self>) -> Div {
        let key = if timing {
            "report-timing"
        } else {
            "report-summary"
        };
        col().flex_1().min_w_0().overflow_hidden().child(
            col()
                .id(key)
                .size_full()
                .overflow_y_scroll()
                .child(if timing {
                    self.timing_view(r, c)
                } else {
                    self.report_summary(r, c)
                }),
        )
    }
}
