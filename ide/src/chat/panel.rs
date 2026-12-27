//! Right-side chat. Keep the conversation scroll separate from the composer.
use super::*;

fn caption(label: &'static str) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .text_size(px(11.))
        .child(label)
}

fn primary(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    cx: &mut Cx,
    action: impl Fn(&mut Ide, &mut Window, &mut Cx) + 'static,
) -> gpui::Stateful<Div> {
    row()
        .id(id)
        .w_full()
        .h(px(34.))
        .justify_center()
        .flex_none()
        .gap_2()
        .rounded(px(6.))
        .bg(rgb(ORANGE))
        .text_color(rgb(0x241710))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|b| b.bg(rgb(0xffab87)))
        .child(glyph(icon, 15., 0x241710))
        .child(label)
        .on_click(cx.listener(move |s, _, w, cx| {
            action(s, w, cx);
            cx.notify()
        }))
}

fn status(c: &Chat) -> Div {
    let busy = c.running.is_some();
    row()
        .flex_none()
        .w_full()
        .gap_2()
        .text_color(rgb(MUTED))
        .child(glyph(
            if busy { "clock" } else { "info" },
            14.,
            if busy { ORANGE } else { MUTED },
        ))
        .child(div().flex_1().min_w_0().child(c.status.clone()))
}

fn failure(message: &str, cx: &mut Cx) -> Div {
    col()
        .flex_none()
        .w_full()
        .px_2()
        .pb_2()
        .rounded(px(6.))
        .bg(rgb(0x2b1e26))
        .border_1()
        .border_color(rgb(0x664047))
        .child(
            row()
                .gap_2()
                .child(glyph("error", 15., RED))
                .child(
                    div()
                        .flex_1()
                        .text_color(rgb(RED))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Request failed"),
                )
                .child(tool(
                    "chat-dismiss-error",
                    "close",
                    "Dismiss failed turn",
                    cx,
                    |s, _, _| s.chat.clear_turn(),
                )),
        )
        .child(
            div()
                .id("chat-error-detail")
                .max_h(px(72.))
                .overflow_y_scroll()
                .line_height(px(18.))
                .child(message.to_owned()),
        )
}

fn chat_title(label: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(17.))
        .child(label)
}

impl Ide {
    fn chat_header(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let detail = c.config || c.preview.is_some() || c.diff.is_some();
        let title = if c.config {
            "Chat settings"
        } else if c.preview.is_some() {
            "Workspace preview"
        } else if c.diff.is_some() {
            "Review changes"
        } else {
            "Chat"
        };
        let mut bar = row()
            .flex_none()
            .w_full()
            .h(px(36.))
            .px_2()
            .gap_1()
            .bg(rgb(BASE))
            .border_b_1()
            .border_color(rgb(EDGE));
        if detail {
            bar = bar.child(tool(
                "chat-back",
                "arrow-left",
                "Back to chat",
                cx,
                |s, w, cx| {
                    if s.chat.config && s.chat.connection.is_none() {
                        s.chat.cancel();
                        s.chat.status.clear();
                    }
                    s.chat.config = false;
                    s.chat.diff = None;
                    s.chat.preview = None;
                    if s.chat.connection.is_some() {
                        s.chat.question.update(cx, |ed, cx| ed.focus(w, cx));
                    }
                },
            ));
        } else {
            bar = bar.child(div().px_1().child(glyph("comment-discussion", 15., ORANGE)));
        }
        bar = bar.child(
            div()
                .flex_1()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        );
        if !detail {
            if c.connection.is_some() {
                bar = bar.child(tool(
                    "chat-new",
                    "comment-add",
                    "New chat",
                    cx,
                    |s, w, cx| {
                        s.chat.clear();
                        s.chat.question.update(cx, |ed, cx| {
                            ed.set_value("", w, cx);
                            ed.focus(w, cx);
                        });
                    },
                ));
            }
            if c.connection.is_some() || c.running.is_none() {
                bar = bar.child(tool(
                    "chat-settings",
                    "settings-gear",
                    "Chat settings",
                    cx,
                    |s, _, _| {
                        s.chat.config = true;
                        if s.chat.connection.is_none() {
                            s.chat.status.clear();
                        }
                    },
                ));
            }
        }
        bar.child(tool("chat-close", "close", "Close chat", cx, |s, w, cx| {
            s.close_chat(w, cx)
        }))
    }

    fn chat_sign_in(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let busy = c.running.is_some();
        let mut body = col()
            .w_full()
            .max_w(px(300.))
            .flex_none()
            .gap_3()
            .items_center()
            .child(
                row()
                    .size(px(48.))
                    .justify_center()
                    .rounded(px(14.))
                    .bg(rgb(0x33221f))
                    .child(glyph("sparkle", 26., ORANGE)),
            )
            .child(chat_title(if busy {
                "Continue in your browser"
            } else {
                "Chat with Ember"
            }));
        if busy {
            body = body
                .child(
                    div()
                        .text_center()
                        .text_color(rgb(TEXT))
                        .line_height(px(20.))
                        .child(c.status.clone()),
                )
                .child(command(
                    "chat-cancel",
                    "close",
                    "Cancel sign-in",
                    cx,
                    |s, _, _| {
                        s.chat.cancel();
                        s.chat.status.clear();
                    },
                ));
        } else {
            body=body
              .child(div().text_center().text_size(px(13.)).line_height(px(20.)).text_color(rgb(MUTED))
                .child("Ask about your project, explain a build error or review a suggested edit."))
              .child(primary("pocket-id","Sign in with Pocket ID","sign-in",cx,|s,w,cx| s.chat.sign_in(w,cx)))
              .child(div().text_center().line_height(px(18.)).text_color(rgb(MUTED))
                  .child("Opens your browser. Workspace context is included when you send a message."));
            if !c.status.is_empty() {
                body = body.child(status(c));
            }
        }
        col().flex_1().min_h_0().child(
            col()
                .id("chat-welcome")
                .size_full()
                .overflow_y_scroll()
                .p_5()
                .items_center()
                .child(div().flex_1())
                .child(body)
                .child(div().flex_1()),
        )
    }

    fn chat_settings(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let mut form = col().w_full().gap_3().p_4().flex_none();
        if let Some(conn) = &c.connection {
            let pocket = conn.relay.base == super::login::RELAY;
            form = form.child(caption("CONNECTION")).child(
                row()
                    .flex_none()
                    .gap_2()
                    .child(glyph("account", 16., GREEN))
                    .child(div().min_w_0().flex_1().truncate().child(if pocket {
                        "Pocket ID"
                    } else {
                        "Custom relay"
                    }))
                    .child(
                        command(
                            "chat-off",
                            "sign-out",
                            if pocket { "Sign out" } else { "Disconnect" },
                            cx,
                            |s, w, cx| {
                                if let Some(connection) = s.chat.connection.take() {
                                    std::thread::spawn(move || connection.relay.disconnect());
                                }
                                s.chat = Chat::new(w, cx);
                            },
                        )
                        .text_color(rgb(RED)),
                    ),
            );
            if !pocket {
                form = form.child(div().text_color(rgb(MUTED)).child(conn.relay.base.clone()));
            }
            form = form
                .child(div().h(px(1.)).bg(rgb(EDGE)).my_2())
                .child(caption("CUSTOM MODEL"))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child("Add a model by ID if it isn’t in the list."),
                )
                .child(
                    Input::new(&c.custom)
                        .aria_label("Custom model ID")
                        .cleanable(true),
                )
                .child(row().child(command(
                    "chat-add-model",
                    "add",
                    "Use model",
                    cx,
                    |s, w, cx| s.chat.add_model(w, cx),
                )));
        } else {
            let busy = c.running.is_some();
            form=form.child(caption("CUSTOM RELAY"))
                .child(div().text_color(rgb(MUTED)).line_height(px(18.)).child("Use a trusted RelayPool endpoint over HTTPS or localhost. Your token stays in memory."))
                .child(Input::new(&c.base).prefix(glyph("link",15., MUTED)).aria_label("Relay URL").disabled(busy))
                .child(Input::new(&c.key).prefix(glyph("key",15., MUTED)).aria_label("API token").disabled(busy))
                .child(primary("relay-connect",if busy {"Cancel"} else {"Connect"}, if busy {"close"} else {"plug"},cx,|s,w,cx|{
                    if s.chat.running.is_some(){s.chat.cancel();}else{s.chat.connect(w,cx);}
                }));
        }
        if !c.status.is_empty() {
            form = form.child(status(c));
        }
        col().flex_1().min_h_0().child(
            div()
                .id("chat-settings-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(form),
        )
    }

    fn preview_workspace(&mut self) {
        self.chat.preview = Some(relay::workspace_context(
            &self.attachments(),
            &self.project.entry,
            &self.chat_diagnostics(),
        ));
    }

    fn workspace_preview(&self, context: &serde_json::Value) -> gpui::Stateful<Div> {
        let mut body=col().id("chat-preview").flex_1().min_h_0().overflow_y_scroll()
            .p_3().gap_3()
            .child(div().flex_none().line_height(px(18.)).text_color(rgb(MUTED))
                .child(if self.chat.agent {
                    "Agent can read all workspace files. The first request includes the excerpts below, recent messages and reference material."
                } else {
                    "Your message includes the excerpts below, recent messages and reference material."
                }));
        if let Some(d) = context["diagnostics"].as_str().filter(|s| !s.is_empty()) {
            body = body.child(caption("BUILD DIAGNOSTICS")).child(
                div()
                    .flex_none()
                    .font_family(MONO)
                    .text_color(rgb(RED))
                    .child(d.to_string()),
            );
        }
        if let Some(files) = context["files"].as_array() {
            if files.is_empty() {
                body = body.child(caption("NO WORKSPACE FILES"));
            }
            for file in files {
                let path = file["path"].as_str().unwrap_or_default();
                let code = file["code"].as_str().unwrap_or_default();
                let mut heading = row()
                    .gap_2()
                    .px_2()
                    .h(px(29.))
                    .bg(rgb(ACTIVE))
                    .child(glyph("file-code", 14., MUTED))
                    .child(div().flex_1().min_w_0().truncate().child(path.to_string()));
                if file["truncated"] == true {
                    heading = heading.child(caption("EXCERPT"));
                }
                body = body.child(
                    col()
                        .w_full()
                        .flex_none()
                        .rounded(px(5.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(rgb(EDGE))
                        .bg(rgb(BASE))
                        .child(heading)
                        .child(
                            div()
                                .p_2()
                                .font_family(MONO)
                                .line_height(px(18.))
                                .child(code.to_string()),
                        ),
                );
            }
        }
        if let Some(n) = context["omitted_files"].as_u64().filter(|n| *n > 0) {
            body = body.child(
                div()
                    .flex_none()
                    .text_color(rgb(MUTED))
                    .child(format!("{n} other files omitted.")),
            );
        }
        body
    }

    fn chat_intro(&self, cx: &mut Cx) -> Div {
        let empty = self.project.files.is_empty();
        let starters = if empty {
            [
                (
                    "file-code",
                    "Write a first program",
                    "Show me how to write my first Ember program.",
                ),
                (
                    "chip",
                    "Explore EmberCPU",
                    "Explain EmberCPU registers and memory with a small example.",
                ),
                (
                    "book",
                    "Learn assembly",
                    "Show how an Ember function translates to EmberASM.",
                ),
            ]
        } else {
            [
                (
                    "files",
                    "Explain this workspace",
                    "Explain how this workspace works, starting with its entry point.",
                ),
                (
                    "debug",
                    "Investigate a build error",
                    "Inspect the latest diagnostics and explain how to fix them.",
                ),
                (
                    "checklist",
                    "Review my code",
                    "Review this workspace for bugs and point me to the relevant lines.",
                ),
            ]
        };
        let mut body = col()
            .w_full()
            .flex_none()
            .pt_4()
            .gap_2()
            .child(glyph("sparkle", 23., ORANGE))
            .child(chat_title("Where should we start?"))
            .child(
                div()
                    .mb_2()
                    .text_color(rgb(MUTED))
                    .child(if self.chat.agent {
                        "Agent can read your files, check examples and propose edits for review."
                    } else {
                        "Ask a question or choose a starting point."
                    }),
            );
        for (icon, label, prompt) in starters {
            body = body.child(
                row()
                    .id(label)
                    .w_full()
                    .h(px(36.))
                    .flex_none()
                    .px_2()
                    .gap_2()
                    .rounded(px(6.))
                    .bg(rgb(BASE))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(ACTIVE)).border_color(rgb(0x455165)))
                    .child(glyph(icon, 15., MUTED))
                    .child(div().flex_1().child(label))
                    .child(glyph("arrow-right", 13., MUTED))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.chat.question.update(cx, |ed, cx| {
                            ed.set_value(prompt, w, cx);
                            ed.focus(w, cx);
                        })
                    })),
            );
        }
        body
    }

    fn composer(&self, conn: &Connection, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let busy = c.running.is_some();
        let mut box_area = col().w_full().flex_none().gap_2().px_3().pb_3().pt_2();
        if !c.review.is_empty() {
            box_area = box_area.child(
                command(
                    "relay-review",
                    "diff",
                    format!("Review changes ({})", c.review.len()),
                    cx,
                    |s, _, _| {
                        s.chat.diff = s.chat.review.first().map(Patch::diff);
                    },
                )
                .text_color(rgb(ORANGE))
                .h(px(30.))
                .justify_center(),
            );
        }
        if !c.status.is_empty() {
            box_area = box_area.child(status(c));
        }
        if let Some(message) = &c.failure {
            box_area = box_area.child(failure(message, cx));
        }
        let mode = |agent: bool, label: &'static str, cx: &mut Cx| {
            let active = agent == c.agent;
            row()
                .id(label)
                .h(px(24.))
                .px_2()
                .gap_1()
                .rounded(px(4.))
                .cursor_pointer()
                .when(active, |b| b.bg(rgb(ACTIVE)))
                .when(!active, |b| {
                    b.text_color(rgb(MUTED)).hover(|b| b.bg(rgb(0x212834)))
                })
                .child(glyph(
                    if agent { "robot" } else { "comment" },
                    14.,
                    if active { ORANGE } else { MUTED },
                ))
                .child(label)
                .tooltip(tip(if agent {
                    "Check code and propose edits for review"
                } else {
                    "Ask without tools"
                }))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.chat.agent = agent;
                    cx.notify();
                }))
        };
        let editor = col()
            .flex_none()
            .gap_1()
            .bg(rgb(0x191e28))
            .border_1()
            .border_color(rgb(0x414b5e))
            .rounded(px(9.))
            .p_2()
            .child(
                Textarea::new(&c.question)
                    .appearance(false)
                    .bordered(false)
                    .aria_label("Chat message"),
            )
            .child(
                row()
                    .w_full()
                    .gap_1()
                    .child(
                        row()
                            .bg(rgb(BG))
                            .rounded(px(5.))
                            .p(px(2.))
                            .child(mode(false, "Ask", cx))
                            .child(mode(true, "Agent", cx)),
                    )
                    .child(div().flex_1())
                    .when(!c.last.is_empty() && !busy, |r| {
                        r.child(tool(
                            "chat-reuse",
                            "refresh",
                            "Reuse last question",
                            cx,
                            |s, w, cx| {
                                s.chat.question.update(cx, |ed, cx| {
                                    ed.set_value(s.chat.last.clone(), w, cx);
                                    ed.focus(w, cx);
                                });
                            },
                        ))
                    })
                    .child(
                        row()
                            .id("chat-submit")
                            .size(px(29.))
                            .flex_none()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .justify_center()
                            .bg(rgb(if busy { RED } else { ORANGE }))
                            .hover(|d| d.bg(rgb(0xffb698)))
                            .child(glyph(
                                if busy { "debug-stop" } else { "arrow-up" },
                                17.,
                                0x211711,
                            ))
                            .tooltip(tip(if busy {
                                "Stop response"
                            } else {
                                "Enter to send · Shift Enter for a new line"
                            }))
                            .on_click(cx.listener(|s, _, w, cx| {
                                if s.chat.running.is_some() {
                                    s.chat.cancel();
                                    cx.notify();
                                } else {
                                    s.ask_chat(w, cx);
                                }
                            })),
                    ),
            );
        let selectors = row()
            .w_full()
            .gap_2()
            .flex_none()
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap_1()
                    .child(caption("MODEL"))
                    .child(
                        Select::new(&conn.model)
                            .id("chat-model")
                            .accessibility_label("Chat model")
                            .search_placeholder("Find a model…")
                            .menu_width(px(270.))
                            .menu_max_h(px(278.))
                            .small()
                            .w_full(),
                    ),
            )
            .child(
                col()
                    .flex_none()
                    .w(px(110.))
                    .gap_1()
                    .child(caption("REASONING"))
                    .child(
                        Select::new(&conn.effort)
                            .id("chat-effort")
                            .accessibility_label("Reasoning effort")
                            .menu_width(px(148.))
                            .small()
                            .w_full(),
                    ),
            );
        box_area
            .child(
                row()
                    .id("chat-workspace")
                    .gap_2()
                    .w_full()
                    .h(px(22.))
                    .cursor_pointer()
                    .text_color(rgb(MUTED))
                    .text_size(px(11.))
                    .hover(|r| r.text_color(rgb(TEXT)))
                    .child(glyph("files", 13., MUTED))
                    .child(div().min_w_0().flex_1().truncate().child(if c.agent {
                        "Agent can read workspace files"
                    } else {
                        "Workspace included"
                    }))
                    .child(glyph("eye", 14., MUTED))
                    .child("Preview")
                    .tooltip(tip("Preview workspace context"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.preview_workspace();
                        cx.notify();
                    })),
            )
            .child(editor)
            .child(selectors)
    }

    pub(crate) fn chat_panel(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let pane = col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(12.))
            .child(self.chat_header(cx));
        if c.config {
            return pane.child(self.chat_settings(cx));
        }
        let Some(conn) = &c.connection else {
            return pane.child(self.chat_sign_in(cx));
        };
        if let Some(diff) = &c.diff {
            let path = c.review.first().map(|p| p.path.clone()).unwrap_or_default();
            return pane
                .child(div().p_3().truncate().font_family(MONO).child(path))
                .child(
                    col()
                        .id("chat-diff")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .px_3()
                        .font_family(MONO)
                        .children(diff.lines().map(|line| {
                            let color = if line.starts_with('+') {
                                GREEN
                            } else if line.starts_with('-') {
                                RED
                            } else if line.starts_with("@@") {
                                MUTED
                            } else {
                                TEXT
                            };
                            div()
                                .whitespace_nowrap()
                                .flex_none()
                                .text_color(rgb(color))
                                .child(line.to_owned())
                        })),
                )
                .child(
                    row()
                        .flex_none()
                        .p_3()
                        .gap_2()
                        .justify_end()
                        .child(
                            command("chat-reject", "discard", "Discard", cx, |s, w, cx| {
                                s.review_chat(false, w, cx)
                            })
                            .text_color(rgb(RED)),
                        )
                        .child(
                            command("chat-apply", "check", "Apply to buffer", cx, |s, w, cx| {
                                s.review_chat(true, w, cx)
                            })
                            .text_color(rgb(GREEN)),
                        ),
                );
        }
        if let Some(preview) = &c.preview {
            return pane.child(self.workspace_preview(preview));
        }
        let mut body = col()
            .id("chat-messages")
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .p_3()
            .overflow_y_scroll()
            .track_scroll(&c.scroll);
        if c.history.is_empty() && c.prompt.is_empty() && c.failure.is_none() {
            body = body.child(self.chat_intro(cx));
        }
        let question = |q: &str| {
            div()
                .flex_none()
                .ml_5()
                .rounded(px(9.))
                .bg(rgb(0x242d3b))
                .px_3()
                .py_2()
                .text_size(px(13.))
                .line_height(px(19.))
                .child(q.to_owned())
        };
        for (i, (q, a)) in c.history.iter().enumerate() {
            body = body.child(question(q)).child(
                row()
                    .gap_2()
                    .flex_none()
                    .child(glyph("sparkle", 15., ORANGE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Ember"))
                    .child(div().flex_1())
                    .child(tool(
                        format!("chat-copy-{i}"),
                        "copy",
                        "Copy response",
                        cx,
                        move |s, _, cx| {
                            if let Some((_, text)) = s.chat.history.get(i) {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            }
                        },
                    )),
            );
            for (k, (code, text)) in relay::blocks(a).into_iter().enumerate() {
                if !code {
                    // Keep remote images and links inert, including local file URLs.
                    body = body.child(
                        div().text_size(px(13.)).flex_none().w_full().child(
                            TextView::markdown(
                                gpui::SharedString::from(format!("chat-markdown-{i}-{k}")),
                                text.to_owned(),
                            )
                            .selectable(true)
                            .scrollable(false)
                            .link(|_, _| None)
                            .image_source(|_| crate::icons::path("file").into()),
                        ),
                    );
                    continue;
                }
                let snippet = text.to_string();
                body = body.child(
                    col()
                        .flex_none()
                        .bg(rgb(BASE))
                        .border_1()
                        .border_color(rgb(EDGE))
                        .rounded(px(4.))
                        .px_2()
                        .pb_2()
                        .child(
                            row()
                                .flex_none()
                                .gap_1()
                                .child(glyph("file-code", 14., MUTED))
                                .child(caption("CODE"))
                                .child(div().flex_1())
                                .child(tool(
                                    format!("relay-snippet-{i}-{k}"),
                                    "copy",
                                    "Copy code",
                                    cx,
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            snippet.clone(),
                                        ))
                                    },
                                )),
                        )
                        .child(div().font_family(MONO).child(text.to_string())),
                );
            }
        }

        if !c.prompt.is_empty() {
            body = body.child(question(&c.prompt));
            if !c.answer.is_empty() {
                if c.failure.is_some() {
                    body = body.child(caption("INCOMPLETE RESPONSE"));
                }
                body = body.child(div().text_size(px(13.)).flex_none().child(c.answer.clone()));
            }
        }
        pane.child(body).child(self.composer(conn, cx))
    }
}
