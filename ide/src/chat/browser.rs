//! The browser supplies fetch, worker access and account selection. The Rust
//! prompt, Pi loop, transcript and write path are shared with the desktop.
use super::{Chat, Cx, Prompt, Reply, Window, field};
use crate::host;
use anyhow::{Result, anyhow, ensure};
use pi_core::{AbortHandle, AbortSignal};
use serde_json::{Value, json};
use std::cell::RefCell;
use tokio::sync::{mpsc, oneshot};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = EmberNext, js_name = chatIO)]
    async fn chat_io(id: u32, data: String) -> Result<JsValue, JsValue>;
}

#[derive(Clone, serde::Deserialize)]
pub(super) struct Relay {
    pub base: String,
    hosted: bool,
}

impl Relay {
    pub(super) fn is_hosted(&self) -> bool {
        self.hosted
    }
    pub(super) fn disconnect(&self) {
        host("chat-io", r#"{"action":"disconnect"}"#);
    }
}

#[derive(Clone)]
pub(super) struct Job {
    id: u32,
    pub(super) signal: AbortSignal,
    tx: mpsc::UnboundedSender<Reply>,
}

impl Job {
    pub(super) fn check(&self) -> Result<()> {
        ensure!(!self.signal.is_aborted() && !self.tx.is_closed(), "Stopped");
        Ok(())
    }
    pub(super) fn emit(&self, reply: Reply) -> Result<()> {
        self.check()?;
        self.tx.send(reply).map_err(|_| anyhow!("Stopped"))
    }
    pub(super) async fn io(&self, request: Value) -> Result<String> {
        self.check()?;
        let id = self.id;
        let (tx, rx) = oneshot::channel();
        // Pi tool and provider futures are Send. Keep JS handles on the
        // browser thread and only pass the owned result back into Pi.
        spawn_local(async move {
            let result = match chat_io(id, request.to_string()).await {
                Ok(text) => text
                    .as_string()
                    .ok_or_else(|| anyhow!("Invalid browser response")),
                Err(err) => {
                    let err = js_sys::Error::from(err);
                    if err.name() == "RelayBadRequest" {
                        let field =
                            |key: &str| js_sys::Reflect::get(&err, &key.into()).ok()?.as_string();
                        Err(super::relay::rejection(
                            field("param").as_deref(),
                            field("code").as_deref(),
                        ))
                    } else {
                        Err(anyhow!(
                            err.message()
                                .as_string()
                                .unwrap_or_else(|| "Browser request failed".into())
                        ))
                    }
                }
            };
            let _ = tx.send(result);
        });
        let result = rx.await?;
        self.check()?;
        result
    }
}

pub(super) struct Running {
    id: u32,
    task: Option<(AbortHandle, RefCell<mpsc::UnboundedReceiver<Reply>>)>,
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Some((abort, _)) = &self.task {
            abort.abort();
        }
        host(
            "chat-io",
            &json!({"action":"cancel","id":self.id}).to_string(),
        );
    }
}

impl Running {
    pub(super) fn poll(&self) -> Option<Reply> {
        if let Some((_, rx)) = &self.task {
            return match rx.borrow_mut().try_recv() {
                Ok(event) => Some(event),
                Err(mpsc::error::TryRecvError::Empty) => None,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    Some(Reply::Failure("Agent stopped".into()))
                }
            };
        }
        let result = host("chat-poll", &self.id.to_string());
        if result.is_empty() {
            return None;
        }
        Some(
            serde_json::from_str(&result)
                .unwrap_or_else(|_| Reply::Failure("Invalid connection response.".into())),
        )
    }
}

impl Chat {
    fn begin(&mut self, command: Value) {
        match host("chat-io", &command.to_string()).parse::<u32>() {
            Ok(id) => self.running = Some(Running { id, task: None }),
            Err(_) => self.status = "Could not start the browser chat adapter.".into(),
        }
    }

    pub(super) fn sign_in(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.running.is_some() {
            return;
        }
        self.key = field("API token (optional)", true, w, cx);
        self.clear();
        self.status = "Finish Pocket ID sign-in in the new tab.".into();
        self.begin(json!({"action":"signin"}));
        cx.notify();
    }

    pub(super) fn connect(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.running.is_some() {
            return;
        }
        let base = self.base.read(cx).value().to_string();
        let token = self.key.read(cx).value().trim().to_owned();
        self.key = field("API token (optional)", true, w, cx);
        self.clear();
        self.status = "Loading models…".into();
        self.begin(json!({"action":"connect","base":base,"token":token}));
        cx.notify();
    }

    pub(super) fn request(&mut self, prompt: Prompt, relay: Relay) {
        self.begin(json!({"action":"begin"}));
        let Some(running) = self.running.as_mut() else {
            return;
        };
        let (handle, signal) = AbortHandle::new();
        let (tx, rx) = mpsc::unbounded_channel();
        running.task = Some((handle, RefCell::new(rx)));
        let job = Job {
            id: running.id,
            signal,
            tx,
        };
        spawn_local(async move {
            if let Err(error) = prompt.ask_async(relay, &job).await {
                let _ = job.emit(Reply::Failure(error.to_string()));
            }
        });
    }
}
