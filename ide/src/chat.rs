//! Each workspace has a fresh chat and cancels outstanding jobs when closed.
//! The signed-in IDE account outlives the workspace. Private relays stay local.
#[cfg(target_family = "wasm")]
#[path = "chat/browser.rs"]
mod browser;
#[path = "chat/context.rs"]
mod context;
#[path = "chat/relay.rs"]
mod relay;
use crate::{
    Cx, Ide,
    ui::{
        ACTIVE, BASE, BG, EDGE, GREEN, MONO, MUTED, ORANGE, RED, TEXT, col, command, glyph, row,
        tip, tool,
    },
};
use anyhow::Result;
use context::{Attachment, Prompt, Reply};
use gpui::{
    ClipboardItem, Div, Entity, FontWeight, ScrollHandle, Window, div, prelude::*, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::{
    IndexPath, Sizable,
    select::{SearchableVec, Select, SelectState},
    text::TextView,
};
#[cfg(not(target_family = "wasm"))]
use relay::Job;
use relay::{Patch, Relay};
use sha2::{Digest, Sha256};
#[cfg(not(target_family = "wasm"))]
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
        let (model, effort) = context::defaults(&models);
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

// Activity is for display only. The next prompt and Copy response use
// just the final answer, never summaries, tool receipts or partial text.
struct Exchange {
    question: String,
    answer: String,
    activity: Activity,
    collapsed: bool,
}

#[derive(Debug, PartialEq)]
enum Entry {
    Message(String),
    Summary(String),
    Tool {
        label: String,
        result: Option<(String, bool)>,
    },
}

#[derive(Default)]
struct Activity {
    entries: Vec<Entry>,
    turn_start: usize,
    omitted: bool,
}

impl Activity {
    // Limit the visible backlog independently of the agent's run length.
    fn bound(&mut self) {
        let mut left = 64 * 1024;
        let mut keep = 0;
        for entry in self.entries.iter().rev().take(96) {
            let bytes = match entry {
                Entry::Message(s) | Entry::Summary(s) => s.len(),
                Entry::Tool { label, result } => {
                    label.len() + result.as_ref().map_or(0, |(s, _)| s.len())
                }
            };
            if bytes > left {
                break;
            }
            left -= bytes;
            keep += 1;
        }
        let remove = self.entries.len() - keep;
        if remove > 0 {
            self.entries.drain(..remove);
            self.turn_start = self.turn_start.saturating_sub(remove);
            self.omitted = true;
        }
    }

    fn turn(&mut self) {
        self.turn_start = self.entries.len();
    }

    fn append(&mut self, chunk: String, summary: bool) {
        if chunk.is_empty() {
            return;
        }
        match (self.entries[self.turn_start..].last_mut(), summary) {
            (Some(Entry::Message(text)), false) | (Some(Entry::Summary(text)), true) => {
                text.push_str(&chunk);
            }
            (_, true) => self.entries.push(Entry::Summary(chunk)),
            (_, false) => self.entries.push(Entry::Message(chunk)),
        }
        self.bound();
    }

    fn start_tool(&mut self, label: String) {
        self.entries.push(Entry::Tool {
            label,
            result: None,
        });
        self.bound();
    }

    fn end_tool(&mut self, detail: String, success: bool) {
        if let Some(Entry::Tool { result, .. }) = self.entries.last_mut() {
            *result = Some((detail, success));
            self.bound();
        }
    }

    fn finish(&mut self) -> Self {
        // The last model turn has now arrived as a complete answer, even
        // if its streaming text was split by one or more summary items.
        let mut completed = std::mem::take(self);
        let mut index = 0;
        let start = completed.turn_start;
        completed.entries.retain(|entry| {
            let keep = index < start || !matches!(entry, Entry::Message(_));
            index += 1;
            keep
        });
        completed
    }
}

#[cfg(not(target_family = "wasm"))]
type Running = (Receiver<Reply>, Arc<AtomicBool>);
#[cfg(target_family = "wasm")]
type Running = browser::Running;

pub(crate) struct Chat {
    base: Field,
    key: Field,
    custom: Field,
    question: Entity<TextareaState>,
    connection: Option<Connection>,
    #[cfg(not(target_family = "wasm"))]
    loading: Option<Relay>,
    config: bool,
    agent: bool,
    running: Option<Running>,
    status: String,
    failure: Option<String>,
    history: Vec<Exchange>,
    prompt: String,
    activity: Activity,
    last: String,
    write: Option<(Patch, tokio::sync::oneshot::Sender<Result<(), String>>)>,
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
            #[cfg(not(target_family = "wasm"))]
            loading: None,
            config: false,
            agent: false,
            running: None,
            status: String::new(),
            failure: None,
            history: vec![],
            prompt: String::new(),
            activity: Activity::default(),
            last: String::new(),
            write: None,
            preview: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn cancel(&mut self) {
        self.write = None;
        #[cfg(not(target_family = "wasm"))]
        self.loading.take();
        if let Some(job) = self.running.take() {
            #[cfg(not(target_family = "wasm"))]
            job.1.store(true, Ordering::Relaxed);
            #[cfg(target_family = "wasm")]
            drop(job);
            self.status = "Stopped".into();
        }
    }

    fn clear(&mut self) {
        self.cancel();
        self.clear_turn();
        self.history.clear();
        self.last.clear();
        self.preview = None;
        self.status.clear();
    }

    fn clear_turn(&mut self) {
        self.failure = None;
        self.prompt.clear();
        self.activity = Activity::default();
    }

    #[cfg(not(target_family = "wasm"))]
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

    #[cfg(not(target_family = "wasm"))]
    fn lab_session(&self) -> Option<(&str, bool)> {
        self.connection
            .as_ref()
            .map(|c| &c.relay)
            .or(self.loading.as_ref())
            .and_then(Relay::lab_session)
    }

    #[cfg(not(target_family = "wasm"))]
    fn load_models(&mut self, relay: Relay, w: &mut Window, cx: &mut Cx) {
        // Drop the masked input, including its undo history, after handoff.
        self.key = field("API token (optional)", true, w, cx);
        self.clear();
        if relay.is_hosted() {
            self.loading = Some(relay.clone());
        }
        self.status = "Loading models…".into();
        self.spawn(move |job| {
            let models = relay.models()?;
            let _ = job.tx.send(Reply::Connected(relay, models));
            Ok(())
        });
        cx.notify();
    }

    #[cfg(not(target_family = "wasm"))]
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
        self.load_models(relay, w, cx);
    }

    fn next_reply(&self) -> Option<Reply> {
        #[cfg(target_family = "wasm")]
        return self.running.as_ref()?.poll();
        #[cfg(not(target_family = "wasm"))]
        match self.running.as_ref()?.0.try_recv() {
            Ok(reply) => Some(reply),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Reply::Failure("Relay worker stopped".into()))
            }
        }
    }

    pub(crate) fn poll(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        let mut changed = false;
        // Yield to input and painting even when the relay is continuously
        // streaming. Stop stays responsive on long runs.
        for _ in 0..512 {
            let Some(msg) = self.next_reply() else { break };
            changed = true;
            match msg {
                Reply::Connected(relay, models) => {
                    self.status.clear();
                    #[cfg(not(target_family = "wasm"))]
                    self.loading.take();
                    self.connection = Some(Connection::new(relay, models, w, cx));
                    self.config = false;
                    self.running = None;
                }
                Reply::Progress(s) => self.status = s,
                Reply::Turn => self.activity.turn(),
                Reply::Text(chunk) => {
                    self.status = "Responding…".into();
                    self.activity.append(chunk, false);
                    self.scroll.scroll_to_bottom();
                }
                Reply::Summary(chunk) => {
                    self.status = "Thinking…".into();
                    self.activity.append(chunk, true);
                    self.scroll.scroll_to_bottom();
                }
                Reply::ToolStart(label) => {
                    self.status = "Using workspace tools…".into();
                    self.activity.start_tool(label);
                    self.scroll.scroll_to_bottom();
                }
                Reply::ToolEnd(detail, success) => {
                    self.activity.end_tool(detail, success);
                    self.scroll.scroll_to_bottom();
                }
                Reply::Write(patch, ack) => {
                    self.write = Some((patch, ack));
                    break;
                }
                #[cfg(not(target_family = "wasm"))]
                Reply::ConfirmRtl(detail, ack) => {
                    if !self.agent {
                        let _ = ack.send(false);
                        continue;
                    }
                    let answer = w.prompt(
                        gpui::PromptLevel::Warning,
                        "Allow this local RTL check?",
                        Some(&detail),
                        &["Cancel", "Allow once"],
                        cx,
                    );
                    cx.spawn_in(w, async move |this, cx| {
                        let allowed = answer.await == Ok(1)
                            && cx
                                .update(|_, cx| {
                                    this.update(cx, |s, _| s.chat.agent && !s.project.guest)
                                        .unwrap_or(false)
                                })
                                .unwrap_or(false);
                        let _ = ack.send(allowed);
                    })
                    .detach();
                }
                Reply::Answer(q, a) => {
                    self.history.push(Exchange {
                        question: q,
                        answer: a,
                        activity: self.activity.finish(),
                        collapsed: true,
                    });
                    while self.history.len() > 5
                        || self.history.len() > 1
                            && self
                                .history
                                .iter()
                                .map(|item| item.question.len() + item.answer.len())
                                .sum::<usize>()
                                > 12000
                    {
                        self.history.remove(0);
                    }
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
                            if self.activity.entries.is_empty() {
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

#[path = "chat/panel.rs"]
mod panel;

impl Ide {
    // Drop the old receiver before a stale model list, streamed answer or
    // workspace write can arrive. A late 401 only affects its own account.
    #[cfg(not(target_family = "wasm"))]
    fn check_chat_session(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        let Some((token, rejected)) = self.chat.lab_session() else {
            return false;
        };
        if self.account.read(cx).bearer() == Some(token) {
            if !rejected {
                return false;
            }
            self.account.update(cx, |a, c| a.invalidate(token, c));
        }
        self.chat = Chat::new(w, cx);
        true
    }

    #[cfg(not(target_family = "wasm"))]
    fn default_chat_relay(&self, cx: &Cx) -> Option<Relay> {
        if !self.chat_open
            || self.chat.config
            || self.chat.connection.is_some()
            || self.chat.running.is_some()
        {
            return None;
        }
        self.account.read(cx).bearer().map(Relay::lab)
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn sync_account(&mut self, w: &mut Window, cx: &mut Cx) {
        self.check_chat_session(w, cx);
        if let Some(relay) = self.default_chat_relay(cx) {
            self.chat.load_models(relay, w, cx);
        }
        cx.notify();
    }

    pub(crate) fn start_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        self.chat_open = true;
        #[cfg(not(target_family = "wasm"))]
        self.sync_account(w, cx);
        if self.chat.connection.is_some() && !self.chat.config && self.chat.preview.is_none() {
            self.chat.question.update(cx, |ed, cx| ed.focus(w, cx));
        }
        cx.notify();
    }

    // Keep generated assembly, SDK docs and read-only reference tabs out of
    // both the workspace snapshot and the open file list.
    fn chat_tabs(&self, _cx: &Cx) -> Vec<String> {
        let tabs = self
            .project
            .tabs
            .iter()
            .filter(|p| self.project.files.contains_key(*p))
            .cloned();
        #[cfg(not(target_family = "wasm"))]
        let tabs = tabs.chain(
            self.rtl
                .iter()
                .map(|v| v.read(_cx))
                .filter(|r| r.is_shared_guest() || self.project.root.as_deref() == Some(r.root()))
                .flat_map(|r| r.tabs())
                .map(|t| t.path)
                .filter(|path| self.project.rtl_files.contains(path)),
        );
        tabs.collect()
    }

    fn attachments(&self, _cx: &Cx) -> Vec<Attachment> {
        let p = &self.project;
        let first = if p.files.contains_key(&p.active) {
            &p.active
        } else {
            &p.entry
        };
        let attach = |path: String, code: String, editable: bool| Attachment {
            path,
            line: 1,
            start: 0,
            editable,
            version: Sha256::digest(code.as_bytes()).into(),
            code,
        };
        #[cfg(not(target_family = "wasm"))]
        let sources = self.workspace_sources(_cx);
        #[cfg(target_family = "wasm")]
        let sources = &p.files;
        let mut files: Vec<_> = sources
            .get_key_value(first)
            .into_iter()
            .chain(sources.iter().filter(|(path, _)| *path != first))
            .map(|(path, code)| {
                let editable =
                    !crate::project::valid_rtl(path) || (!p.guest && code.len() <= 1_000_000);
                attach(path.clone(), code.clone(), editable)
            })
            .collect();
        #[cfg(not(target_family = "wasm"))]
        {
            if self.rtl_active
                && let Some(view) = &self.rtl
                && (view.read(_cx).is_shared_guest()
                    || p.root.as_deref() == Some(view.read(_cx).root()))
                && let Some(t) = view.read(_cx).tabs().find(|t| t.active)
                && let Some(i) = files.iter().position(|f| f.path == t.path)
            {
                files[..=i].rotate_right(1);
            }
        }
        // A directory with no source descendants has no entry in the file list.
        // Preserve it as a read-only path with a trailing slash.
        let occupied = files
            .iter()
            .flat_map(|f| f.path.match_indices('/').map(move |(i, _)| &f.path[..i]))
            .collect::<std::collections::BTreeSet<_>>();
        let empty: Vec<_> = p
            .dirs
            .iter()
            .filter(|dir| !occupied.contains(dir.as_str()))
            .map(|dir| attach(format!("{dir}/"), String::new(), false))
            .collect();
        files.extend(empty);
        files
    }

    #[cfg(not(target_family = "wasm"))]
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
        #[cfg(not(target_family = "wasm"))]
        if self.check_chat_session(w, cx) {
            cx.notify();
            return;
        }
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
            history: self
                .chat
                .history
                .iter()
                .map(|item| (item.question.clone(), item.answer.clone()))
                .collect(),
            agent: self.chat.agent,
            open_tabs: self.chat_tabs(cx),
            files: self.attachments(cx),
            entry: self.project.entry.clone(),
            #[cfg(not(target_family = "wasm"))]
            rtl: (self.chat.agent && !self.project.guest).then(|| {
                self.rtl
                    .as_ref()
                    .map(|r| r.read(cx))
                    .filter(|r| {
                        r.is_shared_guest() || Some(r.root()) == self.project.root.as_deref()
                    })
                    .map(|r| r.check_target(self.rtl_active))
                    .unwrap_or_default()
            }),
            diagnostics: self.chat_diagnostics(),
        };
        self.chat.clear_turn();
        self.chat.prompt = question.clone();
        self.chat.last = question;
        self.chat.preview = None;
        self.chat.status = "Preparing workspace context…".into();
        self.chat
            .question
            .update(cx, |ed, cx| ed.set_value("", w, cx));
        #[cfg(not(target_family = "wasm"))]
        self.chat.spawn(move |job| prompt.ask(relay, job));
        #[cfg(target_family = "wasm")]
        self.chat.request(prompt, relay);
        self.chat.scroll.scroll_to_bottom();
        cx.notify();
    }

    // Serialize changes on the UI thread, acknowledging only a committed
    // edit. The relay worker cannot race ahead with a stale file snapshot.
    pub(crate) fn poll_chat(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        #[cfg(not(target_family = "wasm"))]
        if self.check_chat_session(w, cx) {
            return true;
        }
        let changed = self.chat.poll(w, cx);
        if let Some((patch, ack)) = self.chat.write.take() {
            let result = self.write_chat(patch, w, cx);
            if let Err(e) = &result {
                self.error(format!("Agent edit failed. {e}"));
            }
            let _ = ack.send(result.map_err(|_| {
                "Write failed. The file may have changed or could not be saved.".to_string()
            }));
        }
        changed
    }

    #[cfg(not(target_family = "wasm"))]
    fn write_chat_rtl(&mut self, patch: Patch, w: &mut Window, cx: &mut Cx) -> Result<()> {
        use crate::project;
        use anyhow::{Context as _, ensure};
        use std::io::Write;
        let path = &patch.path;
        ensure!(
            self.chat.agent && !self.project.guest,
            "Read-only workspace"
        );
        if self.project.root.is_none() {
            let mut text = if patch.create {
                self.project.validate_document(path)?;
                ensure!(
                    patch.start == 0 && patch.before.is_empty() && patch.after.len() <= 50_000,
                    "Invalid new RTL file"
                );
                String::new()
            } else {
                let source = self.project.rtl_buffers.get(path).context("File removed")?;
                ensure!(
                    patch.valid(source),
                    "The file changed while the agent was working"
                );
                source.clone()
            };
            text.replace_range(patch.start..patch.start + patch.before.len(), &patch.after);
            return self.write_memory_rtl(path, text, w, cx);
        }
        if self.session.is_some() {
            self.ensure_rtl(w, cx)?;
        }
        let root = self.project.root.as_ref().unwrap();
        let design = self.rtl.as_ref().filter(|r| r.read(cx).root() == root);
        if patch.create {
            ensure!(
                !self.project.rtl_files.contains(path)
                    && patch.before.is_empty()
                    && patch.start == 0
                    && patch.after.len() <= 50_000,
                "Invalid new RTL file"
            );
            let file = project::destination(root, path, true)?;
            project::atomic(&file, |f| Ok(f.write_all(patch.after.as_bytes())?), true)?;
            self.project.rtl_files.insert(path.clone());
            if let Some(view) = design {
                if let Err(e) = view.update(cx, |r, c| {
                    r.disable_auto();
                    r.add_workspace_sources(&self.project.rtl_files, w, c)
                }) {
                    self.rtl_notice(e, cx);
                }
            }
        } else {
            ensure!(self.project.rtl_files.contains(path), "File removed");
            let file = project::destination(root, path, false)?;
            ensure!(
                file.symlink_metadata()?.is_file() && file.canonicalize()? == file,
                "File replaced"
            );
            let range = patch.start..patch.start + patch.before.len();
            if let Some(view) = design
                && let Some(old) = view.read(cx).source_text(&file, cx)
            {
                ensure!(
                    patch.valid(&old),
                    "The file changed while the agent was working"
                );
                view.update(cx, |r, c| {
                    r.apply_workspace_edit(&file, &old, range, &patch.after, c)
                })?;
            } else {
                let mut text = project::read(std::fs::File::open(&file)?)?;
                ensure!(
                    patch.valid(&text),
                    "The file changed while the agent was working"
                );
                text.replace_range(range, &patch.after);
                project::atomic(&file, |f| Ok(f.write_all(text.as_bytes())?), false)?;
            }
        }
        self.status = format!("Agent wrote {path}");
        cx.notify();
        Ok(())
    }

    fn write_chat(&mut self, patch: Patch, w: &mut Window, cx: &mut Cx) -> Result<()> {
        let path = &patch.path;
        #[cfg(not(target_family = "wasm"))]
        if crate::project::valid_rtl(path) {
            return self.write_chat_rtl(patch, w, cx);
        }
        anyhow::ensure!(
            self.chat.agent && crate::project::valid(path),
            "Read-only request or invalid path"
        );
        let old = if patch.create {
            #[cfg(not(target_family = "wasm"))]
            self.project.validate_new_file(path)?;
            #[cfg(target_family = "wasm")]
            {
                anyhow::ensure!(
                    !self.project.files.contains_key(path),
                    "File already exists"
                );
            }
            anyhow::ensure!(
                patch.start == 0 && patch.before.is_empty() && patch.after.len() <= 1_000_000,
                "Invalid new file"
            );
            String::new()
        } else {
            let current = self
                .project
                .files
                .get(path)
                .ok_or_else(|| anyhow::anyhow!("File removed"))?;
            anyhow::ensure!(
                patch.valid(current),
                "The file changed while the agent was working."
            );
            current.clone()
        };
        if let Some(editor) = self.editors.get(path) {
            anyhow::ensure!(
                editor.read(cx).value().to_string() == old,
                "The editor has newer changes."
            );
        }
        let range = patch.start..patch.start + patch.before.len();
        let mut next = old.clone();
        next.replace_range(range.clone(), &patch.after);

        // Use the same checked, atomic save and no-clobber create paths as
        // the editor. A disk conflict must leave the open buffer untouched.
        #[cfg(not(target_family = "wasm"))]
        {
            if patch.create && self.project.root.is_some() {
                self.project.create_local(path, &next)?;
            } else {
                self.project.files.insert(path.clone(), next.clone());
                let result = if self.project.root.is_some() {
                    self.project.save(path)
                } else {
                    self.project.autosave()
                };
                if patch.create {
                    self.project.files.remove(path);
                } else {
                    self.project.files.insert(path.clone(), old.clone());
                }
                result?;
            }
            if self.project.root.is_some() {
                self.folders.cancel_scan();
            }
        }
        #[cfg(target_family = "wasm")]
        {
            let total: usize = self.project.files.values().map(String::len).sum();
            anyhow::ensure!(
                total - old.len() + next.len() <= 16_000_000,
                "Workspace size limit reached"
            );
            if patch.create {
                anyhow::ensure!(
                    self.project.files.len() < 1024 && path.split('/').count() <= 32,
                    "Workspace file limit reached"
                );
                self.project.dirs = self.project.checked_dirs(Some(path), None)?;
            }
        }
        if patch.create {
            self.project.files.insert(path.clone(), old);
        }
        #[cfg(not(target_family = "wasm"))]
        let focus = w.focused(cx);
        if !self.editors.contains_key(path) {
            #[cfg(target_family = "wasm")]
            self.open_background(path, w, cx);
            #[cfg(not(target_family = "wasm"))]
            self.open(path, None, w, cx);
        }
        self.editors[path].update(cx, |ed, cx| {
            ed.set_selected_range(range, cx);
            ed.replace(patch.after, w, cx);
        });
        #[cfg(not(target_family = "wasm"))]
        if let Some(handle) = focus {
            handle.focus(w, cx);
        }
        self.project.files.insert(path.clone(), next);
        if patch.create {
            #[cfg(not(target_family = "wasm"))]
            if path == crate::project::WORKSPACE {
                self.project.entry = crate::project::primary(&self.project.files);
            }
            self.project.normalize();
        }
        self.pending_symbols.insert(path.clone());
        #[cfg(not(target_family = "wasm"))]
        {
            self.modified_by("Agent", cx);
            self.breakpoints(cx);
        }
        #[cfg(target_family = "wasm")]
        {
            self.workspace_edited("Agent", !crate::project::valid_rtl(path), cx);
            anyhow::ensure!(
                self.storage_error.is_empty(),
                "Edited in memory only. Download a ZIP before reloading."
            );
        }
        self.status = format!("Agent wrote {path}");
        Ok(())
    }
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn account_changes_cancel_only_shared_chat(cx: &mut gpui::TestAppContext) {
    use crate::{Files, Project};
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut p = Project::from_files("Chat", Files::new());
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    let token = "a".repeat(64);
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            s.account.update(cx, |a, c| a.set_test_session(&token, c));
            s.sync_account(w, cx);
            assert!(s.chat.running.is_none() && s.default_chat_relay(cx).is_none());

            // Simulate a completed model request without contacting the relay.
            s.chat_open = true;
            let relay = s.default_chat_relay(cx).unwrap();
            assert!(relay.lab_session() == Some((token.as_str(), false)));
            s.chat.connection = Some(Connection::new(relay, vec![], w, cx));
            s.start_chat(w, cx);
            assert!(s.default_chat_relay(cx).is_none());
            let (tx, rx) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            s.chat.running = Some((rx, cancelled.clone()));
            assert!(
                tx.send(Reply::Answer("private".into(), "late".into()))
                    .is_ok()
            );
            s.account.update(cx, |a, c| a.invalidate(&token, c));
            assert!(s.poll_chat(w, cx));
            assert!(cancelled.load(Ordering::Relaxed));
            assert!(s.chat.connection.is_none() && s.chat.history.is_empty());
            assert!(tx.send(Reply::Turn).is_err());

            // Signing into Lab must leave an explicit private account alone.
            let private = Relay::new("http://localhost:1234", "other".into()).unwrap();
            s.chat.connection = Some(Connection::new(private, vec![], w, cx));
            s.account.update(cx, |a, c| a.set_test_session(&token, c));
            s.sync_account(w, cx);
            assert!(s.default_chat_relay(cx).is_none());
            s.account.update(cx, |a, c| a.invalidate(&token, c));
            s.sync_account(w, cx);
            assert!(!s.chat.connection.as_ref().unwrap().relay.is_hosted());
        });
    });
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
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
                if partial.is_empty() {
                    assert!(c.activity.entries.is_empty());
                } else {
                    assert_eq!(c.activity.entries, [Entry::Message(partial.to_owned())]);
                }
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
            assert!(s.chat.failure.is_none() && s.chat.activity.entries.is_empty());
        });
    });
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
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
            let files = s.attachments(cx);
            assert_eq!(files.len(), 2);
            assert_eq!(files[0].path, "main.mbr");
            assert_eq!(files[1].path, "a.asm");
            s.chat.history.push(Exchange {
                question: "Explain my project".into(),
                answer: "**Example**\n\n```asm\nhalt\n```".into(),
                activity: Activity::default(),
                collapsed: false,
            });
            cx.notify();
        });
        w.refresh();
        w.draw(cx).clear(cx);
    });
}

#[test]
fn activity_keeps_intermediate_messages_and_replaces_only_final_stream() {
    let mut log = Activity::default();
    for _ in 0..9 {
        log.turn();
        log.append("Inspect ".into(), true);
        log.append("the entry".into(), true);
        log.append("Looking at ".into(), false);
        log.append("main.mbr".into(), false);
        log.start_tool("Read main.mbr".into());
        log.end_tool("4 lines".into(), true);
    }
    log.turn();
    log.append("Checking the result".into(), true);
    log.append("Final".into(), false);
    log.append(" answer".into(), false);
    assert_eq!(
        log.entries.last(),
        Some(&Entry::Message("Final answer".into()))
    );
    let completed = log.finish();
    assert!(log.entries.is_empty());
    assert_eq!(completed.entries.len(), 28);
    assert_eq!(
        completed.entries[0],
        Entry::Summary("Inspect the entry".into())
    );
    assert_eq!(
        completed.entries[1],
        Entry::Message("Looking at main.mbr".into())
    );
    assert_eq!(
        completed.entries[2],
        Entry::Tool {
            label: "Read main.mbr".into(),
            result: Some(("4 lines".into(), true))
        }
    );
    assert_eq!(
        completed.entries.last(),
        Some(&Entry::Summary("Checking the result".into()))
    );
}

#[test]
fn long_activity_evicts_old_rows_without_losing_the_current_turn() {
    let mut log = Activity::default();
    for i in 0..300 {
        log.turn();
        log.append(format!("Reading {i}"), false);
        log.start_tool("Read".into());
        log.end_tool("No match".into(), true);
    }
    log.turn();
    log.append("Done".into(), false);
    let completed = log.finish();
    assert!(completed.omitted);
    assert!(completed.entries.len() < 96);
    assert!(
        completed
            .entries
            .contains(&Entry::Message("Reading 299".into()))
    );
    assert!(!completed.entries.contains(&Entry::Message("Done".into())));
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn agent_writes_acknowledge_editor_and_disk_or_reject_conflicts(cx: &mut gpui::TestAppContext) {
    use std::fs;
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("main.mbr");
    fs::write(&path, "// one").unwrap();
    let (ide, cx) = cx.add_window_view(|w, cx| {
        Ide::with_project(
            crate::Project::open(dir.path()).unwrap(),
            "Ready".into(),
            w,
            cx,
        )
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            let edit = |before: &str, after: &str| Patch {
                path: "main.mbr".into(),
                create: false,
                start: 0,
                before: before.into(),
                after: after.into(),
                version: Sha256::digest(before.as_bytes()).into(),
            };
            assert!(s.write_chat(edit("// one", "// two"), w, cx).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "// one");
            s.chat.agent = true;
            let (tx, rx) = mpsc::channel();
            s.chat.running = Some((rx, Arc::new(AtomicBool::new(false))));
            let (ack, mut done) = tokio::sync::oneshot::channel();
            assert!(tx.send(Reply::Write(edit("// one", "// two"), ack)).is_ok());
            assert!(s.poll_chat(w, cx));
            assert!(done.try_recv().unwrap().is_ok());
            assert_eq!(s.project.files["main.mbr"], "// two");
            assert_eq!(s.editors["main.mbr"].read(cx).value().to_string(), "// two");
            assert_eq!(fs::read_to_string(&path).unwrap(), "// two");
            assert!(!s.project.dirty("main.mbr"));
            assert!(s.write_chat(edit("// one", "// stale"), w, cx).is_err());

            fs::write(&path, "// changed outside").unwrap();
            assert!(s.write_chat(edit("// two", "// conflict"), w, cx).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "// changed outside");
            assert_eq!(s.project.files["main.mbr"], "// two");
            assert_eq!(s.editors["main.mbr"].read(cx).value().to_string(), "// two");

            let new = |path: &str| Patch {
                path: path.into(),
                create: true,
                start: 0,
                before: String::new(),
                after: "// new".into(),
                version: [0; 32],
            };
            assert!(s.write_chat(new("../outside.mbr"), w, cx).is_err());
            s.write_chat(new("src/new.mbr"), w, cx).unwrap();
            assert!(s.write_chat(new("src/new.mbr"), w, cx).is_err());
            assert_eq!(
                fs::read_to_string(dir.path().join("src/new.mbr")).unwrap(),
                "// new"
            );
            assert_eq!(
                s.editors["src/new.mbr"].read(cx).value().to_string(),
                "// new"
            );
            s.chat.cancel();
        });
    });
}

#[cfg(all(test, feature = "ui-tests", not(target_family = "wasm")))]
#[gpui::test]
fn chat_sees_new_folders_and_live_rtl_without_switching_editors(cx: &mut gpui::TestAppContext) {
    use std::fs;
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.mbr"), "fn main() {}").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(
            crate::Project::open(dir.path()).unwrap(),
            "Ready".into(),
            w,
            c,
        )
    });
    fs::create_dir(dir.path().join("empty")).unwrap();
    fs::create_dir(dir.path().join("hdl")).unwrap();
    let path = "hdl/top.sv";
    let file = dir.path().join(path);
    fs::write(&file, "module top; endmodule\n").unwrap();
    let patch = |src: &Attachment| Patch {
        path: path.into(),
        create: false,
        version: src.version,
        start: src.code.find("top").unwrap(),
        before: "top".into(),
        after: "uart".into(),
    };
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            s.project
                .refresh(crate::Project::open(dir.path()).unwrap(), None)
                .unwrap();
            let files = s.attachments(c);
            let source = files.iter().find(|f| f.path == path).unwrap();
            assert!(source.code.contains("module top"));
            assert!(files.iter().any(|f| f.path == "empty/" && !f.editable));
            assert!(s.write_chat(patch(source), w, c).is_err());
            assert!(s.rtl.is_none());
            s.chat.agent = true;
            s.open(path, None, w, c);
        })
    });
    cx.simulate_input("// draft\n");
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            let files = s.attachments(c);
            assert_eq!(files[0].path, path);
            assert!(s.chat_tabs(c).contains(&path.to_owned()));
            assert!(files[0].code.contains("draft"));
            s.write_chat(patch(&files[0]), w, c).unwrap();
            let disk = fs::read_to_string(&file).unwrap();
            assert!(disk.contains("draft") && disk.contains("module uart"));
            assert_eq!(s.attachments(c)[0].code, disk);
            assert!(s.write_chat(patch(&files[0]), w, c).is_err());
            s.write_chat(
                Patch {
                    path: "hdl/defs.svh".into(),
                    create: true,
                    version: [0; 32],
                    start: 0,
                    before: String::new(),
                    after: "`define WIDTH 8".into(),
                },
                w,
                c,
            )
            .unwrap();
            assert!(s.rtl_active);
            assert!(s.attachments(c).iter().any(|f| f.path == "hdl/defs.svh"));
            assert!(
                s.rtl
                    .as_ref()
                    .unwrap()
                    .read(c)
                    .documents()
                    .any(|d| d.path == "hdl/defs.svh")
            );
            assert!(!s.project.files.contains_key(path));
        })
    });
}
