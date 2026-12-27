//! Pi drives the loop and encodes Responses transcripts, including paired
//! function IDs and encrypted reasoning. Ember owns HTTP so credentials,
//! cancellation, redirects and size limits work the same as model discovery.
use super::*;
use pi_agent::{AgentContext, AgentLoopConfig, AgentMessage, ToolExecutionMode};
use pi_core::{
    AiError, Api, AssistantContent, AssistantMessage, AssistantMessageEvent as Event,
    AssistantMessageEventStream as Events, CacheRetention, Context as PiContext, DoneReason,
    ErrorReason, Message, Model, StopReason, StreamOptions, UserMessage,
};
use pi_provider_openai::{
    openai_responses::build_body_for, openai_responses_shared::ResponsesStreamProcessor,
};
use std::collections::{BTreeMap, HashSet};

const MAX_STEPS: usize = 6;

fn payload(model: &Model, mut context: PiContext, effort: &str, tools: bool) -> Result<Value> {
    if !tools {
        context.tools = None;
    }
    let options = StreamOptions {
        max_tokens: Some(4096),
        cache_retention: Some(CacheRetention::None),
        ..Default::default()
    };
    let mut body = build_body_for(model, &context, &options)
        .map_err(|_| anyhow::anyhow!("Could not encode relay input"))?;
    // Use the exact UI choice. Pi's default mapping can turn Auto into None.
    let fields = body.as_object_mut().context("Invalid relay input")?;
    fields.remove("prompt_cache_options");
    fields.remove("reasoning");
    if !effort.is_empty() {
        fields.insert("reasoning".into(), json!({"effort":effort}));
    }
    fields.insert("include".into(), json!(["reasoning.encrypted_content"]));
    let input = fields
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .context("Missing relay input")?;
    // Retain a receipt for each tool call even if a batch exhausts the budget.
    let mut left = 6500;
    for item in input.iter_mut() {
        if item["type"] == "function_call_output" {
            let text = item["output"].as_str().context("Invalid tool receipt")?;
            let result = clip(text, left.min(5000));
            left -= result.len();
            item["output"] = json!(if result.is_empty() {
                "Tool output limit"
            } else {
                result
            });
        } else {
            left = 6500;
        }
    }
    ensure!(
        input.len() <= 80 && serde_json::to_vec(&body)?.len() <= 140_000,
        "Relay request too large. Start a new chat or shorten your prompt."
    );
    Ok(body)
}

// Stream text directly to the UI. Only completed output items can drive Pi's
// tools. Some gateways omit the final output array, others send only that array.
fn read_response(mut body: ureq::Body, job: &Job) -> Result<(Value, bool)> {
    let mut sent = false;
    let mut completed = BTreeMap::new();
    let mut response = if body.mime_type() == Some("text/event-stream") {
        let reader = BufReader::new(body.with_config().limit(2_000_000).reader());
        let mut terminal = None;
        for line in reader.lines() {
            job.check()?;
            let line = line.context("Interrupted relay stream")?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                break;
            }
            if data.is_empty() {
                continue;
            }
            let mut event: Value = serde_json::from_str(data).context("Malformed relay event")?;
            match event["type"].as_str() {
                Some("response.output_text.delta" | "response.refusal.delta") => {
                    if let Some(text) = event["delta"].as_str().filter(|s| !s.is_empty()) {
                        sent = true;
                        job.emit(Reply::Text(text.into()))?;
                    }
                }
                Some("response.output_item.done") => {
                    let index = event["output_index"]
                        .as_u64()
                        .filter(|&n| n < 32)
                        .context("Invalid output index")?;
                    ensure!(
                        completed.insert(index, event["item"].take()).is_none(),
                        "Repeated relay output"
                    );
                }
                Some("response.completed") => {
                    terminal = Some(event["response"].take());
                    break;
                }
                Some("response.incomplete") => bail!("Output truncated. Try a smaller request."),
                Some("error" | "response.failed" | "response.cancelled") => {
                    bail!("Relay generation failed")
                }
                _ => {}
            }
        }
        terminal.context("Relay stream ended prematurely")?
    } else {
        body.with_config()
            .limit(2_000_000)
            .read_json::<Value>()
            .context("Malformed relay response")?
    };
    job.check()?;
    ensure!(
        response["status"] == "completed" && response["error"].is_null(),
        "Incomplete relay response"
    );
    if response["output"].as_array().is_none_or(Vec::is_empty) {
        response["output"] = Value::Array(completed.into_values().collect());
    }
    Ok((response, sent))
}

fn to_events(
    mut response: Value,
    sent: bool,
    model: Model,
    allow_tools: bool,
    job: Job,
) -> Result<Events> {
    let items = response["output"]
        .as_array_mut()
        .filter(|a| !a.is_empty() && a.len() <= 32)
        .context("Empty or oversized relay response")?;
    let mut ids = HashSet::new();
    for item in items.iter() {
        ensure!(
            item["status"].is_null() || item["status"] == "completed",
            "Unfinished relay output"
        );
        match item["type"].as_str() {
            Some("message" | "reasoning") => {}
            Some("function_call") => {
                ensure!(allow_tools && ids.len() < 8, "Agent tool limit reached");
                let id = item["call_id"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains('|'))
                    .context("Invalid tool ID")?;
                ensure!(ids.insert(id), "Duplicate tool ID");
                let raw = item["arguments"]
                    .as_str()
                    .context("Missing tool arguments")?;
                ensure!(
                    serde_json::from_str::<serde_json::Map<String, Value>>(raw).is_ok(),
                    "Invalid tool arguments"
                );
            }
            _ => bail!("Unsupported relay output"),
        }
    }
    let (sink, stream) = Events::channel(4);
    tokio::spawn(async move {
        let mut output = AssistantMessage::pending(model.api.as_str(), &model.provider, &model.id);
        let mut processor = ResponsesStreamProcessor::new(Default::default());
        let result: Result<DoneReason> = async {
            sink.send(Event::Start {
                partial: output.clone(),
            })
            .await;
            let items = response["output"].take();
            for (index, item) in items.as_array().unwrap().iter().enumerate() {
                job.check()?;
                let event =
                    json!({"type":"response.output_item.done","output_index":index,"item":item});
                processor
                    .handle_event(&event, &mut output, &model, &sink)
                    .await
                    .map_err(|_| anyhow::anyhow!("Invalid relay output"))?;
            }
            let end = json!({"type":"response.completed","response":response});
            processor
                .handle_event(&end, &mut output, &model, &sink)
                .await
                .map_err(|_| anyhow::anyhow!("Invalid relay output"))?;
            let text = output.text();
            if !sent && !text.is_empty() {
                job.emit(Reply::Text(text.clone()))?;
            }
            match output.stop_reason {
                StopReason::ToolUse => Ok(DoneReason::ToolUse),
                StopReason::Stop if !text.is_empty() => Ok(DoneReason::Stop),
                _ => bail!("Empty relay response"),
            }
        }
        .await;
        let terminal = match result {
            Ok(reason) => Event::Done {
                reason,
                message: output,
            },
            Err(e) => {
                output.stop_reason = StopReason::Error;
                output.error_message = Some(e.to_string());
                Event::Error {
                    reason: ErrorReason::Error,
                    error: output,
                }
            }
        };
        sink.send(terminal).await;
    });
    Ok(stream)
}

impl Prompt {
    fn step(&self, relay: &Relay, model: Model, context: PiContext, job: &Job) -> Result<Events> {
        job.check()?;
        let turn = context
            .messages
            .iter()
            .filter(|msg| matches!(msg,Message::Assistant(m) if m.tool_calls().next().is_some()))
            .count()
            + 1;
        ensure!(turn <= MAX_STEPS, "Agent step limit reached");
        job.emit(Reply::Progress(if self.agent {
            format!("Agent · step {turn} of {MAX_STEPS}")
        } else {
            "Waiting for response…".into()
        }))?;
        let tools = self.agent && turn < MAX_STEPS;
        let data = payload(&model, context, &self.effort, tools)?;
        let body = relay.request("responses", Some(data), 180)?;
        let (response, sent) = read_response(body, job)?;
        to_events(response, sent, model, tools, job.clone())
    }
    pub(in crate::chat) fn ask(self, relay: Relay, job: &Job) -> Result<()> {
        job.check()?;
        // Pi pairs call_id and fc_* IDs only for its OpenAI provider.
        let mut model = Model::new(
            self.model.clone(),
            Api::OpenAiResponses,
            "openai",
            relay.base.clone(),
        );
        model.reasoning = true;
        model.max_tokens = 4096;
        let mut config = AgentLoopConfig::new(model);
        config.tool_execution = ToolExecutionMode::Sequential;
        let prompt = Arc::new(self);
        let mut context = AgentContext {
            system_prompt: prompt.system(),
            ..AgentContext::default()
        };
        if prompt.agent {
            context.tools = tools::registered(prompt.clone(), job.clone());
        }
        for (question, answer) in &prompt.history {
            context
                .messages
                .push(AgentMessage::User(UserMessage::text(question)));
            let mut assistant = AssistantMessage::pending(
                config.model.api.as_str(),
                &config.model.provider,
                &prompt.model,
            );
            assistant.stop_reason = StopReason::Stop;
            assistant.content.push(AssistantContent::text(answer));
            context.messages.push(AgentMessage::Assistant(assistant));
        }
        let input = AgentMessage::User(UserMessage::text(prompt.user()));
        let stream: pi_core::StreamFn = {
            let prompt = prompt.clone();
            let job = job.clone();
            Arc::new(move |model, context, _| {
                // Synchronous, bounded transport runs on Ember's dedicated worker,
                // so neither a UI thread nor a shared Tokio executor is blocked.
                let result = prompt
                    .step(&relay, model, context, &job)
                    .map_err(|e| AiError::other(e.to_string()));
                Box::pin(std::future::ready(result))
            })
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        let transcript = runtime.block_on(pi_agent::run_agent_loop(
            vec![input],
            context,
            config,
            Arc::new(|_| Box::pin(std::future::ready(()))),
            None,
            stream,
        ))?;
        let Some(AgentMessage::Assistant(final_message)) = transcript.last() else {
            bail!("No final answer")
        };
        ensure!(
            final_message.stop_reason == StopReason::Stop,
            "{}",
            final_message
                .error_message
                .as_deref()
                .unwrap_or("Incomplete relay response")
        );
        job.emit(Reply::Answer(prompt.question.clone(), final_message.text()))
    }
}
