//! RelayPool chat. Credentials, drafts, history and proposals belong only to
//! this window. Switching workspaces drops the session and cancels its job.
mod login;
mod relay;
use crate::{
    Cx, Ide, LISTING, Panel,
    ui::{
        ACTIVE, BASE, BG, EDGE, GREEN, MONO, MUTED, ORANGE, RED, TEXT, col, command, glyph, row,
        tip, tool,
    },
};
use anyhow::{Context as _, Result, ensure};
use gpui::{
    ClipboardItem, Div, Entity, FontWeight, ScrollHandle, Window, div, prelude::*, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use relay::{Attachment, Job, Patch, Prompt, Relay, Reply, Scope};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};

const EFFORTS: [&str; 6] = ["", "none", "low", "medium", "high", "xhigh"];
type Field = Entity<InputState>;

pub(crate) struct Chat {
    base: Field,
    key: Field,
    custom: Field,
    question: Entity<TextareaState>,
    relay: Option<Relay>,
    models: Vec<String>,
    model: String,
    effort: String,
    config: bool,
    scope: Scope,
    listing: bool,
    agent: bool,
    running: Option<(Receiver<Reply>, Arc<AtomicBool>)>,
    status: String,
    history: Vec<(String, String)>,
    prompt: String,
    answer: String,
    last: String,
    review: Vec<Patch>,
    diff: Option<String>,
    preview: Option<String>,
    scroll: ScrollHandle,
}

fn field(hint: &'static str, masked: bool, w: &mut Window, cx: &mut Cx) -> Field {
    cx.new(|cx| InputState::new(w, cx).placeholder(hint).masked(masked))
}

impl Chat {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let question = cx.new(|cx| {
            TextareaState::new(w, cx)
                .placeholder("Ask about Ember or your attached code")
                .auto_grow(1, 3)
                .submit_on_enter(true)
        });
        cx.subscribe_in(&question, w, |s, e, event: &InputEvent, w, cx| {
            if e == &s.chat.question && matches!(event, InputEvent::PressEnter { shift: false, .. })
            {
                s.ask_chat(w, cx);
            }
        })
        .detach();
        Self {
            base: field("https://your-relay.example/v1", false, w, cx),
            key: field("API token (optional)", true, w, cx),
            custom: field("Custom model ID (optional)", false, w, cx),
            question,
            relay: None,
            models: vec![],
            model: "auto".into(),
            effort: String::new(),
            config: true,
            scope: Scope::Docs,
            listing: false,
            agent: false,
            running: None,
            status:
                "Connect a trusted HTTPS or local RelayPool endpoint. Credentials stay in memory."
                    .into(),
            history: vec![],
            prompt: String::new(),
            answer: String::new(),
            last: String::new(),
            review: vec![],
            diff: None,
            preview: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn cancel(&mut self) {
        if let Some((_, cancel)) = self.running.take() {
            cancel.store(true, Ordering::Relaxed);
            self.status = "Stopped".into();
        }
    }

    fn clear(&mut self) {
        self.cancel();
        self.prompt.clear();
        self.answer.clear();
        self.history.clear();
        self.last.clear();
        self.review.clear();
        self.diff = None;
        self.preview = None;
        self.status = "New chat".into();
    }

    fn spawn(&mut self, task: impl FnOnce(&Job) -> Result<()> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.running = Some((rx, cancelled.clone()));
        let job = Job { tx, cancelled };
        if std::thread::Builder::new()
            .name("Ember relay".into())
            .stack_size(24 << 20)
            .spawn(move || {
                if let Err(e) = task(&job) {
                    let _ = job.tx.send(Reply::Failure(e.to_string()));
                }
            })
            .is_err()
        {
            self.running = None;
            self.status = "Could not start the relay worker".into();
        }
    }

    fn sign_in(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.running.is_some() {
            return;
        }
        match login::Login::start() {
            Ok((login, url, short)) => {
                self.key = field("API token (optional)", true, w, cx);
                self.clear();
                self.status = format!("Confirm {short} in your browser to sign in with Pocket ID.");
                self.spawn(move |job| login.connect(job));
                cx.open_url(&url);
            }
            Err(_) => self.status = "Could not start the local sign-in callback.".into(),
        }
        cx.notify();
    }

    fn connect(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.running.is_some() {
            return;
        }
        let base = self.base.read(cx).value();
        let token = self.key.read(cx).value().trim().to_owned();
        let relay = match Relay::new(&base, token) {
            Ok(relay) => relay,
            Err(e) => {
                self.status = e.to_string();
                cx.notify();
                return;
            }
        };
        // Drop the masked input, including its undo history, after handoff.
        self.key = field("API token (optional)", true, w, cx);
        self.clear();
        self.status = "Loading models…".into();
        self.spawn(move |job| {
            let models = relay.models()?;
            let _ = job.tx.send(Reply::Connected(relay, models));
            Ok(())
        });
        cx.notify();
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some((rx, _)) = &self.running {
            let msg = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Reply::Failure("Relay worker stopped".into())
                }
            };
            changed = true;
            match msg {
                Reply::Connected(relay, models) => {
                    self.status = format!("{} models · {}", models.len(), relay.base);
                    (self.model, self.effort) = relay::defaults(&models);
                    self.models = models;
                    self.relay = Some(relay);
                    self.config = false;
                    self.running = None;
                }
                Reply::Progress(s) => self.status = s,
                Reply::Text(chunk) => {
                    self.answer.push_str(&chunk);
                    self.scroll.scroll_to_bottom();
                }
                Reply::Review(p) => self.review.push(p),
                Reply::Answer(q, a) => {
                    self.history.push((q, a));
                    while self.history.len() > 5
                        || self.history.len() > 1
                            && self
                                .history
                                .iter()
                                .map(|(q, a)| q.len() + a.len())
                                .sum::<usize>()
                                > 12000
                    {
                        self.history.remove(0);
                    }
                    self.answer.clear();
                    self.prompt.clear();
                    self.running = None;
                    self.status = "Ready · recent chat included".into();
                    self.scroll.scroll_to_bottom();
                }
                Reply::Failure(e) => {
                    self.status = e;
                    self.running = None;
                }
            }
        }
        changed
    }

    fn model(&self, cx: &Cx) -> String {
        let custom = self.custom.read(cx).value();
        if custom.trim().is_empty() {
            self.model.clone()
        } else {
            custom.trim().to_owned()
        }
    }

    fn cycle_model(&mut self, w: &mut Window, cx: &mut Cx) {
        self.custom.update(cx, |ed, cx| ed.set_value("", w, cx));
        self.model = self
            .models
            .iter()
            .filter(|id| id.as_str() != "auto")
            .skip_while(|id| self.model != "auto" && *id != &self.model)
            .nth(usize::from(self.model != "auto"))
            .cloned()
            .unwrap_or_else(|| "auto".into());
        cx.notify();
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn toolbar() -> Div {
    row()
        .flex_none()
        .w_full()
        .px_2()
        .py_1()
        .gap_1()
        .flex_wrap()
        .bg(rgb(BASE))
        .border_b_1()
        .border_color(rgb(EDGE))
}

fn caption(text: &'static str) -> Div {
    div()
        .flex_none()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .text_color(rgb(MUTED))
        .child(text)
}

fn settings_group() -> Div {
    col().w_full().max_w(px(600.)).flex_none().gap_2()
}

fn chat_pane() -> Div {
    col().size_full().min_w_0().bg(rgb(BG)).text_size(px(12.))
}

impl Ide {
    pub(crate) fn start_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        let focused = self.focused(w, cx);
        self.chat.listing = focused.as_ref().is_some_and(|(path, _)| path == LISTING);
        self.chat.scope = if focused.is_some_and(|(_, ed)| !ed.read(cx).selected_range().is_empty())
        {
            Scope::Selection
        } else {
            Scope::Docs
        };
        self.chat.preview = None;
        self.panel = Panel::Chat;
        if self.chat.config {
            self.chat.base.update(cx, |ed, cx| ed.focus(w, cx));
        } else {
            self.chat.question.update(cx, |ed, cx| ed.focus(w, cx));
        }
        cx.notify();
    }

    fn attachments(&self, cx: &Cx) -> Result<Vec<Attachment>> {
        let scope = self.chat.scope;
        if scope == Scope::Docs {
            return Ok(vec![]);
        }
        let (path, editor) = if self.chat.listing && self.live {
            (LISTING, &self.listing)
        } else {
            (
                self.project.active.as_str(),
                self.current().context("Open a source file first")?,
            )
        };
        let ed = editor.read(cx);
        let text = ed.value();
        let selected = if scope == Scope::Selection {
            let r = ed.selected_range();
            ensure!(!r.is_empty(), "Select some source text or switch scope");
            r
        } else {
            0..text.len()
        };
        let code = text
            .get(selected.clone())
            .context("Selection changed")?
            .to_owned();
        let mut files = vec![Attachment {
            path: path.into(),
            line: text[..selected.start]
                .bytes()
                .filter(|&b| b == b'\n')
                .count()
                + 1,
            start: selected.start,
            code,
            editable: self.project.files.contains_key(path),
            version: Sha256::digest(text.as_bytes()).into(),
        }];
        if scope == Scope::Workspace {
            for (other, code) in &self.project.files {
                if other == path {
                    continue;
                }
                files.push(Attachment {
                    path: other.clone(),
                    line: 1,
                    start: 0,
                    code: code.clone(),
                    editable: true,
                    version: Sha256::digest(code.as_bytes()).into(),
                });
            }
        }
        Ok(files)
    }

    fn chat_diagnostics(&self) -> String {
        self.output
            .as_ref()
            .map(|out| {
                out.diagnostics
                    .iter()
                    .map(|(at, msg)| format!("{}:{}:{} {msg}", at.path, at.line, at.col))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    fn ask_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.chat.running.is_some() {
            return;
        }
        let Some(relay) = self.chat.relay.clone() else {
            self.chat.config = true;
            cx.notify();
            return;
        };
        let question = self.chat.question.read(cx).value().trim().to_owned();
        if question.is_empty() {
            return;
        }
        let files = match self.attachments(cx) {
            Ok(files) => files,
            Err(e) => {
                self.chat.status = e.to_string();
                cx.notify();
                return;
            }
        };
        let prompt = Prompt {
            model: self.chat.model(cx),
            effort: self.chat.effort.clone(),
            question: question.clone(),
            history: self.chat.history.clone(),
            agent: self.chat.agent,
            scope: self.chat.scope,
            files,
            entry: self.project.entry.clone(),
            diagnostics: self.chat_diagnostics(),
        };
        self.chat.answer.clear();
        self.chat.prompt = question.clone();
        self.chat.last = question;
        self.chat.preview = None;
        self.chat.status = "Preparing reference excerpts…".into();
        self.chat
            .question
            .update(cx, |ed, cx| ed.set_value("", w, cx));
        self.chat.spawn(move |job| prompt.ask(relay, job));
        self.chat.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn review_chat(&mut self, accept: bool, w: &mut Window, cx: &mut Cx) {
        if self.chat.review.is_empty() {
            return;
        }
        let patch = self.chat.review.remove(0);
        self.chat.diff = None;
        if accept {
            let current = self.project.files.get(&patch.path);
            if !current.is_some_and(|text| patch.valid(text)) {
                self.chat.status = "File changed or too large. Request a fresh diff.".into();
                cx.notify();
                return;
            }
            self.open(&patch.path, None, w, cx);
            if let Some(ed) = self.current() {
                ed.update(cx, |ed, cx| {
                    ed.set_selected_range(patch.start..patch.start + patch.before.len(), cx);
                    ed.replace(patch.after, w, cx);
                });
            }
            self.chat.status = "Applied to the editor. Local folders still require Save.".into();
        } else {
            self.chat.status = "Discarded proposal".into();
        }
        cx.notify();
    }

    fn chat_settings(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        let mut header = toolbar()
            .child(glyph(
                "server",
                16.,
                if c.relay.is_some() { GREEN } else { MUTED },
            ))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("RelayPool"))
            .child(div().flex_1());
        let mut form = settings_group();
        if let Some(relay) = &c.relay {
            header = header.child(command(
                "relay-ready",
                "arrow-left",
                "Back to chat",
                cx,
                |s, w, cx| {
                    s.chat.config = false;
                    s.chat.question.update(cx, |ed, cx| ed.focus(w, cx));
                },
            ));
            let model = row()
                .id("relay-model")
                .h(px(28.))
                .px_2()
                .rounded(px(4.))
                .flex_1()
                .min_w_0()
                .gap_2()
                .cursor_pointer()
                .bg(rgb(BASE))
                .border_1()
                .border_color(rgb(EDGE))
                .hover(|r| r.bg(rgb(ACTIVE)))
                .child(div().flex_1().min_w_0().truncate().child(c.model.clone()))
                .child(glyph("arrow-swap", 14., MUTED))
                .tooltip(tip(format!("{} · Cycle through available models", c.model)))
                .on_click(cx.listener(|s, _, w, cx| s.chat.cycle_model(w, cx)));
            let effort = if c.effort.is_empty() {
                "auto"
            } else {
                &c.effort
            };
            form = form
                .child(
                    row()
                        .flex_none()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(GREEN))
                                .child(relay.base.clone()),
                        )
                        .child(
                            command("relay-off", "sign-out", "Disconnect", cx, |s, w, cx| {
                                if let Some(relay) = s.chat.relay.take() {
                                    std::thread::spawn(move || relay.disconnect());
                                }
                                s.chat = Chat::new(w, cx);
                            })
                            .text_color(rgb(RED)),
                        ),
                )
                .child(caption("MODEL"))
                .child(
                    row().flex_none().gap_2().child(model).child(
                        command(
                            "relay-effort",
                            "arrow-swap",
                            format!("Reasoning · {effort}"),
                            cx,
                            |s, _, _| {
                                let i = EFFORTS
                                    .iter()
                                    .position(|m| *m == s.chat.effort)
                                    .unwrap_or(0);
                                s.chat.effort = EFFORTS[(i + 1) % EFFORTS.len()].into();
                            },
                        )
                        .tooltip(tip("Cycle reasoning effort")),
                    ),
                )
                .child(
                    Input::new(&c.custom)
                        .prefix(glyph("settings", 14., MUTED))
                        .aria_label("Custom model ID")
                        .cleanable(true),
                );
        } else {
            let busy = c.running.is_some();
            header = header.when(!busy, |h| {
                h.child(command(
                    "pocket-id",
                    "sign-in",
                    "Sign in with Pocket ID",
                    cx,
                    |s, w, cx| s.chat.sign_in(w, cx),
                ))
            });
            form = form
                .child(caption("RELAY ENDPOINT"))
                .child(
                    Input::new(&c.base)
                        .prefix(glyph("link", 15., MUTED))
                        .aria_label("Relay URL")
                        .disabled(busy),
                )
                .child(
                    row()
                        .gap_2()
                        .flex_none()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&c.key)
                                    .prefix(glyph("key", 15., MUTED))
                                    .aria_label("API token")
                                    .disabled(busy),
                            ),
                        )
                        .child(command(
                            "relay-connect",
                            if busy { "close" } else { "plug" },
                            if busy { "Cancel" } else { "Load models" },
                            cx,
                            |s, w, cx| {
                                if s.chat.running.is_some() {
                                    s.chat.cancel();
                                } else {
                                    s.chat.connect(w, cx)
                                }
                            },
                        )),
                );
        }
        let status = row()
            .flex_none()
            .gap_2()
            .text_color(rgb(MUTED))
            .child(glyph(
                if c.running.is_some() { "clock" } else { "info" },
                15.,
                MUTED,
            ))
            .child(div().flex_1().min_w_0().child(c.status.clone()));
        chat_pane().child(header).child(
            col()
                .id("relay-form")
                .flex_1()
                .min_h_0()
                .p_3()
                .overflow_y_scroll()
                .child(form.child(status)),
        )
    }

    pub(crate) fn chat_panel(&self, cx: &mut Cx) -> Div {
        let c = &self.chat;
        if c.config {
            return self.chat_settings(cx);
        }
        let pane = chat_pane();
        if let Some(diff) = &c.diff {
            let path = c.review.first().map(|p| p.path.clone()).unwrap_or_default();
            let header = toolbar()
                .child(tool(
                    "relay-back",
                    "arrow-left",
                    "Back to chat",
                    cx,
                    |s, _, _| s.chat.diff = None,
                ))
                .child(div().flex_1().min_w_0().truncate().child(path))
                .child(
                    command("relay-reject", "discard", "Discard", cx, |s, w, cx| {
                        s.review_chat(false, w, cx)
                    })
                    .text_color(rgb(RED)),
                )
                .child(
                    command("relay-apply", "check", "Apply to buffer", cx, |s, w, cx| {
                        s.review_chat(true, w, cx)
                    })
                    .text_color(rgb(GREEN)),
                );
            let lines = diff.lines().map(|line| {
                let ink = if line.starts_with('+') {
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
                    .text_color(rgb(ink))
                    .child(line.to_string())
            });
            return pane.child(header).child(
                div()
                    .id("relay-diff")
                    .p_3()
                    .flex_1()
                    .min_h_0()
                    .font_family(MONO)
                    .overflow_scroll()
                    .children(lines),
            );
        }
        if let Some(preview) = &c.preview {
            return pane
                .child(
                    toolbar()
                        .child(tool(
                            "relay-hide-preview",
                            "arrow-left",
                            "Back to chat",
                            cx,
                            |s, _, _| s.chat.preview = None,
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Context preview"),
                        ),
                )
                .child(
                    div()
                        .id("relay-preview")
                        .p_3()
                        .flex_1()
                        .min_h_0()
                        .font_family(MONO)
                        .overflow_scroll()
                        .child(preview.clone()),
                );
        }
        let scope_icon = match c.scope {
            Scope::Docs => "book",
            Scope::Selection => "selection",
            Scope::File => "file",
            Scope::Workspace => "files",
        };
        let mut header=toolbar()
            .child(command("relay-mode",if c.agent{"robot"}else{"comment-discussion"},
                if c.agent{"Agent"}else{"Ask"},cx,|s,_,_|s.chat.agent=!s.chat.agent)
                .when(c.agent,|d|d.text_color(rgb(ORANGE))).tooltip(tip("Switch between Ask and Agent")))
            .child(command("relay-scope",scope_icon,c.scope.label(),cx,|s,_,_|s.chat.scope=s.chat.scope.next())
                .tooltip(tip("Cycle through attachment options")))
            .child(tool("relay-preview-context","eye","Preview context",cx,|s,_,cx|{
                s.chat.preview=Some(match s.attachments(cx){
                    Ok(files)=>{
                        let mut text="Your prompt, recent turns and reference excerpts are included. Agent tools can read all attached files.\n".to_string();
                        for file in files{
                            text.push_str(&format!("\n{} · line {} · {} bytes\n",file.path,file.line,file.code.len()));
                            text.push_str(&file.code.chars().take(12000).collect::<String>());
                            if file.code.len()>12000{text.push_str("\n…");}
                            if text.len()>36000{text.push_str("\nPreview truncated");break}
                        }
                        if s.chat.scope==Scope::Workspace{text.push_str(&s.chat_diagnostics());}
                        text
                    }
                    Err(e)=>e.to_string(),
                });cx.notify();
            }))
            .child(div().flex_1());
        if !c.review.is_empty() {
            header = header.child(
                command(
                    "relay-review",
                    "diff",
                    format!("Review ({})", c.review.len()),
                    cx,
                    |s, _, _| {
                        s.chat.diff = s.chat.review.first().map(Patch::diff);
                    },
                )
                .text_color(rgb(ORANGE)),
            );
        }
        header = header
            .when(!c.last.is_empty(), |h| {
                h.child(tool(
                    "relay-retry",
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
            .child(tool(
                "relay-new",
                "comment-add",
                "New chat",
                cx,
                |s, _, _| s.chat.clear(),
            ))
            .child(tool(
                "relay-options",
                "settings-gear",
                "RelayPool settings",
                cx,
                |s, _, _| s.chat.config = true,
            ));
        let mut body = col()
            .id("relay-turns")
            .flex_1()
            .min_h_0()
            .gap_2()
            .px_3()
            .py_2()
            .overflow_y_scroll()
            .track_scroll(&c.scroll);
        if c.history.is_empty() && c.prompt.is_empty() {
            body=body.child(row().flex_none().gap_2()
                .child(glyph("comment-discussion",16.,MUTED))
                .child(div().min_w_0().flex_1().text_color(rgb(MUTED)).child(
                    if c.agent{"Agent can check examples and suggest changes for review."}
                    else{"Ask about Ember or EmberASM. Attach a selection, file or workspace for project questions."})));
        }
        let question = |q: &str| {
            row()
                .flex_none()
                .gap_2()
                .child(glyph("account", 15., GREEN))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(GREEN))
                        .child(q.to_string()),
                )
        };
        for (i, (q, a)) in c.history.iter().enumerate() {
            body = body.child(question(q).child(tool(
                format!("relay-copy-{i}"),
                "copy",
                "Copy response",
                cx,
                move |s, _, cx| {
                    if let Some((_, text)) = s.chat.history.get(i) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    }
                },
            )));
            for (k, (code, text)) in relay::blocks(a).into_iter().enumerate() {
                if !code {
                    body = body.child(div().flex_none().child(text.to_string()));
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
            body = body
                .child(question(&c.prompt))
                .child(div().flex_none().child(c.answer.clone()));
        }
        let busy = c.running.is_some();
        let status = format!("{}  ·  {}", c.model(cx), c.status);
        let composer = col()
            .flex_none()
            .gap_1()
            .px_2()
            .py_2()
            .bg(rgb(BASE))
            .border_t_1()
            .border_color(rgb(EDGE))
            .child(
                row()
                    .id("relay-state")
                    .gap_1()
                    .child(glyph(
                        if busy { "clock" } else { "sparkle" },
                        13.,
                        if busy { ORANGE } else { MUTED },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .text_size(px(11.))
                            .child(status.clone()),
                    )
                    .tooltip(tip(status)),
            )
            .child(
                row()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(Textarea::new(&c.question)))
                    .child(
                        command(
                            "relay-send",
                            if busy { "debug-stop" } else { "send" },
                            if busy { "Stop" } else { "Send" },
                            cx,
                            |s, w, cx| {
                                if s.chat.running.is_some() {
                                    s.chat.cancel();
                                } else {
                                    s.ask_chat(w, cx);
                                }
                            },
                        )
                        .text_color(rgb(if busy { RED } else { GREEN }))
                        .tooltip(tip(if busy {
                            "Stop response"
                        } else {
                            "Enter to send · Shift Enter for a new line"
                        })),
                    ),
            );
        pane.child(header).child(body).child(composer)
    }
}
