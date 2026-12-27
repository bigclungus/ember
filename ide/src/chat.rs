//! RelayPool chat. Credentials, drafts, history and proposals belong only to
//! this window. Switching workspaces drops the session and cancels its job.
mod login;
mod relay;
use crate::{
    Cx, Ide,
    ui::{
        ACTIVE, BASE, BG, EDGE, GREEN, MONO, MUTED, ORANGE, RED, TEXT, col, command, glyph, row,
        tip, tool,
    },
};
use anyhow::Result;
use gpui::{
    ClipboardItem, Div, Entity, FontWeight, ScrollHandle, Window, div, prelude::*, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::{
    IndexPath, Sizable,
    select::{SearchableVec, Select, SelectState},
    text::TextView,
};
use relay::{Attachment, Job, Patch, Prompt, Relay, Reply};
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};

const EFFORTS: [(&str, &str); 6] = [
    ("Auto", ""),
    ("None", "none"),
    ("Low", "low"),
    ("Medium", "medium"),
    ("High", "high"),
    ("Extra high", "xhigh"),
];

struct Connection {
    relay: Relay,
    models: Vec<String>,
    model: Entity<SelectState<SearchableVec<String>>>,
    effort: Entity<SelectState<Vec<&'static str>>>,
}

impl Connection {
    fn new(relay: Relay, mut models: Vec<String>, w: &mut Window, cx: &mut Cx) -> Self {
        let (model, effort) = relay::defaults(&models);
        models.retain(|m| m != "auto");
        models.sort();
        models.dedup();
        models.insert(0, "auto".into());
        let selected = models.iter().position(|m| m == &model).map(IndexPath::new);
        let model = cx.new(|cx| {
            SelectState::new(SearchableVec::new(models.clone()), selected, w, cx).searchable(true)
        });
        let selected = EFFORTS
            .iter()
            .position(|(_, v)| *v == effort)
            .map(IndexPath::new);
        let effort = cx.new(|cx| {
            SelectState::new(
                EFFORTS.iter().map(|p| p.0).collect::<Vec<_>>(),
                selected,
                w,
                cx,
            )
        });
        Self {
            relay,
            models,
            model,
            effort,
        }
    }

    fn selection(&self, cx: &Cx) -> (String, String) {
        let model = self
            .model
            .read(cx)
            .selected_value()
            .cloned()
            .unwrap_or_else(|| "auto".into());
        let effort = self.effort.read(cx).selected_value().copied();
        let value = EFFORTS
            .iter()
            .find(|e| Some(e.0) == effort)
            .map_or("", |e| e.1);
        (model, value.into())
    }

    fn choose_custom(&mut self, id: String, w: &mut Window, cx: &mut Cx) {
        self.model.update(cx, |state, cx| {
            if !self.models.contains(&id) {
                self.models.push(id.clone());
                state.set_items(SearchableVec::new(self.models.clone()), w, cx);
            }
            state.set_selected_value(&id, w, cx);
        });
    }
}

type Field = Entity<InputState>;

pub(crate) struct Chat {
    base: Field,
    key: Field,
    custom: Field,
    question: Entity<TextareaState>,
    connection: Option<Connection>,
    config: bool,
    agent: bool,
    running: Option<(Receiver<Reply>, Arc<AtomicBool>)>,
    status: String,
    failure: Option<String>,
    history: Vec<(String, String)>,
    prompt: String,
    answer: String,
    last: String,
    review: Vec<Patch>,
    diff: Option<String>,
    preview: Option<serde_json::Value>,
    scroll: ScrollHandle,
}

fn field(hint: &'static str, masked: bool, w: &mut Window, cx: &mut Cx) -> Field {
    cx.new(|cx| InputState::new(w, cx).placeholder(hint).masked(masked))
}

impl Chat {
    pub(crate) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let question = cx.new(|cx| {
            TextareaState::new(w, cx)
                .placeholder("Ask about your workspace…")
                .auto_grow(2, 6)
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
            connection: None,
            config: false,
            agent: false,
            running: None,
            status: String::new(),
            failure: None,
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
        self.clear_turn();
        self.history.clear();
        self.last.clear();
        self.review.clear();
        self.diff = None;
        self.preview = None;
        self.status.clear();
    }

    fn clear_turn(&mut self) {
        self.failure = None;
        self.prompt.clear();
        self.answer.clear();
    }

    fn spawn(&mut self, task: impl FnOnce(&Job) -> Result<()> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.running = Some((rx, cancelled.clone()));
        let job = Job {
            tx: tx.clone(),
            cancelled,
        };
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
            let _ = tx.send(Reply::Failure("Could not start the relay worker.".into()));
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

    pub(crate) fn poll(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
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
                    self.status.clear();
                    self.connection = Some(Connection::new(relay, models, w, cx));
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
                    self.status.clear();
                    self.scroll.scroll_to_bottom();
                }
                Reply::Failure(e) => {
                    self.running = None;
                    if self.prompt.is_empty() {
                        // Connection failures stay on the sign-in or settings screen.
                        self.status = e;
                    } else {
                        self.status.clear();
                        self.failure = Some(e);
                        // Preserve a draft typed while waiting. Never resubmit on failure.
                        if self.question.read(cx).value().is_empty() {
                            self.question
                                .update(cx, |ed, cx| ed.set_value(self.prompt.clone(), w, cx));
                            if self.answer.is_empty() {
                                self.prompt.clear();
                            }
                        }
                        self.scroll.scroll_to_bottom();
                    }
                }
            }
        }
        changed
    }

    fn add_model(&mut self, w: &mut Window, cx: &mut Cx) {
        let id = self.custom.read(cx).value().trim().to_owned();
        if id.is_empty() || id.len() > 160 || id.chars().any(char::is_control) {
            self.status = "Enter a valid model ID.".into();
            return;
        }
        if let Some(connection) = self.connection.as_mut() {
            connection.choose_custom(id, w, cx);
            self.status.clear();
            self.config = false;
            self.question.update(cx, |ed, cx| ed.focus(w, cx));
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.cancel();
    }
}

mod panel;

impl Ide {
    pub(crate) fn start_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        self.chat_open = true;
        if self.chat.connection.is_some()
            && !self.chat.config
            && self.chat.preview.is_none()
            && self.chat.diff.is_none()
        {
            self.chat.question.update(cx, |ed, cx| ed.focus(w, cx));
        }
        cx.notify();
    }

    // Workspace context never depends on the current keyboard focus, editor
    // selection, or whether the user has any tabs open.
    fn attachments(&self) -> Vec<Attachment> {
        let p = &self.project;
        let first = if p.files.contains_key(&p.active) {
            &p.active
        } else {
            &p.entry
        };
        p.files
            .get_key_value(first)
            .into_iter()
            .chain(p.files.iter().filter(|(path, _)| *path != first))
            .map(|(path, code)| Attachment {
                path: path.clone(),
                line: 1,
                start: 0,
                code: code.clone(),
                editable: true,
                version: Sha256::digest(code.as_bytes()).into(),
            })
            .collect()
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
        let Some(connection) = &self.chat.connection else {
            return;
        };
        let relay = connection.relay.clone();
        let (model, effort) = connection.selection(cx);
        let question = self.chat.question.read(cx).value().trim().to_owned();
        if question.is_empty() {
            return;
        }
        let prompt = Prompt {
            model,
            effort,
            question: question.clone(),
            history: self.chat.history.clone(),
            agent: self.chat.agent,
            files: self.attachments(),
            entry: self.project.entry.clone(),
            diagnostics: self.chat_diagnostics(),
        };
        self.chat.clear_turn();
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
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn failed_turn_restores_the_prompt_and_preserves_a_new_draft(cx: &mut gpui::TestAppContext) {
    use crate::{Files, Project};
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut p = Project::from_files("Chat", Files::new());
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    cx.simulate_keystrokes("ctrl-i");
    for (draft, partial) in [("", ""), ("New draft", "Partial reply")] {
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                let c = &mut s.chat;
                c.clear_turn();
                assert!(c.failure.is_none());
                c.connection = Some(Connection::new(
                    Relay::new("http://localhost:29315", String::new()).unwrap(),
                    vec![],
                    w,
                    cx,
                ));
                c.question.update(cx, |ed, cx| ed.set_value(draft, w, cx));
                c.prompt = "Original question".into();
                c.status = "Waiting for response…".into();
                let (tx, rx) = mpsc::channel();
                c.running = Some((rx, Arc::new(AtomicBool::new(false))));
                assert!(tx.send(Reply::Text(partial.into())).is_ok());
                assert!(tx.send(Reply::Failure("HTTP 400".into())).is_ok());
                assert!(c.poll(w, cx));
                assert!(!c.poll(w, cx));
                assert!(c.running.is_none() && c.status.is_empty() && c.history.is_empty());
                assert_eq!(c.failure.as_deref(), Some("HTTP 400"));
                assert_eq!(c.answer, partial);
                let expected = if draft.is_empty() {
                    "Original question"
                } else {
                    draft
                };
                assert_eq!(c.question.read(cx).value().to_string(), expected);
                assert_eq!(c.prompt.is_empty(), draft.is_empty());
                cx.notify();
            });
            w.refresh();
            w.draw(cx).clear(cx);
        });
    }
    cx.update(|_, cx| {
        ide.update(cx, |s, _| {
            s.chat.clear();
            assert!(s.chat.failure.is_none() && s.chat.answer.is_empty());
        });
    });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn chat_choices_and_workspace_follow_the_current_view(cx: &mut gpui::TestAppContext) {
    use crate::{Files, Project};
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut p = Project::from_files(
            "Chat",
            Files::from([
                ("main.mbr".into(), "fn main() {}".into()),
                ("a.asm".into(), "halt".into()),
            ]),
        );
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    cx.simulate_keystrokes("ctrl-i");
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            assert!(s.chat_open && !s.chat.config && s.chat.connection.is_none());
            let relay = Relay::new("http://localhost:29315", String::new()).unwrap();
            let conn = Connection::new(
                relay,
                vec!["auto".into(), "sol-6.2".into(), "other".into()],
                w,
                cx,
            );
            assert_eq!(conn.selection(cx), ("sol-6.2".into(), "medium".into()));
            conn.model.update(cx, |state, cx| {
                state.set_selected_value(&"other".to_owned(), w, cx)
            });
            conn.effort.update(cx, |state, cx| {
                state.set_selected_value(&"Extra high", w, cx)
            });
            assert_eq!(conn.selection(cx), ("other".into(), "xhigh".into()));
            s.chat.connection = Some(conn);
            s.chat
                .custom
                .update(cx, |ed, cx| ed.set_value("my-model", w, cx));
            s.chat.add_model(w, cx);
            assert_eq!(
                s.chat.connection.as_ref().unwrap().selection(cx),
                ("my-model".into(), "xhigh".into())
            );
            s.open("main.mbr", None, w, cx);
            let files = s.attachments();
            assert_eq!(files.len(), 2);
            assert_eq!(files[0].path, "main.mbr");
            assert_eq!(files[1].path, "a.asm");
            s.chat.history.push((
                "Explain my project".into(),
                "**Example**\n\n```asm\nhalt\n```".into(),
            ));
            cx.notify();
        });
        w.refresh();
        w.draw(cx).clear(cx);
    });
}
