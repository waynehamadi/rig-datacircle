//! An agent of Rig's own, on its OpenAI Chat Completions client, with the four tools beside an app's own: a scripted
//! model on 127.0.0.1 calls all five in one turn, plain and streamed, and the test reads the results the agent sent back.
//! The tools call a stub of the API, or the API itself with `DATACIRCLE_LIVE=1`.

mod common;

use std::sync::{Arc, Mutex};

use common::{Answer, Request, serve};
use futures::StreamExt;
use rig::{
    agent::{AgentBuilder, MultiTurnStreamItem},
    providers::openai::OpenAIConfig,
    tool::{Tool, ToolContext},
};
use rig_datacircle::Datacircle;
use serde::Deserialize;
use serde_json::{Value, json};

/// The calls the scripted model makes in its first turn: an id, a tool, its arguments.
const SCRIPT: [(&str, &str, &str); 6] = [
    ("c1", "datacircle_list_apis", r#"{"query":"email finder","limit":2}"#),
    ("c2", "datacircle_best_plans", r#"{"slug":"email-finder","limit":2}"#),
    (
        "c3",
        "datacircle_search_plans",
        r#"{"query":"bright data","sort":"price","limit":2}"#,
    ),
    ("c4", "datacircle_provider", r#"{"slug":"Bright Data","limit":2}"#),
    ("c5", "datacircle_best_plans", r#"{"slug":"bright-data"}"#),
    ("c6", "get_weather", r#"{"city":"Paris"}"#),
];

/// What each result must hold, by call id.
const WANT: [(&str, &str); 6] = [
    ("c1", r#""slug":"email-finder""#),
    ("c2", r#""rank":1"#),
    ("c3", r#""provider":"Bright Data""#),
    ("c4", r#"{"about":"Bright Data has plans on"#),
    ("c5", r#"{"error":"no API has the slug bright-data"#),
    ("c6", "sunny in Paris"),
];

/// An app's own tool, beside the four.
struct GetWeather;

#[derive(Deserialize)]
struct City {
    city: String,
}

#[derive(Debug, thiserror::Error)]
#[error("no weather")]
struct NoWeather;

impl Tool for GetWeather {
    const NAME: &'static str = "get_weather";
    type Args = City;
    type Output = String;
    type Error = NoWeather;

    fn description(&self) -> String {
        "The weather in a city".to_owned()
    }

    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]})
    }

    async fn call(&self, _context: &mut ToolContext, args: City) -> Result<String, NoWeather> {
        Ok(format!("sunny in {}", args.city))
    }
}

/// A request the scripted model got: the tools it was given, and the results it carried, by call id.
#[derive(Clone, Debug, Default)]
struct Seen {
    tools: Vec<String>,
    results: Vec<(String, String)>,
    stream: bool,
}

async fn scripted_model(seen: Arc<Mutex<Vec<Seen>>>) -> String {
    serve(move |request: Request| {
        let seen = Arc::clone(&seen);
        async move {
            if request.method != "POST" || request.path() != "/v1/chat/completions" {
                return Answer::json(404, r#"{"error":{"message":"not scripted"}}"#);
            }
            let body = request.json();
            let mut got = Seen { stream: body["stream"] == true, ..Seen::default() };
            for tool in body["tools"].as_array().into_iter().flatten() {
                got.tools.push(tool["function"]["name"].as_str().unwrap_or_default().to_owned());
            }
            for message in body["messages"].as_array().into_iter().flatten() {
                if message["role"] == "tool" {
                    let content = match &message["content"] {
                        Value::String(text) => text.clone(),
                        // Content parts: their texts, joined.
                        Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str()).collect(),
                        other => other.to_string(),
                    };
                    got.results.push((message["tool_call_id"].as_str().unwrap_or_default().to_owned(), content));
                }
            }
            let first = got.results.is_empty();
            let stream = got.stream;
            seen.lock().unwrap().push(got);
            match (first, stream) {
                (true, false) => {
                    let calls: Vec<Value> = SCRIPT
                        .iter()
                        .map(|(id, name, args)| json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}}))
                        .collect();
                    completion(json!({"role": "assistant", "content": null, "tool_calls": calls}), "tool_calls")
                }
                (false, false) => completion(json!({"role": "assistant", "content": "DONE"}), "stop"),
                (true, true) => {
                    let mut chunks = vec![json!({"role": "assistant", "content": null})];
                    for (index, (id, name, args)) in SCRIPT.iter().enumerate() {
                        // Each call's name first, then its arguments in two pieces.
                        let half = args.len() / 2;
                        chunks.push(json!({"tool_calls": [{"index": index, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]}));
                        chunks.push(json!({"tool_calls": [{"index": index, "function": {"arguments": &args[..half]}}]}));
                        chunks.push(json!({"tool_calls": [{"index": index, "function": {"arguments": &args[half..]}}]}));
                    }
                    streamed(chunks, "tool_calls")
                }
                (false, true) => streamed(vec![json!({"role": "assistant", "content": "DO"}), json!({"content": "NE"})], "stop"),
            }
        }
    })
    .await
}

fn completion(message: Value, finish: &str) -> Answer {
    Answer::json(
        200,
        json!({
            "id": "chatcmpl-1", "object": "chat.completion", "created": 1, "model": "scripted",
            "choices": [{"index": 0, "message": message, "finish_reason": finish}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15},
        })
        .to_string(),
    )
}

fn streamed(deltas: Vec<Value>, finish: &str) -> Answer {
    let chunk = |choices: Value| json!({"id": "chatcmpl-1", "object": "chat.completion.chunk", "created": 1, "model": "scripted", "choices": choices});
    let mut body = String::new();
    for delta in deltas {
        body.push_str(&format!(
            "data: {}\n\n",
            chunk(json!([{"index": 0, "delta": delta, "finish_reason": null}]))
        ));
    }
    body.push_str(&format!(
        "data: {}\n\n",
        chunk(json!([{"index": 0, "delta": {}, "finish_reason": finish}]))
    ));
    let mut usage = chunk(json!([]));
    usage["usage"] = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
    body.push_str(&format!("data: {usage}\n\ndata: [DONE]\n\n"));
    Answer {
        status: 200,
        headers: vec![("Content-Type".into(), "text/event-stream".into())],
        body: body.into_bytes(),
        delay: None,
    }
}

/// A stub of the API with what the script's calls need.
async fn stub_api() -> String {
    serve(|request: Request| async move {
        match request.path() {
            "/apis" => Answer::json(200, r#"[{"api":"Employee email","slug":"email-finder","plans":3}]"#),
            "/apis/email-finder/best" => Answer::json(200, r#"{"api":"Employee email","plans":[{"provider":"A","rank":1}]}"#),
            "/plans" => Answer::json(200, r#"{"total":1,"plans":[{"provider":"Bright Data","rank":2}]}"#),
            "/providers/bright-data" => {
                Answer::json(200, r#"{"provider":"Bright Data","apis":[{"api":"Employee email","rank":4,"plans":[{"plan":"A","rank":4}]}]}"#)
            }
            path => Answer::json(404, format!(r#"{{"error":"no API has the slug {}"}}"#, path.split('/').nth(2).unwrap_or_default())),
        }
    })
    .await
}

async fn datacircle() -> Datacircle {
    if std::env::var("DATACIRCLE_LIVE").is_ok() {
        Datacircle::new()
    } else {
        Datacircle::builder().base_url(stub_api().await).build()
    }
}

fn check(seen: &[Seen], stream: bool) {
    assert_eq!(seen.len(), 2, "{seen:?}");
    for request in seen {
        assert_eq!(request.stream, stream);
        let mut tools = request.tools.clone();
        tools.sort();
        assert_eq!(
            tools,
            [
                "datacircle_best_plans",
                "datacircle_list_apis",
                "datacircle_provider",
                "datacircle_search_plans",
                "get_weather"
            ],
        );
    }
    let results = &seen[1].results;
    assert_eq!(results.len(), SCRIPT.len(), "{results:?}");
    for (id, want) in WANT {
        let (_, result) = results
            .iter()
            .find(|(call, _)| call == id)
            .unwrap_or_else(|| panic!("no result for {id}: {results:?}"));
        println!("{id}: {result:.200}");
        assert!(result.contains(want), "{id} = {result}, want it to hold {want}");
    }
}

#[tokio::test]
async fn agent_plain_and_typed() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = scripted_model(Arc::clone(&seen)).await;
    let tools = datacircle().await.tools();
    let agent = AgentBuilder::new(
        OpenAIConfig::new("scripted")
            .with_base_url(format!("{model}/v1"))
            .client()
            .chat("scripted"),
    )
    .tool(tools.list_apis)
    .tool(tools.best_plans)
    .tool(tools.search_plans)
    .tool(tools.provider)
    .tool(GetWeather)
    .default_max_turns(3)
    .build();
    let answer = agent
        .prompt("Which email finder API is best?")
        .await
        .expect("the agent's answer");
    assert_eq!(answer.output(), "DONE");
    check(&seen.lock().unwrap(), false);
}

#[tokio::test]
async fn agent_streamed_and_dynamic() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = scripted_model(Arc::clone(&seen)).await;
    let agent = AgentBuilder::new(
        OpenAIConfig::new("scripted")
            .with_base_url(format!("{model}/v1"))
            .client()
            .chat("scripted"),
    )
    .dynamic_tools(datacircle().await.dynamic_tools())
    .tool(GetWeather)
    .default_max_turns(3)
    .build();
    let mut stream = agent.prompt("Which email finder API is best?").stream();
    let (mut calls, mut results, mut done) = (0, 0, None);
    while let Some(item) = stream.next().await {
        match item.expect("a stream item") {
            MultiTurnStreamItem::ToolCall { .. } => calls += 1,
            MultiTurnStreamItem::ToolResult { .. } => results += 1,
            MultiTurnStreamItem::FinalResponse(response) => done = Some(response.output()),
            _ => {}
        }
    }
    assert_eq!((calls, results), (SCRIPT.len(), SCRIPT.len()));
    assert_eq!(done.as_deref(), Some("DONE"));
    check(&seen.lock().unwrap(), true);
}
