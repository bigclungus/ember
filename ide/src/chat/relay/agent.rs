//! Pi drives the loop and encodes Responses transcripts, including paired
//! function IDs and encrypted reasoning. Only HTTP and scheduling depend on
//! the host. Both clients share request construction, validation and tools.
use super::*;
use pi_agent::{AgentContext, AgentLoopConfig, AgentMessage, ToolExecutionMode};
use pi_core::{
    AiError, Api, AssistantContent, AssistantMessage, AssistantMessageEvent as Event,
    AssistantMessageEventStream as Events, CacheRetention, Context as PiContext, DoneReason,
    ErrorReason, Model, StopReason, StreamOptions, UserMessage,
};
use pi_provider_openai::{
    openai_responses::build_body_for, openai_responses_shared::ResponsesStreamProcessor,
};
use std::collections::{BTreeMap, HashSet};
#[cfg(not(target_family = "wasm"))]
use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

// Provider item IDs belong to the original reasoning chain. The call_id,
// arguments and results belong to Ember and must stay paired even if the
// next provider can't accept that chain. Never replay a tool to rebuild it.
fn without_provider_state(input: &mut Vec<Value>) -> bool {
    let mut changed = false;
    input.retain_mut(|item| {
        if item["type"] == "reasoning" {
            changed = true;
            return false;
        }
        if let Some(fields) = item.as_object_mut() {
            changed |= fields.remove("id").is_some();
        }
        true
    });
    changed
}

fn valid_id(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        (1..=256).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    })
}

// The relay bounds each request, not the number of times an agent can
// call tools. Evict complete exchanges only, never half of a call batch.
fn fit_request(body: &mut Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(body)?.len();
    let input = body["input"]
        .as_array_mut()
        .context("Missing relay input")?;
    while input.len() > 80 || bytes > 140_000 {
        let mut users = input
            .iter()
            .enumerate()
            .filter_map(|(i, item)| (item["role"] == "user").then_some(i));
        let first = users.next().context("Missing user request")?;
        let range = if let Some(next) = users.next() {
            first..next
        } else {
            // Pi appends the model's reasoning, text and calls followed by
            // all their results. Retain the user's task and newest exchange.
            let start = first + 1;
            let end = input[start..]
                .windows(2)
                .position(|pair| {
                    pair[0]["type"] == "function_call_output"
                        && pair[1]["type"] != "function_call_output"
                })
                .context("Current tool exchange is too large for the relay. Try smaller edits.")?;
            start..start + end + 1
        };
        for item in input.drain(range) {
            // Each removed item also frees a comma in the nonempty list.
            bytes -= serde_json::to_vec(&item)?.len() + 1;
        }
    }
    Ok(())
}

fn payload(model: &Model, context: PiContext, effort: &str, compact: bool) -> Result<Value> {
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
        let mut reasoning = json!({"effort":effort});
        if effort != "none" {
            reasoning["summary"] = json!("auto");
        }
        fields.insert("reasoning".into(), reasoning);
    }
    fields.insert("include".into(), json!(["reasoning.encrypted_content"]));
    let input = fields
        .get_mut("input")
        .and_then(Value::as_array_mut)
        .context("Missing relay input")?;
    // An unencrypted reasoning item isn't a self-contained input. Sending
    // its associated fc_* IDs alone can also trigger pairing validation.
    if compact
        || input.iter().any(|item| {
            (item["type"] == "reasoning"
                && (!valid_id(&item["id"])
                    || item["encrypted_content"].as_str().is_none_or(str::is_empty)))
                || (!item["id"].is_null() && !valid_id(&item["id"]))
        })
    {
        without_provider_state(input);
    }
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
    fit_request(&mut body)?;
    Ok(body)
}

// Only the provider's public summary is displayable. Never surface
// reasoning content, encrypted replay data or raw provider events.
#[derive(Default)]
struct Summaries {
    seen: HashSet<(u64, u64)>,
}
impl Summaries {
    fn part(&mut self, index: u64, part: u64, text: &Value, delta: bool, job: &Job) -> Result<()> {
        if let Some(text) = text.as_str().filter(|s| !s.is_empty()) {
            let fresh = self.seen.insert((index, part));
            if fresh || delta {
                if fresh && self.seen.len() > 1 {
                    job.emit(Reply::Summary("\n\n".into()))?;
                }
                job.emit(Reply::Summary(text.into()))?;
            }
        }
        Ok(())
    }

    fn item(&mut self, index: u64, item: &Value, job: &Job) -> Result<()> {
        if item["type"] == "reasoning"
            && let Some(parts) = item["summary"].as_array()
        {
            for (part, value) in parts.iter().enumerate() {
                if value["type"] == "summary_text" {
                    self.part(index, part as u64, &value["text"], false, job)?;
                }
            }
        }
        Ok(())
    }
}

// Stream text directly to the UI. Only completed output items can drive Pi's
// tools. Some gateways omit the final output array, others send only that array.
async fn read_response(
    #[cfg(not(target_family = "wasm"))] mut body: ureq::Body,
    #[cfg(target_family = "wasm")] body: String,
    job: &Job,
) -> Result<(Value, bool)> {
    const MAX_BYTES: usize = 2_000_000;
    #[cfg(not(target_family = "wasm"))]
    let streaming = body.mime_type() == Some("text/event-stream");
    #[cfg(target_family = "wasm")]
    let streaming = body == "sse";
    let mut sent = false;
    let mut summaries = Summaries::default();
    let mut completed = BTreeMap::new();
    let mut response = if streaming {
        #[cfg(not(target_family = "wasm"))]
        let mut lines = BufReader::new(body.with_config().limit(MAX_BYTES as u64).reader()).lines();
        let mut terminal = None;
        loop {
            job.check()?;
            #[cfg(not(target_family = "wasm"))]
            let Some(line) = lines
                .next()
                .transpose()
                .context("Interrupted relay stream")?
            else {
                break;
            };
            #[cfg(target_family = "wasm")]
            let line = {
                // Browser transport skips blank lines and reports EOF as "".
                let line = job.io(json!({"action":"line"})).await?;
                if line.is_empty() {
                    break;
                }
                line
            };
            job.check()?;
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
                Some(
                    "response.reasoning_summary_text.delta"
                    | "response.reasoning_summary_text.done",
                ) => {
                    let delta = event["type"] == "response.reasoning_summary_text.delta";
                    summaries.part(
                        event["output_index"].as_u64().unwrap_or(0),
                        event["summary_index"].as_u64().unwrap_or(0),
                        &event[if delta { "delta" } else { "text" }],
                        delta,
                        job,
                    )?;
                }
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
                    summaries.item(index, &event["item"], job)?;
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
        #[cfg(not(target_family = "wasm"))]
        let bytes = body
            .with_config()
            .limit(MAX_BYTES as u64)
            .read_to_vec()
            .context("Interrupted relay response")?;
        #[cfg(target_family = "wasm")]
        let bytes = body.into_bytes();
        ensure!(bytes.len() <= MAX_BYTES, "Relay response too large");
        serde_json::from_slice::<Value>(&bytes).context("Malformed relay response")?
    };
    job.check()?;
    ensure!(
        response["status"] == "completed" && response["error"].is_null(),
        "Incomplete relay response"
    );
    if response["output"].as_array().is_none_or(Vec::is_empty) {
        response["output"] = Value::Array(completed.into_values().collect());
    } else if let Some(items) = response["output"].as_array_mut() {
        for (i, item) in items.iter_mut().enumerate() {
            // Some streams put the opaque token only in output_item.done.
            // The terminal array controls which items exist and their order.
            if item["type"] == "reasoning"
                && valid_id(&item["id"])
                && item["encrypted_content"].as_str().is_none_or(str::is_empty)
                && let Some(done) = completed.values_mut().find(|v| {
                    v["type"] == "reasoning"
                        && v["id"] == item["id"]
                        && v["encrypted_content"].is_string()
                })
            {
                item["encrypted_content"] = done["encrypted_content"].take();
            }
            summaries.item(i as u64, item, job)?;
        }
    }
    Ok((response, sent))
}

fn to_events(
    mut response: Value,
    sent: bool,
    model: Model,
    agent: bool,
    job: Job,
) -> Result<Events> {
    let items = response["output"]
        .as_array_mut()
        .filter(|a| !a.is_empty() && a.len() <= 32)
        .context("Empty or oversized relay response")?;
    let mut ids = HashSet::new();
    for item in items.iter_mut() {
        ensure!(
            item["status"].is_null() || item["status"] == "completed",
            "Unfinished relay output"
        );
        match item["type"].as_str() {
            Some("message") => {}
            Some("reasoning") => {
                // Pi retains this entire item as a signature. Only portable
                // input fields should survive, never raw provider content.
                let summary: Vec<_> = item["summary"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| p["type"] == "summary_text" && p["text"].is_string())
                    .take(80)
                    .map(|p| json!({"type":"summary_text","text":p["text"]}))
                    .collect();
                *item = json!({"type":"reasoning", "id":item["id"].take(),
                    "encrypted_content":item["encrypted_content"].take(), "summary":summary});
            }
            Some("function_call") => {
                validate_tool(agent, item["name"].as_str().context("Missing tool name")?)?;
                // Ember only registers flat functions, never namespaced tools.
                item.as_object_mut().unwrap().remove("namespace");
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
    let produce = async move {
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
    };
    #[cfg(not(target_family = "wasm"))]
    tokio::spawn(produce);
    #[cfg(target_family = "wasm")]
    wasm_bindgen_futures::spawn_local(produce);
    Ok(stream)
}

impl Relay {
    async fn step(
        &self,
        agent: bool,
        effort: &str,
        model: Model,
        context: PiContext,
        job: &Job,
        compact: &AtomicBool,
    ) -> Result<Events> {
        job.check()?;
        job.emit(Reply::Turn)?;
        job.emit(Reply::Progress("Waiting for response…".into()))?;
        let mut data = payload(&model, context, effort, compact.load(Ordering::Relaxed))?;
        // Only retry an HTTP rejection before a response stream starts. The
        // Pi loop and its workspace snapshot remain untouched. Once stripped,
        // there is no provider state to remove a second time.
        let body = loop {
            job.check()?;
            #[cfg(not(target_family = "wasm"))]
            let result = self.request("responses", Some(&data), 180);
            #[cfg(target_family = "wasm")]
            let result = job.io(json!({"action":"responses","body":data})).await;
            match result {
                Ok(body) => break body,
                Err(error) if error.is::<RejectedInput>() => {
                    let input = data["input"]
                        .as_array_mut()
                        .context("Missing relay input")?;
                    if !input
                        .iter()
                        .any(|item| item["type"] == "function_call_output")
                    {
                        return Err(error);
                    }
                    ensure!(
                        without_provider_state(input),
                        "RelayPool rejected the tool history (HTTP 400). Start a new chat or try a different model."
                    );
                    compact.store(true, Ordering::Relaxed);
                    job.emit(Reply::Progress("Retrying with saved tool results…".into()))?;
                }
                Err(error) => return Err(error),
            }
        };
        let (response, sent) = read_response(body, job).await?;
        to_events(response, sent, model, agent, job.clone())
    }
}

impl Prompt {
    // Native transport is synchronous and bounded, on a dedicated worker.
    #[cfg(not(target_family = "wasm"))]
    pub(in crate::chat) fn ask(self, relay: Relay, job: &Job) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?
            .block_on(self.ask_async(relay, job))
    }

    pub(in crate::chat) async fn ask_async(self, relay: Relay, job: &Job) -> Result<()> {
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
        let prompt = self;
        let mut context = AgentContext {
            system_prompt: system(prompt.agent),
            ..AgentContext::default()
        };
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
        let question = prompt.question.clone();
        let effort = prompt.effort.clone();
        let agent = prompt.agent;
        context.tools = tools::registered(prompt, job.clone());
        let stream: pi_core::StreamFn = {
            let relay = Arc::new(relay);
            // Keep compatibility mode local to this question, including its
            // later tool calls. The next question starts with full fidelity.
            let compact = Arc::new(AtomicBool::new(false));
            let job = job.clone();
            Arc::new(move |model, context, _| {
                let relay = relay.clone();
                let compact = compact.clone();
                let job = job.clone();
                let effort = effort.clone();
                Box::pin(async move {
                    relay
                        .step(agent, &effort, model, context, &job, &compact)
                        .await
                        .map_err(|e| AiError::other(e.to_string()))
                })
            })
        };
        #[cfg(not(target_family = "wasm"))]
        let signal = None;
        #[cfg(target_family = "wasm")]
        let signal = Some(job.signal.clone());
        let transcript = pi_agent::run_agent_loop(
            vec![input],
            context,
            config,
            Arc::new(|_| Box::pin(std::future::ready(()))),
            signal,
            stream,
        )
        .await?;
        job.check()?;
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
        job.emit(Reply::Answer(question, final_message.text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_limit_keeps_current_request_and_newest_receipts() {
        let mut input = json!({"input":[
            {"role":"user","content":"old question"},
            {"role":"assistant","content":"old answer"},
            {"role":"user","content":"current question"},
            {"type":"function_call","call_id":"first"},
            {"type":"function_call_output","call_id":"first","output":"x".repeat(140_000)},
            {"type":"reasoning","id":"keep"},
            {"type":"function_call","call_id":"keep"},
            {"type":"function_call_output","call_id":"keep","output":"done"}
        ]});
        fit_request(&mut input).unwrap();
        assert_eq!(input["input"].as_array().unwrap().len(), 4);
        assert_eq!(input["input"][0]["content"], "current question");
        assert_eq!(input["input"][1]["id"], "keep");
        input["input"][3]["output"] = json!("z".repeat(140_000));
        assert!(fit_request(&mut input).is_err());
    }
}
