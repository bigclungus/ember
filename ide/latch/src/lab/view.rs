use super::*;
use crate::ui::{bar, col, dot, row, space};
use gpui_component::{input::Input, tooltip::Tooltip};

fn button(
    id: &'static str,
    title: &'static str,
    enabled: bool,
    c: &Context<Latch>,
    action: impl Fn(&mut Latch, &mut Window, &mut Context<Latch>) + 'static,
) -> Stateful<Div> {
    let t = theme(c);
    row()
        .id(id)
        .h(px(25.))
        .px(px(7.))
        .rounded(px(4.))
        .flex_none()
        .text_color(if enabled { t.accent } else { t.faint })
        .when(enabled, |b| {
            b.cursor_pointer()
                .hover(move |b| b.bg(t.soft))
                .on_mouse_down(MouseButton::Left, |_, w, c| {
                    w.prevent_default();
                    c.stop_propagation();
                })
                .on_click(c.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    action(s, w, c);
                    c.notify();
                }))
        })
        .child(title)
}

fn details(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .min_w_0()
        .truncate()
        .child(text.clone())
        .id(id)
        .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c))
}

fn action(title: &'static str, op: Command, lab: &Lab, c: &Context<Latch>) -> Stateful<Div> {
    button(title, title, lab.authorized(op), c, move |s, w, c| {
        if matches!(op, Command::Reset | Command::Flash { .. } | Command::Upload) {
            s.lab.confirmation = Some(op);
        } else {
            s.run_lab_command(op, w, c);
        }
    })
}

impl Latch {
    fn connection(&self, c: &Context<Self>) -> Div {
        let lab = &self.lab;
        let account = lab.account.read(c);
        let t = theme(c);
        col().flex_1().min_w_0().child(
            col()
                .id("lab-login")
                .flex_1()
                .overflow_y_scroll()
                .px_3()
                .py_2()
                .gap_2()
                .child(
                    row()
                        .gap_2()
                        .child(dot(
                            if account.signing_in() {
                                t.amber
                            } else {
                                t.faint
                            },
                            7.,
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Tang Nano 20K"),
                        )
                        .child(bar(t))
                        .child(div().text_color(t.sub).child("Shared FPGA and UART")),
                )
                .child(div().text_color(t.sub).child(if account.signing_in() {
                    "Continue in your browser. The IDE will connect automatically."
                } else if lab.pending {
                    "Waiting for the previous board command to finish."
                } else if account.private() {
                    "Connect to the private Lab in your settings."
                } else {
                    "Sign in once for Lab and Chat. The session lasts 24 hours."
                }))
                .child(row().child(if account.signing_in() {
                    button("lab-cancel", "Cancel", true, c, |s, _, c| {
                        s.disconnect_lab(c)
                    })
                    .bg(t.soft)
                } else {
                    button("lab-login-action", "Sign in", !lab.pending, c, |s, w, c| {
                        s.sign_in(w, c)
                    })
                    .px_3()
                    .bg(t.select)
                    .font_weight(FontWeight::SEMIBOLD)
                }))
                .when_some(lab.bitstream.as_ref(), |b, img| {
                    b.child(format!("Packed · {}", img.summary))
                })
                .when_some(lab.firmware.as_ref(), |b, img| {
                    b.child(format!("Firmware · {}", img.summary))
                })
                .when_some(account.error().map(str::to_owned), |b, e| {
                    b.child(div().text_color(t.red).child(e))
                })
                .when_some(lab.alert.clone(), |b, a| {
                    b.child(div().text_color(t.red).child(a))
                }),
        )
    }

    fn deploy(&self, state: &State, c: &Context<Self>) -> impl IntoElement + use<> {
        let t = theme(c);
        let lab = &self.lab;
        let mut left = col()
            .id("lab-deploy")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .p_2()
            .gap(px(4.))
            .text_color(t.sub);
        if let Some(status) = self.flash_status() {
            let active = !lab.programming;
            return left
                .child(div().text_color(t.ink).child(if active {
                    "Build & Flash"
                } else {
                    "FPGA bitstream"
                }))
                .child(status)
                .when(active, |left| {
                    left.child(row().child(button(
                        "lab-stop-flash",
                        "Cancel Build & Flash",
                        true,
                        c,
                        |s, _, c| s.cancel_flash(c),
                    )))
                });
        }
        if let Some(op) = lab.confirmation {
            let prompt = match op {
                Command::Reset => "Reset the physical board now?",
                Command::Flash { persistent: true } => {
                    "Overwrite persistent flash? This image will run on power up."
                }
                Command::Flash { persistent: false } => {
                    "Replace the running design in SRAM until power off?"
                }
                _ => {
                    "Send raw bytes on UART? Only continue if a compatible bootloader is waiting. For a ROM image, rebuild the design instead."
                }
            };
            let payload = match op {
                Command::Upload => &lab.firmware,
                Command::Flash { .. } => &lab.bitstream,
                _ => &None,
            };
            return left
                .child(div().text_color(t.amber).child(prompt))
                .when_some(payload.as_ref(), |b, p| b.child(p.summary.clone()))
                .child(
                    row()
                        .child(
                            button(
                                "lab-confirm",
                                "Confirm",
                                lab.authorized(op),
                                c,
                                move |s, w, c| s.run_lab_command(op, w, c),
                            )
                            .bg(t.warm),
                        )
                        .child(button("lab-cancel", "Cancel", true, c, |s, _, _| {
                            s.lab.confirmation = None
                        })),
                );
        }
        left = left.child(
            row()
                .child(div().text_color(t.ink).child("FPGA bitstream"))
                .child(space())
                .child(action("Reset", Command::Reset, lab, c)),
        );
        if let Some(p) = &lab.bitstream {
            left = left.child(details("lab-fs", p.summary.clone())).child(
                row()
                    .child(action(
                        "Load SRAM…",
                        Command::Flash { persistent: false },
                        lab,
                        c,
                    ))
                    .when(state.persistent, |b| {
                        b.child(action(
                            "Write flash…",
                            Command::Flash { persistent: true },
                            lab,
                            c,
                        ))
                    }),
            );
        } else {
            left = left.child("Route and pack in Hardware to stage a design.");
        }
        left = left.child(
            row()
                .child(div().text_color(t.ink).child("UART firmware"))
                .child(space())
                .child(button(
                    "lab-file",
                    "Choose .bin…",
                    !lab.pending,
                    c,
                    |s, w, c| s.choose_firmware(w, c),
                )),
        );
        if let Some(p) = &lab.firmware {
            left = left
                .child(details("lab-bin", p.summary.clone()))
                .child(row().child(action("Send raw…", Command::Upload, lab, c)));
        }
        if !state.programmer {
            left = left.child(div().text_color(t.amber).child("Programmer unavailable."));
        }
        left
    }

    fn terminal(&self, state: &State, c: &Context<Self>) -> Div {
        let lab = &self.lab;
        let t = theme(c);
        let mut header = row()
            .flex_none()
            .px_2()
            .h(px(32.))
            .gap_1()
            .child(dot(if state.uart { t.green } else { t.faint }, 6.))
            .child(if state.uart {
                format!("UART · {} baud", state.baud)
            } else {
                "UART offline".into()
            })
            .child(space());
        header = header
            .child(
                button(
                    "lab-follow",
                    if lab.follow { "Following" } else { "Follow" },
                    true,
                    c,
                    |s, _, _| {
                        s.lab.follow = !s.lab.follow;
                        if s.lab.follow {
                            s.lab.scroll.scroll_to_bottom();
                        }
                    },
                )
                .when(lab.follow, |b| b.bg(t.select)),
            )
            .child(button(
                "lab-copy",
                "Copy",
                !lab.terminal.text.is_empty(),
                c,
                |s, _, c| {
                    c.write_to_clipboard(ClipboardItem::new_string(
                        s.lab.terminal.text.to_string(),
                    ));
                },
            ))
            .child(button(
                "lab-clear",
                "Clear",
                !lab.terminal.text.is_empty(),
                c,
                |s, _, _| {
                    s.lab.terminal.text = "".into();
                    s.lab.terminal.bytes.clear();
                    s.lab.terminal.interrupted = false;
                },
            ));
        let ending = match lab.ending {
            Ending::CrLf => "CRLF",
            Ending::Lf => "LF",
            Ending::Cr => "CR",
            Ending::None => "None",
        };
        col()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_l_1()
            .border_color(t.rule)
            .child(header)
            .child(
                div()
                    .id("lab-serial")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&lab.scroll)
                    .bg(t.dim)
                    .px_2()
                    .py_1()
                    .whitespace_normal()
                    .child(
                        gpui_component::label::Label::new(lab.terminal.text.clone())
                            .id("lab-uart-text")
                            .selectable(true)
                            .font_family(if cfg!(target_os = "macos") {
                                "Menlo"
                            } else if cfg!(windows) {
                                "Consolas"
                            } else {
                                "DejaVu Sans Mono"
                            }),
                    ),
            )
            .child(
                row()
                    .flex_none()
                    .gap_1()
                    .p_1()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&lab.line)
                                .aria_label("Send UART line")
                                .disabled(!state.mine || !state.uart),
                        ),
                    )
                    .child(
                        button("lab-eol", ending, true, c, |s, _, _| {
                            s.lab.ending = match s.lab.ending {
                                Ending::CrLf => Ending::Lf,
                                Ending::Lf => Ending::Cr,
                                Ending::Cr => Ending::None,
                                Ending::None => Ending::CrLf,
                            };
                        })
                        .tooltip(|w, c| Tooltip::new("Change line ending").build(w, c)),
                    )
                    .child(action("Send", Command::Line, lab, c)),
            )
    }

    pub fn lab_view(&self, width: f32, c: &Context<Self>) -> Div {
        let lab = &self.lab;
        let t = theme(c);
        let root = col()
            .flex_1()
            .min_w_0()
            .text_size(px(12.))
            .overflow_hidden();
        let Some(client) = &lab.client else {
            return root.child(self.connection(c));
        };
        let disconnect = button("lab-disconnect", "Sign out", !lab.pending, c, |s, _, c| {
            s.disconnect_lab(c)
        })
        .when(!lab.account.read(c).private(), |b| {
            b.tooltip(|w, c| Tooltip::new("Sign out of Lab and Chat").build(w, c))
        });
        let head = row()
            .flex_none()
            .h(px(34.))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(t.rule);
        let Some(state) = &lab.state else {
            return root
                .child(
                    head.child(dot(t.amber, 7.))
                        .child(client.label().to_owned())
                        .child(space())
                        .child(disconnect),
                )
                .child(
                    div()
                        .p_2()
                        .text_color(t.sub)
                        .child(lab.error.clone().unwrap_or_else(|| "Connecting…".into())),
                );
        };
        let status = if let Some(job) = &state.busy {
            format!(
                "{} · {job} in progress",
                state.holder.as_deref().unwrap_or("Board")
            )
        } else if let Some(holder) = &state.holder {
            format!(
                "{holder} has control · {}:{:02}",
                state.remaining / 60,
                state.remaining % 60
            )
        } else {
            "Available".to_owned()
        };
        let mut head = head
            .child(dot(
                if state.busy.is_some() {
                    t.amber
                } else {
                    t.green
                },
                7.,
            ))
            .child(
                div()
                    .id("lab-id")
                    .truncate()
                    .text_color(t.sub)
                    .child(state.me.clone()),
            )
            .child(bar(t))
            .child(div().truncate().child(status))
            .when(!state.queue.is_empty(), |b| {
                b.child(
                    div()
                        .truncate()
                        .text_color(t.sub)
                        .child(format!("Queue · {}", state.queue.join(", "))),
                )
            })
            .child(space());
        head = if state.mine || state.queued() {
            head.child(action(
                if state.mine { "Release" } else { "Leave queue" },
                Command::Release,
                lab,
                c,
            ))
        } else {
            head.child(
                action(
                    if state.holder.is_some() {
                        "Join queue"
                    } else {
                        "Take control"
                    },
                    Command::Take,
                    lab,
                    c,
                )
                .bg(t.select),
            )
        };
        head = head
            .child(
                button("lab-hdmi", "HDMI", true, c, |s, w, c| {
                    s.lab.show_preview = !s.lab.show_preview;
                    if s.lab.show_preview {
                        s.fetch_preview(w, c);
                    } else {
                        s.lab.clear_preview(w);
                    }
                })
                .debug_selector(|| "lab-hdmi".into())
                .tooltip(|w, c| Tooltip::new("Toggle HDMI preview").build(w, c))
                .when(lab.show_preview, |b| b.bg(t.select)),
            )
            .when(!state.mine && !state.queued(), |b| b.child(disconnect));
        let mut body = row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                col()
                    .h_full()
                    .w(px((width * 0.32).clamp(255., 370.)))
                    .flex_none()
                    .child(self.deploy(state, c)),
            )
            .child(self.terminal(state, c));
        if lab.show_preview {
            let video = div()
                .h_full()
                .w(px((width * 0.25).clamp(190., 540.)))
                .flex_none()
                .bg(rgb(0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(white());
            body = body.child(if let Some(frame) = &lab.preview {
                video.child(
                    img(frame.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
            } else {
                video.child(
                    div().p_2().whitespace_normal().text_center().child(
                        lab.preview_error
                            .clone()
                            .unwrap_or_else(|| "Connecting HDMI…".into()),
                    ),
                )
            });
        }
        let notice = lab.alert.as_deref().or(if lab.message.is_empty() {
            state
                .error
                .as_deref()
                .or_else(|| lab.account.read(c).error())
        } else {
            None
        });
        root.child(head)
            .child(body)
            .when(notice.is_some() || !lab.message.is_empty(), |b| {
                b.child(
                    div()
                        .id("lab-notice")
                        .flex_none()
                        .px_2()
                        .py_1()
                        .bg(t.dim)
                        .truncate()
                        .text_color(if notice.is_some() { t.amber } else { t.sub })
                        .child(notice.unwrap_or(&lab.message).to_owned())
                        .tooltip({
                            let text = notice.unwrap_or(&lab.message).to_owned();
                            move |w, c| Tooltip::new(text.clone()).build(w, c)
                        }),
                )
            })
    }
}
