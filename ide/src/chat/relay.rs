//! No editor handles or filesystem/network tools are exposed to the model.
//! Pi drives the agent loop. The only tools are scoped to the in-memory snapshot.
#[path = "relay/agent.rs"]
mod agent;
#[path = "relay/tools.rs"]
mod tools;
#[cfg(target_family = "wasm")]
pub(super) use super::browser::{Job, Relay};
pub(super) use super::context::Reply;
use super::context::{Attachment, Prompt, clip, system, tool_names};
#[cfg(all(test, not(target_family = "wasm")))]
use super::context::{defaults, workspace_context};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
#[cfg(not(target_family = "wasm"))]
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    time::Duration,
};

#[cfg(not(target_family = "wasm"))]
const LAB_RELAY: &str = "https://apps.clung.us/ember-lab/relay";

#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(super) struct Relay {
    pub base: String,
    token: Arc<str>,
    // Only the built-in connection may invalidate the shared session. The
    // worker and UI share this flag even when Pi wraps transport errors.
    rejected: Option<Arc<AtomicBool>>,
}

#[cfg(not(target_family = "wasm"))]
impl Relay {
    pub fn new(raw: &str, token: String) -> Result<Self> {
        let mut url = url::Url::parse(raw.trim()).context("Enter a valid relay URL")?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        ensure!(
            (url.scheme() == "https" || url.scheme() == "http" && local)
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "Use HTTPS or loopback HTTP without credentials, query parameters or fragments"
        );
        ensure!(!token.chars().any(char::is_control), "Invalid relay token");
        if url.path() == "/" {
            url.set_path("/v1");
        }
        Ok(Self {
            base: url.as_str().trim_end_matches('/').into(),
            token: token.into(),
            rejected: None,
        })
    }

    pub fn lab(token: &str) -> Self {
        Self {
            base: LAB_RELAY.into(),
            token: token.into(),
            rejected: Some(Arc::new(AtomicBool::new(false))),
        }
    }

    pub fn is_hosted(&self) -> bool {
        self.rejected.is_some()
    }

    pub fn lab_session(&self) -> Option<(&str, bool)> {
        Some((&self.token, self.rejected.as_ref()?.load(Ordering::Acquire)))
    }

    fn request(&self, path: &str, post: Option<&Value>, timeout: u64) -> Result<ureq::Body> {
        if self.is_hosted() {
            ensure!(self.base == LAB_RELAY, "Invalid hosted relay address");
        }
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .new_agent();
        let url = format!("{}/{path}", self.base);
        let auth = format!("Bearer {}", self.token);
        let response = if let Some(payload) = post {
            let mut req = agent.post(url).content_type("application/json");
            if !self.token.is_empty() {
                req = req.header("Authorization", &auth);
            }
            req.send_json(payload)
        } else {
            let mut req = agent.get(url);
            if !self.token.is_empty() {
                req = req.header("Authorization", &auth);
            }
            req.call()
        };
        let response = response.map_err(|_| {
            anyhow::anyhow!("Could not reach RelayPool. Check the base URL and network.")
        })?;
        match response.status().as_u16() {
            200..=299 => Ok(response.into_body()),
            401 if self.is_hosted() => {
                if let Some(rejected) = &self.rejected {
                    rejected.store(true, Ordering::Release);
                }
                bail!("Your Ember session expired. Sign in again.")
            }
            403 if self.is_hosted() => bail!("Your Ember account cannot use Chat."),
            401 | 403 => bail!("Check the relay token or reconnect"),
            429 => bail!("Relay busy or rate limited. Retry later."),
            413 => {
                bail!("Request too large for RelayPool. Start a new chat or shorten your prompt.")
            }
            400 => {
                let body: Value = response
                    .into_body()
                    .with_config()
                    .limit(16384)
                    .read_json()
                    .unwrap_or_default();
                let error = &body["error"];
                Err(rejection(error["param"].as_str(), error["code"].as_str()))
            }
            n => bail!("RelayPool returned HTTP {n}"),
        }
    }

    pub fn models(&self) -> Result<Vec<String>> {
        let value: Value = self
            .request("models", None, 15)?
            .with_config()
            .limit(2_000_000)
            .read_json()?;
        let list = value["data"].as_array().context("Missing model list")?;
        Ok(list
            .iter()
            .filter_map(|m| m["id"].as_str())
            .filter(|s| !s.is_empty() && s.len() <= 160 && !s.chars().any(char::is_control))
            .take(500)
            .map(String::from)
            .collect())
    }
}

// The hosted relay returns an empty 400 for both invalid transcripts and
// upstream rejections. Only a tool continuation can use a different encoding.
#[derive(Debug)]
struct RejectedInput;

impl std::fmt::Display for RejectedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelayPool rejected the request (HTTP 400). Try a shorter question or a different model.")
    }
}

/// Never display raw error bodies. They may echo authorization headers or source code.
pub(super) fn rejection(param: Option<&str>, code: Option<&str>) -> anyhow::Error {
    let why = match (param, code) {
        (Some("reasoning" | "reasoning.effort"), _) => {
            "Set reasoning effort to Auto or try a different model."
        }
        (Some("tools" | "tool_choice" | "parallel_tool_calls"), _) => {
            "Choose a model with tool support."
        }
        (Some("model"), _) => "Choose a model from the dropdown.",
        (_, Some("context_length_exceeded")) => "Start a new chat or shorten your question.",
        (None, _) | (Some("input"), _) => return anyhow::Error::msg(RejectedInput),
        (Some(field), _) if field.starts_with("input[") || field.starts_with("input.") => {
            return anyhow::Error::msg(RejectedInput);
        }
        _ => "Check the model and its support for tools and reasoning effort.",
    };
    anyhow::anyhow!("RelayPool rejected the request (HTTP 400). {why}")
}

pub(super) struct Patch {
    pub path: String,
    pub create: bool,
    pub start: usize,
    pub before: String,
    pub after: String,
    pub(super) version: [u8; 32],
}
impl Patch {
    fn propose(file: &Attachment, before: &str, after: &str) -> Result<Self> {
        ensure!(file.editable, "Read-only source");
        let pos = file.code.find(before).context("No matching snippet")?;
        ensure!(
            (!before.is_empty() || file.code.is_empty())
                && file.code.rfind(before) == Some(pos)
                && before != after,
            "Choose one unique exact snippet to change"
        );
        ensure!(
            before.len() <= 50_000 && after.len() <= 50_000,
            "Suggest a smaller change"
        );
        Ok(Self {
            path: file.path.clone(),
            create: false,
            start: file.start + pos,
            before: before.into(),
            after: after.into(),
            version: file.version,
        })
    }
    pub fn valid(&self, current: &str) -> bool {
        !self.create
            && self.version == <[u8; 32]>::from(Sha256::digest(current))
            && current.get(self.start..self.start + self.before.len()) == Some(self.before.as_str())
            && current.len() - self.before.len() + self.after.len() <= 1_000_000
    }
    #[cfg(test)]
    pub fn diff(&self) -> String {
        similar::TextDiff::from_lines(&self.before, &self.after)
            .unified_diff()
            .header(&self.path, &self.path)
            .to_string()
    }
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(super) struct Job {
    pub tx: Sender<Reply>,
    pub cancelled: Arc<AtomicBool>,
}

#[cfg(not(target_family = "wasm"))]
impl Job {
    fn check(&self) -> Result<()> {
        ensure!(!self.cancelled.load(Ordering::Relaxed), "Cancelled");
        Ok(())
    }
    fn emit(&self, r: Reply) -> Result<()> {
        self.check()?;
        self.tx.send(r).map_err(|_| anyhow::anyhow!("Cancelled"))
    }
}

#[cfg(not(target_family = "wasm"))]
fn reference(query: &str, limit: usize) -> String {
    let words: std::collections::BTreeSet<String> = query
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|s| {
            s.len() > 2
                && !matches!(
                    *s,
                    "the" | "and" | "this" | "how" | "can" | "for" | "let" | "what"
                )
        })
        .take(40)
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut excerpts = vec![];
    let fixed = [
        ("Manual", crate::MANUAL_TEXT),
        ("Peripheral SDK", include_str!("../../../web/sdk.ts")),
        ("Examples", include_str!("../../../examples/vec.ember")),
        (
            "Compiler architecture",
            include_str!("../../../docs/compiler-architecture.md"),
        ),
    ];
    for &(name, text) in fixed.iter().chain(crate::project::STD.iter()) {
        let mut heading = name;
        let mut part = String::new();
        let mut flush = |heading: &str, part: &mut String| {
            if part.trim().is_empty() {
                return;
            }
            let lower = part.to_ascii_lowercase();
            let title = heading.to_ascii_lowercase();
            let score = words
                .iter()
                .map(|w| usize::from(lower.contains(w)) * 3 + usize::from(title.contains(w)) * 5)
                .sum::<usize>();
            if score > 0 {
                excerpts.push((score, format!("{heading}\n{part}")));
            }
            part.clear();
        };
        for line in text.lines() {
            if line.starts_with("##") {
                flush(heading, &mut part);
                heading = line;
                continue;
            }
            if part.len() > 1250 {
                flush(heading, &mut part)
            }
            part.push_str(line);
            part.push('\n');
        }
        flush(heading, &mut part);
    }
    excerpts.sort_by_key(|item| std::cmp::Reverse(item.0));
    let mut out = String::new();
    for (_, part) in excerpts {
        out.push_str(clip(&part, limit - out.len()));
        if out.len() >= limit {
            break;
        }
    }
    out
}

// GPUI uses workspace-relative paths. Browser tools may still receive the
// leading slash used by the web compiler. Always resolve inside the snapshot.
fn workspace_path(path: &str) -> &str {
    let path = path.strip_prefix("./").unwrap_or(path);
    if cfg!(target_family = "wasm") {
        path.strip_prefix('/').unwrap_or(path)
    } else {
        path
    }
}

async fn lookup(job: &Job, query: &str, limit: usize) -> Result<String> {
    job.check()?;
    #[cfg(target_family = "wasm")]
    return job
        .io(json!({"action":"reference","query":query,"limit":limit}))
        .await;
    #[cfg(not(target_family = "wasm"))]
    Ok(reference(query, limit))
}

// Validate the entire response before Pi dispatches a batch, then enforce
// the same policy at the point of use, including direct calls to Prompt::tool.
fn validate_tool(agent: bool, name: &str) -> Result<()> {
    ensure!(
        tool_names(agent).contains(&name),
        "Tool unavailable in this mode"
    );
    Ok(())
}

impl Prompt {
    #[cfg(not(target_family = "wasm"))]
    fn rtl_action(&self, language: &str, source: &str) -> Option<ember_latch::check::Action> {
        use ember_latch::check::Action;
        let is_rtl = |path: &str| {
            ember_latch::supports(std::path::Path::new(path))
                || path
                    .rsplit_once('#')
                    .is_some_and(|(path, _)| ember_latch::supports(std::path::Path::new(path)))
        };
        match language.to_ascii_lowercase().as_str() {
            "lint" => Some(Action::Lint),
            "test" => Some(Action::Test),
            "simulate" | "rtl" | "verilog" | "systemverilog" | "sv" => Some(Action::Simulate),
            "build" | "run"
                if is_rtl(source)
                    || source.is_empty()
                        && (self.rtl.as_ref().is_some_and(|r| r.active)
                            || self.entry.is_empty()
                                && self.files.iter().any(|f| is_rtl(&f.path))) =>
            {
                Some(Action::Simulate)
            }
            _ => None,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    async fn check_rtl(
        &self,
        action: ember_latch::check::Action,
        source: &str,
        job: &Job,
    ) -> Result<String> {
        let target = self.rtl.as_ref().context(
            "Verilator needs a local desktop workspace. Guests must fork their own copy first.",
        )?;
        let files = self
            .files
            .iter()
            .filter(|f| crate::project::valid_rtl(&f.path))
            .map(|f| (f.path.as_str(), f.code.as_str()));
        let plan = ember_latch::check::Plan::new(action, workspace_path(source), target, files)?;
        let (ack, wait) = tokio::sync::oneshot::channel();
        job.emit(Reply::ConfirmRtl(plan.warning(), ack))?;
        ensure!(
            wait.await.unwrap_or(false),
            "Local RTL check declined. Do not retry."
        );
        job.check()?;
        plan.run_confirmed(&job.cancelled)
    }

    // Compile from the same snapshot the user shared. Resolve local workspace
    // overrides, but never fetch external packages or execute board scripts.
    #[cfg(not(target_family = "wasm"))]
    fn workspace_program(&self, path: &str, run: bool, job: &Job) -> Result<String> {
        use crate::project;
        use ember_cpu::{Cpu, Session};
        let entry = if path.is_empty() {
            self.entry.as_str()
        } else {
            path
        };
        ensure!(
            project::asm(entry) || project::ember(entry),
            "Choose an Ember or assembly entry"
        );
        let files: project::Files = self
            .files
            .iter()
            .filter(|f| project::supported(&f.path))
            .map(|f| (f.path.clone(), f.code.clone()))
            .collect();
        let src = files.get(entry).context("Entry is outside the workspace")?;
        let mut faults = ember_compiler::Build::default();
        let program = if project::asm(entry) {
            ember_asm::assemble(src).map_err(anyhow::Error::msg)?
        } else {
            let base = &entry[..entry.rfind('/').map_or(0, |i| i + 1)];
            let workspace = project::workspace(&files)
                .map_err(|e| anyhow::anyhow!("{e}"))?
                .filter(|w| w.members.iter().any(|m| m == base.trim_end_matches('/')));
            let mut board = project::Files::new();
            if let Some(config) = files.get(&format!("{base}board.toml")) {
                board.insert("board.toml".into(), config.clone());
            }
            let project = ember_compiler::Project {
                workspace: workspace.as_ref(),
                manifest: files.get(&format!("{base}ember.toml")).map(String::as_str),
                library: matches!(entry.rsplit('/').next(), Some("lib.mbr" | "lib.ember")),
                io_base: crate::hardware::base(if board.is_empty() { &files } else { &board }),
                ..Default::default()
            };
            let read = |key: &str| {
                if let Some(path) = key.strip_prefix("workspace:/") {
                    let ws = workspace.as_ref()?;
                    if !ws
                        .members
                        .iter()
                        .any(|m| path.strip_prefix(m).is_some_and(|s| s.starts_with('/')))
                    {
                        return None;
                    }
                    return files.get(path).cloned();
                }
                let path = format!("{base}{}", key.strip_prefix('/')?);
                if path == entry {
                    return None;
                }
                files.get(&path).cloned()
            };
            job.check()?;
            let build = project.compile(src, read, None);
            ensure!(
                build.missing.is_none(),
                "Dependency unavailable in the shared workspace"
            );
            if !build.diagnostics.is_empty() {
                bail!(
                    "{}",
                    build
                        .diagnostics
                        .iter()
                        .take(8)
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n")
                );
            }
            faults.faults = build.faults;
            faults.dynamic_panics = build.dynamic_panics;
            let Some(program) = build.program else {
                ensure!(project.library && !run, "No executable program");
                return Ok(format!("Checked library {entry}"));
            };
            program
        };
        job.check()?;
        if !run {
            return Ok(format!("Built {entry} ({} words)", program.words.len()));
        }
        let cpu = Cpu::configured(program.memory_bytes, program.stack_bytes)
            .context("Invalid memory layout")?;
        let mut machine = Session {
            cpu,
            ..Default::default()
        };
        ensure!(
            !program.stack_enabled || machine.cpu.enable_stack(),
            "Could not enable stack"
        );
        ensure!(
            program.words.iter().all(|&word| machine.append(word)),
            "Program does not fit"
        );
        for i in 0..1_000_000 {
            if i % 512 == 0 {
                job.check()?
            }
            let code = machine.step();
            let cpu = &machine.cpu;
            ensure!(
                !cpu.parked,
                "Waiting for interrupts. The isolated CPU has no peripherals."
            );
            if code == 1 {
                continue;
            }
            if code == 12
                && let Some(reason) = faults.fault_reason(cpu)
            {
                bail!("Program fault at PC {}. {reason}", cpu.pc)
            }
            ensure!(matches!(code, 0 | 12), "CPU fault {code} at PC {}", cpu.pc);
            return Ok(format!(
                "Finished {entry} on isolated CPU. PC={} A={} B={} C={} D={} E={} F={} SP={}",
                cpu.pc, cpu.a, cpu.b, cpu.c, cpu.d, cpu.e, cpu.f, cpu.sp
            ));
        }
        bail!("Simulation stopped after one million CPU steps")
    }

    #[cfg(not(target_family = "wasm"))]
    fn scratch(&self, src: &str, lang: &str) -> Result<String> {
        ensure!(src.len() <= 50000, "Scratch program too large");
        if lang.to_ascii_lowercase().contains("asm") {
            let program = ember_asm::assemble(src).map_err(anyhow::Error::msg)?;
            return Ok(format!("Assembled {} words", program.words.len()));
        }
        let root = self.entry.rfind('/').map_or("", |n| &self.entry[..n + 1]);
        let read = |key: &str| {
            let name = format!("{root}{}", key.strip_prefix('/')?);
            self.files
                .iter()
                .find(|f| f.path == name && f.path != self.entry)
                .map(|f| f.code.clone())
        };
        let manifest = read("/ember.toml");
        let project = ember_compiler::Project {
            manifest: manifest.as_deref(),
            ..Default::default()
        };
        let b = project.compile(src, read, None);
        if b.missing.is_some() {
            return Ok("Dependency unavailable in scratch build".into());
        }
        if !b.diagnostics.is_empty() {
            return Ok(b
                .diagnostics
                .iter()
                .take(8)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"));
        }
        Ok(format!(
            "Compiled\n{}",
            clip(b.assembly.as_deref().unwrap_or_default(), 3000)
        ))
    }

    async fn tool(&mut self, name: &str, args: &Value, job: &Job) -> Result<String> {
        job.check()?;
        validate_tool(self.agent, name)?;
        let arg = |key: &str| args[key].as_str().context("Invalid arguments");
        match name {
            "check" => {
                let language = arg("language")?;
                let source = arg("source")?;
                #[cfg(not(target_family = "wasm"))]
                if let Some(action) = self.rtl_action(language, source) {
                    return self.check_rtl(action, source, job).await;
                }
                let project = matches!(language, "build" | "run");
                let source = if project {
                    workspace_path(source)
                } else {
                    source
                };
                #[cfg(target_family = "wasm")]
                return job
                    .io(json!({
                        "action":"check", "language":language, "source":source,
                        "files":self.files, "entry":self.entry,
                    }))
                    .await;
                #[cfg(not(target_family = "wasm"))]
                if project {
                    self.workspace_program(source, language == "run", job)
                } else {
                    self.scratch(source, language)
                }
            }
            "reference" => lookup(job, arg("query")?, 4500).await,
            "read"
                if {
                    let path = workspace_path(arg("path")?).trim_end_matches('/');
                    path.is_empty() || path == "." || !self.files.iter().any(|f| f.path == path)
                } =>
            {
                let path = workspace_path(arg("path")?).trim_end_matches('/');
                let prefix = if matches!(path, "." | "") {
                    String::new()
                } else {
                    format!("{path}/")
                };
                let start = arg("line")?.parse::<usize>().unwrap_or(1).max(1);
                let mut listing = String::new();
                for (i, f) in self
                    .files
                    .iter()
                    .filter(|f| f.path.starts_with(&prefix))
                    .enumerate()
                    .skip(start - 1)
                    .take(80)
                {
                    let row = format!("{} {}\n", i + 1, f.path);
                    if listing.len() + row.len() > 5000 {
                        break;
                    }
                    listing.push_str(&row);
                }
                if listing.is_empty() && start == 1 && !prefix.is_empty() {
                    return Ok("No matching code in the workspace".into());
                }
                Ok(listing)
            }
            "search" | "read" => {
                let mut output = String::new();
                let mut hits = 0;
                let needle = args["query"].as_str().unwrap_or("").to_lowercase();
                for f in &self.files {
                    job.check()?;
                    if name == "read" && f.path != workspace_path(arg("path")?) {
                        continue;
                    }
                    let start = args["line"]
                        .as_str()
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(f.line);
                    for (i, line) in f.code.lines().enumerate() {
                        let n = f.line + i;
                        if (name == "read" && n < start)
                            || (name == "search" && !line.to_lowercase().contains(&needle))
                        {
                            continue;
                        }
                        hits += 1;
                        output.push_str(&format!("{}:{n} {}\n", f.path, clip(line, 5000)));
                        if hits >= 80 || output.len() >= 5000 {
                            return Ok(clip(&output, 5000).into());
                        }
                    }
                }
                if output.is_empty() {
                    output = "No matching code in the workspace".into();
                }
                Ok(output)
            }
            "propose" => {
                let path = workspace_path(arg("path")?);
                let before = arg("before")?;
                let after = arg("after")?;
                let patch = if let Some(file) = self.files.iter().find(|f| f.path == path) {
                    Patch::propose(file, before, after)?
                } else {
                    let valid = crate::project::valid_document(path);
                    ensure!(before.is_empty() && valid, "Outside the workspace");
                    ensure!(
                        !after.is_empty() && after.len() <= 50_000,
                        "Provide up to 50 KB of content"
                    );
                    Patch {
                        path: path.into(),
                        create: true,
                        start: 0,
                        before: String::new(),
                        after: after.into(),
                        version: [0; 32],
                    }
                };
                // The editor owns the current buffers and conflict checks. Wait
                // for its acknowledgement before making writes visible to any
                // subsequent tool in this agent's workspace.
                let start = patch.start;
                let (tx, rx) = tokio::sync::oneshot::channel();
                job.emit(Reply::Write(patch, tx))?;
                rx.await.context("Editor closed")?.map_err(|_| {
                    anyhow::anyhow!("Editor rejected this write. The file may have changed.")
                })?;
                job.check()?;
                if let Some(file) = self.files.iter_mut().find(|f| f.path == path) {
                    let pos = start - file.start;
                    file.code.replace_range(pos..pos + before.len(), after);
                    file.version = Sha256::digest(&file.code).into();
                } else {
                    self.files.push(Attachment {
                        path: path.into(),
                        code: after.into(),
                        start: 0,
                        line: 1,
                        editable: true,
                        version: Sha256::digest(after).into(),
                    });
                    if self.entry.is_empty()
                        && (crate::project::asm(path) || crate::project::ember(path))
                    {
                        self.entry = path.to_owned();
                    }
                }
                Ok("Applied to the workspace.".into())
            }
            _ => bail!("Unsupported tool"),
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn validates_custom_connections_and_chooses_advertised_defaults() {
        for bad in [
            "http://relay.invalid",
            "https://person@relay.invalid",
            "https://relay.invalid?q=test",
            "https://relay.invalid/#token",
            "file:///tmp",
        ] {
            assert!(Relay::new(bad, String::new()).is_err());
        }
        // A user-selected endpoint never inherits or invalidates a Lab login.
        let private = Relay::new(LAB_RELAY, "private".into()).unwrap();
        assert!(!private.is_hosted() && private.lab_session().is_none());
        let lab = Relay::lab("test");
        assert_eq!(lab.base, LAB_RELAY);
        assert_eq!(lab.lab_session(), Some(("test", false)));
        let worker = lab.clone();
        worker.rejected.unwrap().store(true, Ordering::Release);
        assert_eq!(lab.lab_session(), Some(("test", true)));
        let relay = Relay::new("http://[::1]:1234/", String::new()).unwrap();
        assert_eq!(relay.base, "http://[::1]:1234/v1");
        assert_eq!(
            defaults(&["provider/Sol-6.2".into()]),
            ("provider/Sol-6.2".into(), "medium".into())
        );
    }

    fn example() -> Prompt {
        Prompt {
            model: "auto".into(),
            effort: String::new(),
            question: "Explain Uint".into(),
            history: vec![],
            agent: true,
            open_tabs: vec![],
            files: vec![],
            entry: String::new(),
            rtl: None,
            diagnostics: String::new(),
        }
    }

    fn file(path: &str, code: &str) -> Attachment {
        Attachment {
            path: path.into(),
            line: 1,
            code: code.into(),
            start: 0,
            editable: true,
            version: Sha256::digest(code).into(),
        }
    }

    #[test]
    fn asks_with_workspace_context_even_before_a_file_exists() {
        let mut prompt = example();
        prompt.agent = false;
        let last = prompt.user();
        let data: Value =
            serde_json::from_str(last.split_once("Shared context (data): ").unwrap().1).unwrap();
        assert_eq!(data["scope"], "Workspace");
        assert_eq!(data["files"], json!([]));
        assert_eq!(data["entry"], "");
        assert_eq!(data["diagnostics"], "");
    }

    #[test]
    fn both_modes_share_bounded_metadata_without_file_contents() {
        let mut files = vec![
            file("src/lib.mbr", &"字".repeat(6000)),
            file("src/main.mbr", "fn main() { value() }"),
        ];
        files.extend((0..125).map(|i| file(&format!("{i}.mbr"), &"😀".repeat(100))));
        for agent in [false, true] {
            let data = workspace_context(&files, "src/main.mbr", &"😀".repeat(1000), &[], agent);
            let rows = data["files"].as_array().unwrap();
            assert_eq!(rows.len(), 120);
            assert_eq!(data["entry"], "src/main.mbr");
            assert_eq!(data["omitted_files"], 7);
            assert_eq!(data["diagnostics"].as_str().unwrap().len(), 2400);
            assert_eq!(data["tools"], json!(tool_names(agent)));
            assert_eq!(rows[0]["path"], "src/lib.mbr");
            assert_eq!(rows[0]["bytes"], files[0].code.len());
            assert_eq!(rows[1]["editable"], agent);
            assert!(
                rows.iter()
                    .all(|f| f["elided"] == true && f.get("code").is_none())
            );
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn ask_rejects_direct_writes_and_execution_even_on_editable_files() {
        let mut p = example();
        p.agent = false;
        p.files.push(file("main.asm", "halt"));
        let (tx, _) = std::sync::mpsc::channel();
        let job = Job {
            tx,
            cancelled: Default::default(),
        };
        for (name, args) in [
            (
                "propose",
                json!({"path":"main.asm","before":"halt","after":"nop"}),
            ),
            (
                "propose",
                json!({"path":"new.asm","before":"","after":"halt"}),
            ),
            ("check", json!({"language":"run","source":"main.asm"})),
            ("check", json!({"language":"test","source":"tb/top.sv"})),
            ("check", json!({"language":"asm","source":"halt"})),
            ("unknown", json!({})),
        ] {
            let error = p.tool(name, &args, &job).await.unwrap_err();
            assert_eq!(error.to_string(), "Tool unavailable in this mode");
        }
        assert_eq!(p.files.len(), 1);
        assert_eq!(p.files[0].code, "halt");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn agent_checks_hdl_only_with_a_local_workspace_and_confirmation() {
        let mut p = example();
        p.entry = "main.mbr".into();
        p.files.push(file("main.mbr", "fn main() {}"));
        p.files.push(file("rtl/top.sv", "module top; endmodule"));
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Job {
            tx,
            cancelled: Default::default(),
        };
        let args = json!({"language":"build","source":"./rtl/top.sv"});
        let denied = p.tool("check", &args, &job).await.unwrap_err();
        assert!(denied.to_string().contains("Guests"));
        assert!(rx.try_recv().is_err());
        p.rtl = Some(Default::default());
        assert!(p.rtl_action("run", "").is_none());
        p.rtl.as_mut().unwrap().active = true;
        assert!(p.rtl_action("run", "").is_some());
        assert!(p.rtl_action("build", "main.mbr").is_none());
        assert!(p.rtl_action("test", "tb/test.sv#check").is_some());
        let editor = std::thread::spawn(move || {
            let Reply::ConfirmRtl(detail, answer) =
                rx.recv_timeout(Duration::from_secs(5)).unwrap()
            else {
                panic!("missing local confirmation")
            };
            assert!(detail.contains("Build and simulate top"));
            assert!(detail.contains("1 workspace file"));
            answer.send(false).unwrap();
        });
        let denied = p.tool("check", &args, &job).await.unwrap_err();
        assert!(denied.to_string().contains("declined"));
        editor.join().unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    #[ignore = "requires Verilator, GNU Make and a C++ compiler"]
    async fn agent_build_runs_confirmed_systemverilog() {
        let mut p = example();
        p.entry = "main.mbr".into();
        p.rtl = Some(Default::default());
        p.files.push(file("main.mbr", "fn main() {}"));
        p.files.push(file("rtl/const.svh", "`define FLAG 1'b1\n"));
        p.files.push(file(
            "rtl/top.sv",
            "`include \"const.svh\"\nmodule top(output logic flag); assign flag = `FLAG; endmodule",
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Job {
            tx,
            cancelled: Default::default(),
        };
        let editor = std::thread::spawn(move || {
            let Reply::ConfirmRtl(detail, ack) = rx.recv_timeout(Duration::from_secs(5)).unwrap()
            else {
                panic!("missing confirmation")
            };
            assert!(detail.contains("2 workspace files"));
            ack.send(true).unwrap();
        });
        let result = p
            .tool(
                "check",
                &json!({"language":"build","source":"rtl/top.sv"}),
                &job,
            )
            .await
            .unwrap();
        editor.join().unwrap();
        assert!(
            result.starts_with("Finished Verilator simulation of top"),
            "{result}"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn agent_lists_open_tabs_then_reads_only_from_attached_files() {
        let mut p = example();
        p.open_tabs = vec!["main.mbr".into(), "not-shared.mbr".into()];
        p.entry = "main.mbr".into();
        p.files.push(file("main.mbr", "fn main() { let x = 1 }"));
        p.files
            .extend((0..150).map(|i| file(&format!("src/{i}.mbr"), "// code")));
        let data = workspace_context(&p.files, &p.entry, "", &p.open_tabs, true);
        assert_eq!(data["open_tabs"], json!(["main.mbr"]));
        assert_eq!(data["omitted_files"], 31);
        assert!(!data.to_string().contains("let x"));
        let (tx, _rx) = std::sync::mpsc::channel();
        let job = Job {
            tx,
            cancelled: Default::default(),
        };
        let subdir = p
            .tool("read", &json!({"path":"./src/","line":"1"}), &job)
            .await
            .unwrap();
        assert!(subdir.contains("src/0.mbr") && !subdir.contains("main.mbr"));
        assert!(
            p.tool("read", &json!({"path":"","line":"121"}), &job)
                .await
                .unwrap()
                .contains("src/149.mbr")
        );
        assert!(
            p.tool("read", &json!({"path":"main.mbr","line":"1"}), &job)
                .await
                .unwrap()
                .contains("let x")
        );
        assert!(
            p.tool("check", &json!({"language":"build","source":""}), &job)
                .await
                .unwrap()
                .starts_with("Built ")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn only_acknowledged_edits_affect_later_reads_and_cpu_runs() {
        let mut p = example();
        let (tx, rx) = std::sync::mpsc::channel();
        let job = Job {
            tx,
            cancelled: Default::default(),
        };
        let editor = std::thread::spawn(move || {
            for i in 0..4 {
                let Reply::Write(patch, reply) = rx.recv_timeout(Duration::from_secs(5)).unwrap()
                else {
                    panic!("missing update")
                };
                assert_eq!(patch.create, i == 0);
                assert_eq!(patch.path, "sum.asm");
                if i == 1 {
                    assert!(patch.valid("mov a, 1\nhalt"))
                }
                if i >= 2 {
                    assert!(patch.valid("mov a, 2\nhalt"))
                }
                if i == 3 {
                    // Closing the editor drops its acknowledgement.
                    break;
                }
                reply
                    .send(if i == 2 {
                        Err("conflict".into())
                    } else {
                        Ok(())
                    })
                    .unwrap();
            }
        });
        assert!(
            p.tool(
                "propose",
                &json!({"path":"../outside.asm","before":"","after":"halt"}),
                &job
            )
            .await
            .is_err()
        );
        let write =
            |before: &str, after: &str| json!({"path":"sum.asm","before":before,"after":after});
        p.tool("propose", &write("", "mov a, 1\nhalt"), &job)
            .await
            .unwrap();
        p.tool("propose", &write("1", "2"), &job).await.unwrap();
        assert!(p.tool("propose", &write("2", "3"), &job).await.is_err());
        assert_eq!(
            p.tool("propose", &write("2", "4"), &job)
                .await
                .unwrap_err()
                .to_string(),
            "Editor closed"
        );
        editor.join().unwrap();
        let text = p
            .tool("search", &json!({"query":"mov"}), &job)
            .await
            .unwrap();
        assert_eq!(text.trim(), "sum.asm:1 mov a, 2");
        let run = json!({"language":"run","source":""});
        assert!(p.tool("check", &run, &job).await.unwrap().contains("A=2 "));
        job.cancelled.store(true, Ordering::Relaxed);
        assert!(p.tool("check", &run, &job).await.is_err());
    }

    #[test]
    fn tools_respect_selection_offsets_and_reject_stale_or_ambiguous_edits() {
        let source = "fn main() { let x = 41 }";
        let selection = Attachment {
            path: "main.mbr".into(),
            line: 1,
            code: "x = 41".into(),
            start: source.find('x').unwrap(),
            editable: true,
            version: Sha256::digest(source).into(),
        };
        let patch = Patch::propose(&selection, "41", "42").unwrap();
        assert_eq!(patch.start, source.find("41").unwrap());
        assert!(patch.valid(source));
        assert!(!patch.valid(&format!("{source} ")));
        assert!(patch.diff().contains("+42"));
        assert!(Patch::propose(&selection, " ", "").is_err());
        assert!(Patch::propose(&selection, "fn main()", "").is_err());
        let p = example();
        let mut locked = file("lib.mbr", source);
        locked.editable = false;
        assert!(Patch::propose(&locked, "41", "42").is_err());
        assert!(
            p.scratch("fn main() {}", "ember")
                .unwrap()
                .starts_with("Compiled")
        );
        assert_eq!(p.scratch("halt", "asm").unwrap(), "Assembled 1 words");
    }
}
#[cfg(all(test, not(target_family = "wasm")))]
#[path = "relay/response_tests.rs"]
mod response_tests;
