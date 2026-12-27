//! Pi validates arguments and dispatches these five Ember tools. They operate
//! on the request snapshot and never use the execution environment.
use super::{Job, Prompt, Reply, clip};
use pi_agent::{AgentTool, AgentToolRef, ToolContext, ToolExecutionMode, ToolResult};
use pi_core::AbortSignal;
use pi_tools::ToolError;
use serde_json::{Value, json};
use std::sync::Arc;

struct EmberTool {
    name: &'static str,
    description: &'static str,
    args: &'static [&'static str],
    prompt: Arc<Prompt>,
    job: Job,
}

pub(super) fn registered(prompt: Arc<Prompt>, job: Job) -> Vec<AgentToolRef> {
    let tool = |name: &'static str,
                description: &'static str,
                args: &'static [&'static str]|
     -> AgentToolRef {
        Arc::new(EmberTool {
            name,
            description,
            args,
            prompt: prompt.clone(),
            job: job.clone(),
        })
    };
    vec![
        tool(
            "reference",
            "Search the Ember manual, libraries and examples.",
            &["query"],
        ),
        tool(
            "read",
            "Read numbered lines of an attached file, starting at line.",
            &["path", "line"],
        ),
        tool("search", "Find literal text in the workspace.", &["query"]),
        tool(
            "check",
            "Check an entire Ember or assembly program in isolation. No execution.",
            &["language", "source"],
        ),
        tool(
            "propose",
            "Offer a single exact, unique snippet replacement for user review.",
            &["path", "before", "after"],
        ),
    ]
}

fn bounded(text: &str) -> &str {
    if text.is_empty() {
        "No results"
    } else {
        clip(text, 5000)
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
        // Preserve the order of proposals in the review queue.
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
        self.job
            .emit(Reply::Progress(format!("Agent · {}", self.name)))
            .map_err(|_| ToolError::Aborted)?;
        let result = self.prompt.tool(self.name, &args, &self.job);
        if cancelled() {
            return Err(ToolError::Aborted);
        }
        match result {
            Ok(output) => Ok(ToolResult::text(bounded(&output))),
            Err(error) => Err(ToolError::failed(bounded(&error.to_string()))),
        }
    }
}

#[cfg(test)]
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
        let prompt = Arc::new(Prompt {
            model: "auto".into(),
            effort: String::new(),
            question: "Inspect".into(),
            history: vec![],
            agent: true,
            files: vec![],
            entry: String::new(),
            diagnostics: String::new(),
        });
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
        assert!(matches!(rx.try_recv(), Ok(Reply::Progress(_))));
        let patch = json!({"path":"Cargo.toml","before":"one","after":"two"});
        let error = tools[4].execute(patch, &ctx, None).await.unwrap_err();
        assert_eq!(error.message(), "Outside the workspace");
        assert!(matches!(rx.try_recv(), Ok(Reply::Progress(_))));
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
