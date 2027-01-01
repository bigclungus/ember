//! Exercise the real HTTP transport, Pi agent loop and in-memory tools together.
use super::{Attachment, Job, Prompt, Relay, Reply};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::Duration,
};

fn prompt(agent: bool) -> Prompt {
    let code = "fn main() {}";
    Prompt {
        model: "sol-6.2".into(),
        effort: "high".into(),
        question: "Check this".into(),
        agent,
        open_tabs: vec!["main.mbr".into()],
        history: vec![],
        entry: "main.mbr".into(),
        rtl: None,
        diagnostics: "build failed".into(),
        files: vec![Attachment {
            path: "main.mbr".into(),
            code: code.into(),
            line: 1,
            start: 0,
            editable: true,
            version: Sha256::digest(code).into(),
        }],
    }
}

type Response = (&'static str, &'static str, String);
fn sse(events: &[Value]) -> Response {
    let body = events
        .iter()
        .map(|v| {
            format!(
                "event: {}\r\ndata: {v}\r\n\r\n",
                v["type"].as_str().unwrap()
            )
        })
        .collect::<String>();
    ("200 OK", "text/event-stream", body)
}

fn run(prompt: Prompt, responses: Vec<Response>) -> (anyhow::Result<()>, Vec<Reply>, Vec<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let relay = Relay::new(&format!("http://{addr}"), "synthetic-key".into()).unwrap();
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut head = String::new();
            // A final empty connection lets the test stop even if the client
            // sent fewer requests than expected.
            if reader.read_line(&mut head).unwrap() == 0 {
                break;
            }
            assert!(head.starts_with("POST /v1/responses "), "{head}");
            let mut length = None;
            let mut headers = Vec::new();
            for line in reader.by_ref().lines() {
                let line = line.unwrap().to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                if let Some(n) = line.strip_prefix("content-length:") {
                    length = Some(n.trim().parse::<usize>().unwrap());
                }
                headers.push(line);
            }
            assert!(
                headers
                    .iter()
                    .any(|h| h == "content-type: application/json")
            );
            assert!(
                headers
                    .iter()
                    .any(|h| h == "authorization: bearer synthetic-key")
            );
            let mut bytes = vec![0; length.unwrap()];
            reader.read_exact(&mut bytes).unwrap();
            let (status, mime, data) = responses.get(requests.len()).expect("unexpected retry");
            requests.push(serde_json::from_slice::<Value>(&bytes).unwrap());
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}", data.len()).unwrap();
        }
        assert_eq!(requests.len(), responses.len());
        requests
    });
    let (tx, rx) = mpsc::channel();
    // A stray write would wait forever for an editor acknowledgement.
    // Fail as soon as it arrives and drop its response channel.
    let replies = std::thread::spawn(move || {
        rx.into_iter()
            .inspect(|r| assert!(!matches!(r, Reply::Write(..)), "unexpected editor write"))
            .collect::<Vec<_>>()
    });
    let result = prompt.ask(
        relay,
        &Job {
            tx,
            cancelled: Arc::new(AtomicBool::new(false)),
        },
    );
    drop(TcpStream::connect(addr));
    (result, replies.join().unwrap(), server.join().unwrap())
}

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"type":"function_call","name":name,"id":format!("fc_{id}"),
        "call_id":format!("call_{id}"),"status":"completed","arguments":args.to_string()})
}

fn message() -> Value {
    json!({"type":"message","role":"assistant","id":"msg_1","status":"completed",
        "content":[{"type":"output_text","text":"Checked.","annotations":[]}]})
}

fn completed(output: Value) -> Response {
    (
        "200 OK",
        "application/json",
        json!({"status":"completed","output":output}).to_string(),
    )
}

fn read_turn(id: &str) -> Response {
    let mut progress = message();
    progress["id"] = json!(format!("msg_{id}"));
    progress["phase"] = json!("commentary");
    progress["content"][0]["text"] = json!("Checking files.");
    completed(json!([
        {"type":"reasoning","id":format!("rs_{id}"),"summary":[],"encrypted_content":"opaque"},
        progress, call(id, "read", json!({"path":"main.mbr","line":"1"}))
    ]))
}

#[test]
fn replay_keeps_only_supported_fields_and_merges_encrypted_items_by_id() {
    let mut read = call("a", "read", json!({"path":"main.mbr","line":"1"}));
    read["namespace"] = json!("functions");
    for id in ["rs_1", "rs_other"] {
        let first = sse(&[
            json!({"type":"response.output_item.done","output_index":0,
                "item":{"type":"reasoning","id":id,"encrypted_content":"opaque","summary":[]}}),
            json!({"type":"response.completed","response":{"status":"completed","output":[
                {"type":"reasoning","id":"rs_1","content":[],"status":null}, read
            ]}}),
        ]);
        let (result, _, requests) = run(prompt(false), vec![first, completed(json!([message()]))]);
        result.unwrap();
        let input = requests[1]["input"].as_array().unwrap();
        let reasoning = input.iter().find(|v| v["type"] == "reasoning");
        if id == "rs_1" {
            assert_eq!(
                reasoning.unwrap(),
                &json!({
                    "type":"reasoning","id":"rs_1","summary":[],"encrypted_content":"opaque"
                })
            );
        } else {
            assert!(reasoning.is_none());
        }
        let call = input.iter().find(|v| v["type"] == "function_call").unwrap();
        assert!(call.get("namespace").is_none());
        assert_eq!(call["call_id"], "call_a");
    }
}

#[test]
fn rejected_continuation_reuses_receipts_and_stays_compact_for_this_question() {
    let (result, replies, requests) = run(
        prompt(false),
        vec![
            read_turn("a"),
            ("400 Bad Request", "application/json", String::new()),
            read_turn("b"),
            completed(json!([message()])),
        ],
    );
    result.unwrap();
    assert_eq!(
        replies
            .iter()
            .filter(|r| matches!(r, Reply::ToolStart(_)))
            .count(),
        2
    );
    assert!(matches!(replies.last(), Some(Reply::Answer(_, answer)) if answer == "Checked."));
    assert!(requests[1]["input"].to_string().contains("opaque"));
    for (i, request) in requests[2..].iter().enumerate() {
        assert_eq!(request["tools"], requests[0]["tools"]);
        assert_eq!(request["reasoning"], requests[0]["reasoning"]);
        let input = request["input"].as_array().unwrap();
        let original = requests[0]["input"].as_array().unwrap();
        assert!(input.starts_with(original));
        let replay = &input[original.len()..];
        assert_eq!(replay.len(), (i + 1) * 3);
        assert!(
            replay
                .iter()
                .all(|v| v.get("id").is_none() && v["type"] != "reasoning")
        );
        for (step, id) in replay.chunks_exact(3).zip(["call_a", "call_b"]) {
            assert_eq!(step[0]["phase"], "commentary");
            assert!(step[0]["content"].to_string().contains("Checking files."));
            assert_eq!(step[1]["type"], "function_call");
            assert_eq!(step[1]["name"], "read");
            assert_eq!(step[1]["call_id"], id);
            let args =
                serde_json::from_str::<Value>(step[1]["arguments"].as_str().unwrap()).unwrap();
            assert_eq!(args, json!({"path":"main.mbr","line":"1"}));
            assert_eq!(step[2]["type"], "function_call_output");
            assert_eq!(step[2]["call_id"], id);
            assert_eq!(
                step[2]["output"].as_str().unwrap().trim(),
                "main.mbr:1 fn main() {}"
            );
        }
    }
}

#[test]
fn recovery_is_bounded_and_skips_unrelated_bad_requests() {
    let bad = ("400 Bad Request", "application/json", String::new());
    let rejected = |param| {
        (
            "400 Bad Request",
            "application/json",
            json!({"error":{"param":param}}).to_string(),
        )
    };
    for responses in [
        vec![bad.clone()],
        vec![read_turn("a"), rejected("model")],
        vec![read_turn("a"), rejected("tools")],
        vec![read_turn("a"), bad.clone(), bad],
    ] {
        // run() checks the exact number of HTTP requests, including retries.
        let (result, replies, _) = run(prompt(true), responses);
        assert!(result.unwrap_err().to_string().contains("400"));
        assert!(
            replies
                .iter()
                .filter(|r| matches!(r, Reply::ToolStart(_)))
                .count()
                <= 1
        );
    }
}

#[test]
fn stateless_agent_replays_encrypted_reasoning_and_interleaved_calls() {
    let reasoning =
        json!({"type":"reasoning","id":"rs_1","summary":[],"encrypted_content":"opaque-only"});
    let read = json!({"type":"function_call","name":"read","id":"fc_a","call_id":"call_a","status":"completed",
        "arguments":r#"{"path":"main.mbr","line":"1"}"#});
    let check = json!({"type":"function_call","name":"check","id":"fc_b","call_id":"call_b","status":"completed",
        "arguments":r#"{"language":"asm","source":"halt"}"#});
    let start = |mut item: Value| {
        item["arguments"] = json!("");
        item["status"] = json!("in_progress");
        item
    };
    let first = sse(&[
        json!({"type":"response.created","response":{"id":"resp_1","status":"in_progress"}}),
        json!({"type":"response.output_item.done","output_index":0,"item":reasoning}),
        json!({"type":"response.output_item.added","output_index":1,"item":start(read.clone())}),
        json!({"type":"response.output_item.added","output_index":2,"item":start(check.clone())}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":r#"{"path":"main.mbr","#}),
        json!({"type":"response.function_call_arguments.delta","output_index":2,"delta":check["arguments"]}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":r#""line":"1"}"#}),
        json!({"type":"response.output_item.done","output_index":2,"item":check}),
        json!({"type":"response.output_item.done","output_index":1,"item":read}),
        json!({"type":"response.completed","response":{"status":"completed","id":"resp_1","output":[reasoning,read,check]}}),
    ]);
    let second = sse(&[
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":"Check"}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":"ed."}),
        json!({"type":"response.output_item.done","output_index":0,"item":message()}),
        json!({"type":"response.completed","response":{"status":"completed","id":"resp_2","output":[message()]}}),
    ]);
    let (result, replies, requests) = run(prompt(true), vec![first, second]);
    result.unwrap();
    for body in &requests {
        assert_eq!(body["model"], "sol-6.2");
        assert_eq!(body["store"], false);
        assert_eq!(body["stream"], true);
        assert_eq!(body["reasoning"]["effort"], "high");
        assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
        for key in ["messages", "reasoning_effort", "previous_response_id"] {
            assert!(body.get(key).is_none());
        }
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 5);
        assert!(tools.iter().all(|t| t["type"] == "function"
            && t["name"].is_string()
            && t["parameters"]["type"] == "object"));
    }
    let original = requests[0]["input"].as_array().unwrap();
    assert!(
        original
            .iter()
            .any(|v| v["role"] == "user" && v.to_string().contains("build failed"))
    );
    let history = requests[1]["input"].as_array().unwrap();
    assert!(history.starts_with(original));
    let replay = &history[original.len()..];
    assert_eq!(replay.len(), 5);
    assert_eq!(replay[0], reasoning);
    for (i, call) in [read, check].iter().enumerate() {
        let item = &replay[i + 1];
        for key in ["type", "name", "id", "call_id"] {
            assert_eq!(item[key], call[key]);
        }
        let args =
            |c: &Value| serde_json::from_str::<Value>(c["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(args(item), args(call));
        assert_eq!(replay[i + 3]["type"], "function_call_output");
        assert_eq!(replay[i + 3]["call_id"], call["call_id"]);
    }
    assert!(
        replay[3]["output"]
            .as_str()
            .unwrap()
            .contains("main.mbr:1 fn main() {}")
    );
    assert_eq!(replay[4]["output"], "Assembled 1 words");
    let text: String = replies
        .iter()
        .filter_map(|r| match r {
            Reply::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Checked.");
    assert!(matches!(replies.last(), Some(Reply::Answer(_, answer)) if answer == "Checked."));
}

#[test]
fn ask_discovers_and_reads_files_through_the_shared_loop() {
    let discover = json!({"id":"resp_1","status":"completed","output":[
        call("list","read",json!({"path":"","line":"1"})),
        call("find","search",json!({"query":"fn main"}))
    ]});
    let inspect = json!({"id":"resp_2","status":"completed","output":[
        call("read","read",json!({"path":"main.mbr","line":"1"})),
        call("docs","reference",json!({"query":"Ember"}))
    ]});
    let answer = json!({"id":"resp_3","status":"completed","output":[message()]});
    let responses = vec![
        ("200 OK", "application/json", discover.to_string()),
        sse(&[json!({"type":"response.completed","response":inspect})]),
        ("200 OK", "application/json", answer.to_string()),
    ];
    let (result, replies, requests) = run(prompt(false), responses);
    result.unwrap();
    for request in &requests {
        let mut tools: Vec<_> = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        tools.sort_unstable();
        assert_eq!(tools, ["read", "reference", "search"]);
        assert_eq!(request["reasoning"]["summary"], "auto");
    }
    assert!(!requests[0]["input"].to_string().contains("fn main()"));
    let receipt = |turn: usize, id: &str| {
        let item = requests[turn]["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "function_call_output" && v["call_id"] == id)
            .unwrap();
        item["output"].as_str().unwrap().trim()
    };
    assert_eq!(receipt(1, "call_list"), "1 main.mbr");
    assert_eq!(receipt(1, "call_find"), "main.mbr:1 fn main() {}");
    assert_eq!(receipt(2, "call_read"), "main.mbr:1 fn main() {}");
    assert!(receipt(2, "call_docs").to_lowercase().contains("ember"));
    assert_eq!(
        replies
            .iter()
            .filter(|r| matches!(r, Reply::ToolEnd(_, true)))
            .count(),
        4
    );
    assert!(matches!(replies.last(), Some(Reply::Answer(_, answer)) if answer == "Checked."));
}

#[test]
fn confirmed_stream_without_final_output_uses_completed_items() {
    let response = sse(&[
        json!({"type":"response.output_item.done","output_index":0,"item":message()}),
        json!({"type":"response.completed","response":{"status":"completed"}}),
    ]);
    let (result, replies, _) = run(prompt(false), vec![response]);
    result.unwrap();
    assert!(matches!(replies.last(), Some(Reply::Answer(_, answer)) if answer == "Checked."));
    assert_eq!(
        replies
            .iter()
            .filter(|r| matches!(r, Reply::Text(_)))
            .count(),
        1
    );
}

#[test]
fn ask_rejects_unavailable_tools_before_dispatch_for_both_formats() {
    for forbidden in [
        call(
            "write",
            "propose",
            json!({"path":"main.mbr","before":"fn main() {}","after":"fn main() { 1 }"}),
        ),
        call("run", "check", json!({"language":"run","source":""})),
        call("build", "check", json!({"language":"build","source":""})),
        call("unknown", "unknown", json!({})),
    ] {
        // A valid read earlier in the same batch must not bypass preflight.
        let response = json!({"status":"completed","output":[
            call("read","read",json!({"path":"main.mbr","line":"1"})), forbidden
        ]});
        for reply in [
            ("200 OK", "application/json", response.to_string()),
            sse(&[json!({"type":"response.completed","response":response})]),
        ] {
            let (result, replies, _) = run(prompt(false), vec![reply]);
            let error = result.unwrap_err().to_string();
            assert!(error.contains("Tool unavailable in this mode"), "{error}");
            assert!(
                replies
                    .iter()
                    .all(|r| matches!(r, Reply::Turn | Reply::Progress(_)))
            );
        }
    }
}

#[test]
fn bad_request_is_terminal_and_does_not_echo_relay_data() {
    let body = json!({"error":{"param":"tools","message":"private-source synthetic-key"}});
    let (result, replies, _) = run(
        prompt(true),
        vec![("400 Bad Request", "application/json", body.to_string())],
    );
    let error = result.unwrap_err().to_string();
    assert!(error.contains("400") && error.contains("tool"), "{error}");
    assert!(!error.contains("private-source") && !error.contains("synthetic-key"));
    assert!(
        replies
            .iter()
            .all(|r| matches!(r, Reply::Progress(_) | Reply::Turn))
    );
}

#[test]
fn interrupted_stream_never_dispatches_unconfirmed_tools() {
    let item = json!({"type":"function_call","name":"propose","call_id":"call_p","id":"fc_p",
        "arguments":r#"{"path":"main.mbr","before":"fn main() {}","after":"fn main() { 1 }"}"#});
    let partial = sse(&[json!({"type":"response.output_item.done","output_index":0,"item":item})]);
    let (result, replies, _) = run(prompt(true), vec![partial]);
    assert!(result.is_err());
    assert!(
        !replies
            .iter()
            .any(|r| matches!(r, Reply::Write(..) | Reply::Answer(..)))
    );
}

#[test]
fn shared_agent_exposes_only_the_workspace_tool_schemas() {
    let reply = json!({"status":"completed","output":[message()]});
    let (result, _, requests) = run(
        prompt(true),
        vec![("200 OK", "application/json", reply.to_string())],
    );
    result.unwrap();

    // Both hosts now use these Rust declarations. Pin the actual wire schema
    // so changing the local tool set cannot accidentally expand model access.
    let expected: [(&str, &[&str]); 5] = [
        ("reference", &["query"]),
        ("read", &["path", "line"]),
        ("search", &["query"]),
        ("check", &["language", "source"]),
        ("propose", &["path", "before", "after"]),
    ];
    let tools = requests[0]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), expected.len());
    for (name, args) in expected {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(tool["type"], "function");
        let params = &tool["parameters"];
        assert_eq!(params["type"], "object");
        assert_eq!(params["additionalProperties"], false);
        let props = params["properties"].as_object().unwrap();
        let required = params["required"].as_array().unwrap();
        assert_eq!(props.len(), args.len());
        assert_eq!(required.len(), args.len());
        for &key in args {
            assert_eq!(props[key]["type"], "string");
            assert!(required.iter().any(|arg| arg == key));
        }
    }
}

#[test]
fn agent_runs_past_six_turns_and_compacts_whole_call_batches() {
    let mut responses = Vec::new();
    for n in 0..27 {
        let reasoning = json!({"type":"reasoning","id":format!("rs_{n}"),"summary":[],"encrypted_content":"opaque"});
        let read = json!({"type":"function_call","name":"read","id":format!("fc_{n}"),
            "call_id":format!("call_{n}"),"arguments":r#"{"path":"main.mbr","line":"1"}"#});
        responses.push(sse(&[json!({"type":"response.completed","response":{
            "status":"completed","id":format!("resp_{n}"),"output":[reasoning,read]}})]));
    }
    responses.push(sse(&[json!({"type":"response.completed","response":{
        "status":"completed","id":"resp_final","output":[message()]}})]));
    let (result, replies, requests) = run(prompt(true), responses);
    result.unwrap();
    assert_eq!(
        replies.iter().filter(|r| matches!(r, Reply::Turn)).count(),
        28
    );
    assert_eq!(
        replies
            .iter()
            .filter(|r| matches!(r,Reply::ToolStart(s) if s=="Read main.mbr"))
            .count(),
        27
    );
    assert_eq!(
        replies
            .iter()
            .filter(|r| matches!(r, Reply::ToolEnd(_, true)))
            .count(),
        27
    );
    assert!(matches!(replies.last(),Some(Reply::Answer(_,a)) if a=="Checked."));
    for (n, body) in requests.iter().enumerate() {
        let input = body["input"].as_array().unwrap();
        assert!(input.len() <= 80 && serde_json::to_vec(body).unwrap().len() <= 140_000);
        assert!(body["tools"].as_array().unwrap().len() == 5);
        let user = input
            .iter()
            .position(|item| item["role"] == "user")
            .unwrap();
        assert!(input[user].to_string().contains("Check this"));
        assert!(!input[user].to_string().contains("fn main()"));
        for group in input[user + 1..].chunks(3) {
            assert_eq!(group[0]["type"], "reasoning");
            assert_eq!(group[1]["type"], "function_call");
            assert_eq!(group[2]["type"], "function_call_output");
            assert_eq!(group[1]["call_id"], group[2]["call_id"]);
        }
        if n > 0 {
            assert_eq!(
                input.last().unwrap()["call_id"],
                json!(format!("call_{}", n - 1))
            );
        }
    }
}

#[test]
fn only_public_reasoning_summaries_and_live_text_reach_the_ui() {
    let reasoning = json!({"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"Inspecting files"}],
        "encrypted_content":"opaque"});
    let response = sse(&[
        json!({"type":"response.reasoning_text.delta","delta":"private"}),
        json!({"type":"response.reasoning_summary_text.delta","output_index":0,"summary_index":0,"delta":"Inspecting "}),
        json!({"type":"response.reasoning_summary_text.delta","output_index":0,"summary_index":0,"delta":"files"}),
        json!({"type":"response.reasoning_summary_text.done","output_index":0,"summary_index":0,"text":"Inspecting files"}),
        json!({"type":"response.output_item.done","output_index":0,"item":reasoning}),
        json!({"type":"response.output_text.delta","output_index":1,"delta":"Checked."}),
        json!({"type":"response.completed","response":{"status":"completed","id":"resp_1","output":[reasoning,message()]}}),
    ]);
    let (result, replies, requests) = run(prompt(true), vec![response]);
    result.unwrap();
    assert_eq!(requests[0]["reasoning"]["summary"], "auto");
    let chunks: Vec<&str> = replies
        .iter()
        .filter_map(|r| match r {
            Reply::Summary(s) | Reply::Text(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(chunks, ["Inspecting ", "files", "Checked."]);
}
