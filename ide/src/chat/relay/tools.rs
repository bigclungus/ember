//! Pi validates arguments and dispatches these five Ember tools. They operate
//! on the request snapshot. Native RTL tools require local confirmation.
use super::{Job, Prompt, Reply, clip, tool_names, workspace_path};
use pi_agent::{AgentTool, AgentToolRef, ToolContext, ToolExecutionMode, ToolResult};
use pi_core::AbortSignal;
use pi_tools::ToolError;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::Mutex;

struct EmberTool {
    name: &'static str,
    description: &'static str,
    args: &'static [&'static str],
    prompt: Arc<Mutex<Prompt>>,
    job: Job,
}

pub(super) fn registered(prompt: Prompt, job: Job) -> Vec<AgentToolRef> {
    const SCHEMAS: &[(&str, &str, &[&str])] = &[
        (
            "reference",
            "Search the Ember manual, libraries and examples.",
            &["query"],
        ),
        (
            "read",
            "Read a file from line, or list paths under a directory from line. An empty path lists the workspace.",
            &["path", "line"],
        ),
        ("search", "Find literal text in the workspace.", &["query"]),
        (
            "check",
            if cfg!(target_family = "wasm") {
                "For workspace builds or isolated CPU runs, use language 'build' or 'run' and source equal to the entry path (empty for current). For scratch checks use language 'ember' or 'asm' and literal source. No peripheral execution."
            } else {
                "Use language 'build' or 'run' with source equal to a workspace entry path (empty for current). Ember and ASM run on the isolated CPU. Verilog/SystemVerilog .v/.sv paths build and simulate with Verilator. Use 'lint' for RTL lint, 'test' for a self-checking testbench, e.g. source 'tb/tests.sv#bench'. RTL checks require local approval. For scratch checks use language 'ember' or 'asm' and literal source."
            },
            &["language", "source"],
        ),
        (
            "propose",
            "Write one exact, unique snippet replacement immediately. For a new or empty file use empty before and full contents in after.",
            &["path", "before", "after"],
        ),
    ];
    let names = tool_names(prompt.agent);
    let prompt = Arc::new(Mutex::new(prompt));
    SCHEMAS
        .iter()
        .filter(|(name, _, _)| names.contains(name))
        .map(|&(name, description, args)| {
            Arc::new(EmberTool {
                name,
                description,
                args,
                prompt: prompt.clone(),
                job: job.clone(),
            }) as AgentToolRef
        })
        .collect()
}

fn bounded(text: &str) -> &str {
    if text.is_empty() {
        "No results"
    } else {
        clip(text, 5000)
    }
}

impl EmberTool {
    fn label(&self, args: &Value, prompt: &Prompt) -> String {
        #[cfg(not(target_family = "wasm"))]
        if self.name == "check"
            && let Some(action) = prompt.rtl_action(
                args["language"].as_str().unwrap_or_default(),
                args["source"].as_str().unwrap_or_default(),
            )
        {
            return match action {
                ember_latch::check::Action::Lint => "Lint RTL with Verilator".into(),
                ember_latch::check::Action::Simulate => "Simulate RTL with Verilator".into(),
                ember_latch::check::Action::Test => "Run RTL testbench".into(),
            };
        }
        // Display only a name from the attached workspace, never arbitrary
        // model arguments, proposed snippets or the contents of a file.
        let filename = || {
            prompt
                .files
                .iter()
                .find(|f| Some(f.path.as_str()) == args["path"].as_str().map(workspace_path))
                .and_then(|f| f.path.rsplit('/').next())
                .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .map_or("file", |name| clip(name, 80))
        };
        match self.name {
            "read" if args["path"] == "" => "List workspace files".into(),
            "read" => format!("Read {}", filename()),
            "propose" => format!("Write {}", filename()),
            "check" if args["language"] == "build" => "Build workspace".into(),
            "check" if args["language"] == "run" => "Run on isolated CPU".into(),
            "check" => "Check program".into(),
            "reference" => "Search Ember reference".into(),
            _ => "Search workspace".into(),
        }
    }

    fn outcome(&self, result: &anyhow::Result<String>) -> Reply {
        let Ok(text) = result else {
            return Reply::ToolEnd("Failed".into(), false);
        };
        let (label, ok) = match self.name {
            "read" | "search" if text == "No matching code in the workspace" => {
                ("No matches".into(), true)
            }
            "read" | "search" => {
                let n = text.lines().count();
                (
                    format!("{n} {}", if n == 1 { "line" } else { "lines" }),
                    true,
                )
            }
            "check" if text.starts_with("Finished Verilator simulation") => {
                ("Simulated".into(), true)
            }
            "check" if text.starts_with("Linted ") => ("Linted".into(), true),
            "check"
                if [
                    "Compiled\n",
                    "Compiled. EmberASM excerpt",
                    "Isolated CPU (no peripherals) · Program halted",
                    "Isolated CPU (no peripherals) · Program finished",
                    "Assembled ",
                    "Checked library ",
                    "Built ",
                    "Finished ",
                    "Passed ",
                ]
                .iter()
                .any(|s| text.starts_with(*s)) =>
            {
                ("Passed".into(), true)
            }
            "check" => ("Check failed".into(), false),
            "propose" => ("Applied".into(), true),
            _ if text.is_empty() => ("No matches".into(), true),
            _ => ("Found references".into(), true),
        };
        Reply::ToolEnd(label, ok)
    }
}

#[async_trait::async_trait]
impl AgentTool for EmberTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> String {
        self.description.into()
    }

    fn parameters(&self) -> Value {
        let mut properties = json!({});
        for &key in self.args {
            properties[key] = json!({"type":"string"});
        }
        json!({
            "type": "object", "properties": properties,
            "required": self.args, "additionalProperties": false,
        })
    }

    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        // A write must be acknowledged before the next tool takes its snapshot.
        Some(ToolExecutionMode::Sequential)
    }

    async fn execute(
        &self,
        args: Value,
        _: &ToolContext,
        abort: Option<AbortSignal>,
    ) -> Result<ToolResult, ToolError> {
        let cancelled =
            || self.job.check().is_err() || abort.as_ref().is_some_and(AbortSignal::is_aborted);
        if cancelled() {
            return Err(ToolError::Aborted);
        }
        let mut prompt = self.prompt.lock().await;
        self.job
            .emit(Reply::ToolStart(self.label(&args, &prompt)))
            .map_err(|_| ToolError::Aborted)?;
        let result = prompt.tool(self.name, &args, &self.job).await;
        if cancelled() {
            return Err(ToolError::Aborted);
        }
        self.job
            .emit(self.outcome(&result))
            .map_err(|_| ToolError::Aborted)?;
        match result {
            Ok(output) => Ok(ToolResult::text(bounded(&output))),
            Err(error) => Err(ToolError::failed(bounded(&error.to_string()))),
        }
    }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };

    #[tokio::test(flavor = "current_thread")]
    async fn only_workspace_tools_run_and_cancellation_prevents_dispatch() {
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let job = Job {
            tx,
            cancelled: cancelled.clone(),
        };
        let prompt = Prompt {
            model: "auto".into(),
            effort: String::new(),
            question: "Inspect".into(),
            history: vec![],
            agent: true,
            open_tabs: vec![],
            files: vec![],
            entry: String::new(),
            rtl: None,
            diagnostics: String::new(),
        };
        let tools = registered(prompt, job);
        assert_eq!(
            tools.iter().map(|tool| tool.name()).collect::<Vec<_>>(),
            ["reference", "read", "search", "check", "propose"]
        );
        let ctx = ToolContext::new(pi_agent::default_execution_env());
        let read = &tools[1];
        let args = json!({"path":"Cargo.toml","line":"1"});
        let output = read.execute(args.clone(), &ctx, None).await.unwrap();
        assert!(output.text_output().contains("No matching code"));
        assert!(matches!(rx.try_recv(), Ok(Reply::ToolStart(s)) if s == "Read file"));
        assert!(matches!(rx.try_recv(), Ok(Reply::ToolEnd(s, true)) if s == "No matches"));
        let patch = json!({"path":"Cargo.toml","before":"one","after":"two"});
        let error = tools[4].execute(patch, &ctx, None).await.unwrap_err();
        assert_eq!(error.message(), "Outside the workspace");
        assert!(matches!(rx.try_recv(), Ok(Reply::ToolStart(_))));
        assert!(matches!(rx.try_recv(), Ok(Reply::ToolEnd(_, false))));
        let (handle, signal) = pi_core::AbortHandle::new();
        handle.abort();
        assert_eq!(
            read.execute(args.clone(), &ctx, Some(signal)).await,
            Err(ToolError::Aborted)
        );
        cancelled.store(true, Ordering::Relaxed);
        assert_eq!(
            read.execute(args, &ctx, None).await,
            Err(ToolError::Aborted)
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn tool_results_are_nonempty_and_bounded_on_character_boundaries() {
        assert!(!bounded("").is_empty());
        assert_eq!(bounded(&"文".repeat(3000)).len(), 4998);
    }
}
