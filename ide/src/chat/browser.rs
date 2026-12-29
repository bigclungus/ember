//! Browser transport for the shared chat panel. Keep relay credentials and
//! in-flight requests inside the JS adapter. Only UI events return via poll.
use super::{
    Chat, Cx, Prompt, Reply, Window,
    context::{AGENT_SYSTEM, ASK_SYSTEM},
    field,
};
use crate::host;
use serde_json::{Value, json};

#[derive(serde::Deserialize)]
pub(super) struct Relay {
    pub base: String,
    hosted: bool,
}

impl Relay {
    pub(super) fn is_pocket(&self) -> bool {
        self.hosted
    }

    pub(super) fn disconnect(&self) {
        host("chat-io", r#"{"action":"disconnect"}"#);
    }
}

pub(super) struct Running(u32);

impl Running {
    pub(super) fn cancel(self) {
        host(
            "chat-io",
            &json!({"action": "cancel", "id": self.0}).to_string(),
        );
    }

    pub(super) fn poll(&self) -> Option<Reply> {
        let event = host("chat-poll", &self.0.to_string());
        if event.is_empty() {
            return None;
        }
        Some(serde_json::from_str(&event).unwrap_or_else(|_| {
            Reply::Failure("Invalid response from the browser chat adapter.".into())
        }))
    }
}

impl Chat {
    fn begin(&mut self, command: Value) {
        match host("chat-io", &command.to_string()).parse::<u32>() {
            Ok(id) => self.running = Some(Running(id)),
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

    pub(super) fn request(&mut self, prompt: Prompt) {
        let user = prompt.user();
        let system = if prompt.agent {
            AGENT_SYSTEM.to_owned()
        } else {
            format!(
                "{ASK_SYSTEM} Keywords {}. Registers {:?}. Operations {:?}.",
                ember_compiler::KEYWORDS,
                ember_asm::REGS,
                ember_asm::OPS,
            )
        };
        self.begin(json!({
            "action": "ask",
            "agent": prompt.agent,
            "system": system,
            "model": prompt.model,
            "effort": prompt.effort,
            "question": prompt.question,
            "user": user,
            "history": prompt.history,
            "entry": prompt.entry,
            // Only the agent needs the full in-memory copy for local tools.
            "files": if prompt.agent { prompt.files } else { Vec::new() },
        }));
    }
}
