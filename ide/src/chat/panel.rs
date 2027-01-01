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
        let detail = c.config || c.preview.is_some();
        let title = if c.config {
            "Chat settings"
        } else if c.preview.is_some() {
            "Workspace preview"
        } else {
            "Chat"
        };
        let mut bar = row()
            .flex_none()
            .w_full()
            .h(px(36.))
            .px_2()
            .gap_1()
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
                    s.chat.preview = None;
                    #[cfg(not(target_family = "wasm"))]
                    s.sync_account(w, cx);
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
            #[cfg(not(target_family = "wasm"))]
            let signing_in = self.account.read(cx).signing_in();
            #[cfg(target_family = "wasm")]
            let signing_in = false;
            if c.connection.is_some() || (!signing_in && c.running.is_none()) {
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
        #[cfg(not(target_family = "wasm"))]
        let (signing_in, signed_in, error) = {
            let account = self.account.read(cx);
            (
                account.signing_in(),
                account.bearer().is_some(),
                account.error().map(str::to_owned),
            )
        };
        #[cfg(target_family = "wasm")]
        let (signing_in, signed_in, error) = (false, false, None::<String>);
        let busy = signing_in || c.running.is_some();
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
            .child(chat_title(if busy && !signed_in {
                "Confirm sign-in"
            } else if signed_in {
                "Ember Chat"
            } else {
                "Chat with Ember"
            }));
        if busy {
            let message = if signing_in {
                "Finish signing in to Chat and Lab in your browser.".to_owned()
            } else {
                c.status.clone()
            };
            body = body
                .child(
                    div()
                        .text_center()
                        .text_color(rgb(TEXT))
                        .line_height(px(20.))
                        .child(message),
                )
                .child(command(
                    "chat-cancel",
                    "close",
                    if signed_in {
                        "Cancel"
                    } else {
                        "Cancel sign-in"
                    },
                    cx,
                    |s, _, _cx| {
                        #[cfg(not(target_family = "wasm"))]
                        if s.account.read(_cx).signing_in() {
                            s.account.update(_cx, |a, c| a.sign_out(c));
                        }
                        s.chat.cancel();
                        s.chat.status.clear();
                    },
                ));
        } else {
            #[cfg(not(target_family = "wasm"))]
            let title = if signed_in {
                "Load models"
            } else {
                "Sign in to Ember"
            };
            #[cfg(target_family = "wasm")]
            let title = "Sign in with Pocket ID";
            body = body
                .child(
                    div()
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(rgb(MUTED))
                        .child(if signed_in {
                            "Signed in to Ember Lab."
                        } else if cfg!(target_family = "wasm") {
                            "Ask about your project, explain a build error or work with an agent."
                        } else {
                            "One sign-in for Chat and Lab lasts 24 hours."
                        }),
                )
                .child(primary(
                    if cfg!(target_family = "wasm") {
                        "pocket-id"
                    } else {
                        "ember-account"
                    },
                    title,
                    if signed_in { "refresh" } else { "sign-in" },
                    cx,
                    |s, w, cx| {
                        #[cfg(target_family = "wasm")]
                        s.chat.sign_in(w, cx);
                        #[cfg(not(target_family = "wasm"))]
                        if s.account.read(cx).bearer().is_some() {
                            s.sync_account(w, cx);
                        } else {
                            s.chat.status.clear();
                            s.account.update(cx, |a, c| a.sign_in(w, c));
                        }
                    },
                ))
                .child(
                    div()
                        .text_center()
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child("Workspace context is included when you send a message."),
                );
            if let Some(error) = error {
                body = body.child(div().text_color(rgb(RED)).child(error));
            } else if !c.status.is_empty() {
                body = body.child(status(c));
            }
            #[cfg(not(target_family = "wasm"))]
            if signed_in {
                body = body.child(command(
                    "chat-sign-out",
                    "sign-out",
                    "Sign out of Chat and Lab",
                    cx,
                    |s, w, cx| {
                        s.account.update(cx, |a, c| a.sign_out(c));
                        s.chat = Chat::new(w, cx);
                    },
                ));
            }
        }
        col().flex_1().min_h_0().child(
            col()
                .id("chat-welcome")
                .size_full()
                .overflow_y_scroll()
                .p_4()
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
            let hosted = conn.relay.is_hosted();
            let provider = if cfg!(target_family = "wasm") {
                "Pocket ID"
            } else {
                "Ember Lab"
            };
            form = form.child(caption("CONNECTION")).child(
                row()
                    .flex_none()
                    .gap_2()
                    .child(glyph("account", 16., GREEN))
                    .child(div().min_w_0().flex_1().truncate().child(if hosted {
                        provider
                    } else {
                        "Custom relay"
                    }))
                    .child(
                        command(
                            "chat-off",
                            "sign-out",
                            if hosted { "Sign out" } else { "Disconnect" },
                            cx,
                            |s, w, cx| {
                                if let Some(connection) = s.chat.connection.take() {
                                    #[cfg(not(target_family = "wasm"))]
                                    if connection.relay.is_hosted() {
                                        s.account.update(cx, |a, c| a.sign_out(c));
                                    }
                                    #[cfg(target_family = "wasm")]
                                    connection.relay.disconnect();
                                }
                                s.chat = Chat::new(w, cx);
                                #[cfg(not(target_family = "wasm"))]
                                s.sync_account(w, cx);
                            },
                        )
                        .text_color(rgb(RED)),
                    ),
            );
            #[cfg(not(target_family = "wasm"))]
            if hosted {
                form = form
                    .child(
                        div()
                            .text_color(rgb(MUTED))
                            .child("Sign out ends your session in Chat and Lab."),
                    )
                    .when_some(
                        self.account.read(cx).error().map(str::to_owned),
                        |b, err| b.child(div().text_color(rgb(RED)).child(err)),
                    )
                    .child(row().child(command(
                        "custom-relay",
                        "plug",
                        "Use a custom relay",
                        cx,
                        |s, w, cx| {
                            s.chat = Chat::new(w, cx);
                            s.chat.config = true;
                        },
                    )));
            }
            if !hosted {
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

    fn preview_workspace(&mut self, cx: &Cx) {
        self.chat.preview = Some(context::workspace_context(
            &self.attachments(cx),
            &self.project.entry,
            &self.chat_diagnostics(),
            &self.chat_tabs(cx),
            self.chat.agent,
        ));
    }

    fn workspace_preview(&self, context: &serde_json::Value) -> gpui::Stateful<Div> {
        let mut body=col().id("chat-preview").flex_1().min_h_0().overflow_y_scroll()
            .p_3().gap_3()
            .child(div().flex_none().line_height(px(18.)).text_color(rgb(MUTED))
                .child(if self.chat.agent {
                    if cfg!(target_family = "wasm") {
                        "Agent sees open tabs and the workspace file list. It can read source, run programs and edit files in this workspace directly."
                    } else {
                        "Agent sees open tabs and the workspace file list. It can read source, run programs and edit files directly. Local folder changes are saved to disk."
                    }
                } else {
                    "Ask sees open tabs and the workspace file list. It can read and search files and look up references. It cannot edit, build or run code."
                }));
        if let Some(entry) = context["entry"].as_str().filter(|s| !s.is_empty()) {
            body = body
                .child(caption("ENTRY"))
                .child(div().flex_none().font_family(MONO).child(entry.to_owned()));
        }
        for (key, heading) in [("open_tabs", "OPEN FILES"), ("tools", "AVAILABLE TOOLS")] {
            if let Some(items) = context[key].as_array().filter(|a| !a.is_empty()) {
                let labels = items
                    .iter()
                    .filter_map(|item| item.as_str())
                    .collect::<Vec<_>>();
                body = body.child(caption(heading)).child(
                    div()
                        .flex_none()
                        .font_family(MONO)
                        .child(labels.join(if key == "tools" { ", " } else { "\n" })),
                );
            }
        }
        if let Some(n) = context["omitted_tabs"].as_u64().filter(|n| *n > 0) {
            body = body.child(
                div()
                    .text_color(rgb(MUTED))
                    .child(format!("{n} other tabs omitted.")),
            );
        }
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
            } else {
                body = body.child(caption("WORKSPACE FILES"));
            }
            for file in files {
                let path = file["path"].as_str().unwrap_or_default();
                let directory = file["directory"] == true;
                let bytes = file["bytes"].as_u64().unwrap_or(0);
                body = body.child(
                    row()
                        .flex_none()
                        .gap_2()
                        .child(glyph(
                            if directory { "folder" } else { "file-code" },
                            14.,
                            MUTED,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(MONO)
                                .child(path.to_owned()),
                        )
                        .when(!directory, |b| {
                            b.child(div().text_color(rgb(MUTED)).child(format!("{bytes} B")))
                        }),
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
        #[cfg(not(target_family = "wasm"))]
        let empty = empty && self.project.rtl_files.is_empty();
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
                        "Agent can read, create and edit workspace files directly. Use Ask for read-only help."
                    } else {
                        "Ask can read and search your workspace."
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
                    "Read, run and write workspace files directly"
                } else {
                    "Read files, search the workspace and look up references"
                }))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.chat.running.is_none() {
                        s.chat.agent = agent;
                    }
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
                        "Agent writes directly to files"
                    } else {
                        "Read-only workspace access"
                    }))
                    .child(glyph("eye", 14., MUTED))
                    .child("Preview")
                    .tooltip(tip("Preview workspace context"))
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.preview_workspace(cx);
                        cx.notify();
                    })),
            )
            .child(editor)
            .child(selectors)
    }

    pub(crate) fn chat_panel(&self, cx: &mut Cx) -> Div {
        let pane = col().bg(rgb(BG)).child(self.chat_header(cx).bg(rgb(BASE)));
        self.chat_content(pane, cx)
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn chat_screen(&self, cx: &mut Cx) -> Div {
        self.chat_content(col().child(self.chat_header(cx)), cx)
    }

    fn chat_content(&self, pane: Div, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let pane = pane
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .text_color(rgb(TEXT))
            .text_size(px(12.));
        if c.config {
            return pane.child(self.chat_settings(cx));
        }
        let Some(conn) = &c.connection else {
            return pane.child(self.chat_sign_in(cx));
        };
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
        for (i, exchange) in c.history.iter().enumerate() {
            body = body.child(question(&exchange.question)).child(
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
                            if let Some(item) = s.chat.history.get(i) {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    item.answer.clone(),
                                ));
                            }
                        },
                    )),
            );
            if !exchange.activity.entries.is_empty() || exchange.activity.omitted {
                let count = exchange
                    .activity
                    .entries
                    .iter()
                    .filter(|e| matches!(e, Entry::Tool { .. }))
                    .count();
                let label = match count {
                    0 => "Activity".to_string(),
                    1 => "Activity · 1 tool call".to_string(),
                    _ => format!("Activity · {count} tool calls"),
                };
                body = body.child(
                    row()
                        .id(("chat-activity", i))
                        .flex_none()
                        .gap_1()
                        .h(px(24.))
                        .text_color(rgb(MUTED))
                        .cursor_pointer()
                        .hover(|d| d.text_color(rgb(TEXT)))
                        .child(glyph(
                            if exchange.collapsed {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            14.,
                            MUTED,
                        ))
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(item) = s.chat.history.get_mut(i) {
                                item.collapsed = !item.collapsed;
                            }
                            cx.notify();
                        })),
                );
                if !exchange.collapsed {
                    body = body.child(activity(
                        &exchange.activity,
                        &format!("past-{i}"),
                        false,
                        cx,
                    ));
                }
            }
            body = body.child(answer(&exchange.answer, &format!("final-{i}"), cx));
        }

        if !c.prompt.is_empty() {
            body = body.child(question(&c.prompt));
            if !c.activity.entries.is_empty() || c.activity.omitted {
                if c.failure.is_some() {
                    body = body.child(caption("INCOMPLETE RESPONSE"));
                }
                body = body.child(activity(&c.activity, "live", c.running.is_some(), cx));
            }
        }
        // A software keyboard or a small window can leave less room than a
        // multi-line draft plus an error. Keep every composer control reachable.
        pane.child(body).child(
            div()
                .id("chat-compose-scroll")
                .flex_none()
                .w_full()
                .max_h(gpui::relative(0.82))
                .overflow_y_scroll()
                .child(self.composer(conn, cx)),
        )
    }
}

fn answer(a: &str, i: &str, cx: &mut Cx) -> Div {
    let mut body = col().w_full().flex_none().gap_2();
    for (k, (code, text)) in context::blocks(a).into_iter().enumerate() {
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
                                cx.write_to_clipboard(ClipboardItem::new_string(snippet.clone()))
                            },
                        )),
                )
                .child(div().font_family(MONO).child(text.to_string())),
        );
    }
    body
}

fn activity(log: &Activity, id: &str, live: bool, cx: &mut Cx) -> Div {
    let mut body = col().w_full().flex_none().gap_2();
    if log.omitted {
        body = body.child(
            div()
                .text_color(rgb(MUTED))
                .child("Earlier activity omitted"),
        );
    }
    for (i, entry) in log.entries.iter().enumerate() {
        let key = format!("activity-{id}-{i}");
        let item = match entry {
            Entry::Message(text) => answer(text, &key, cx),
            Entry::Summary(text) => col()
                .flex_none()
                .w_full()
                .border_l_2()
                .border_color(rgb(EDGE))
                .pl_2()
                .gap_1()
                .text_color(rgb(MUTED))
                .child(caption("REASONING SUMMARY"))
                .child(answer(text, &key, cx)),
            Entry::Tool { label, result } => {
                let (icon, color, detail) = match result {
                    None if live => ("clock", ORANGE, "Running"),
                    None => ("debug-stop", MUTED, "Stopped"),
                    Some((text, true)) => ("check", GREEN, text.as_str()),
                    Some((text, false)) => ("error", RED, text.as_str()),
                };
                col()
                    .w_full()
                    .flex_none()
                    .child(
                        row()
                            .flex_none()
                            .gap_2()
                            .child(glyph(icon, 14., color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label.clone()),
                            ),
                    )
                    .when(!detail.is_empty(), |b| {
                        b.child(
                            div()
                                .pl(px(22.))
                                .text_size(px(11.))
                                .text_color(rgb(if color == RED { RED } else { MUTED }))
                                .child(detail.to_owned()),
                        )
                    })
            }
        };
        body = body.child(item);
    }
    body
}
