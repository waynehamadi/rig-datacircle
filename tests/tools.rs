//! Each tool called by name through Rig's own tool server, as an agent calls it, on a stub of the API on 127.0.0.1: its
//! answers, its failures (404, 429, 502, down, a timeout) and what the model reads of each. `DATACIRCLE_LIVE=1` calls
//! the API itself too.

mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use common::{Answer, Request, closed_address, serve};
use rig::tool::{ToolContext, ToolErrorKind, server::ToolServer, server::ToolServerHandle};
use rig_datacircle::{Datacircle, NAMES};

/// What a call gave: its output as the model reads it, or its error's kind, HTTP status and what the model reads.
#[derive(Debug)]
enum Got {
    Output(String),
    Failed {
        kind: ToolErrorKind,
        status: Option<u16>,
        retryable: Option<bool>,
        model: String,
    },
}

impl Got {
    fn text(&self) -> &str {
        match self {
            Got::Output(text) => text,
            Got::Failed { model, .. } => model,
        }
    }
}

async fn call(handle: &ToolServerHandle, name: &str, args: &str) -> Got {
    let result = handle.toolset().execute(name, args, &mut ToolContext::new()).await;
    match result.error() {
        Some(error) => Got::Failed {
            kind: error.kind(),
            status: error.http_status(),
            retryable: error.retryable(),
            model: error.model_output().render(),
        },
        None => Got::Output(result.output().render()),
    }
}

/// The two ways an app registers the tools: typed, and runtime-defined.
fn servers(datacircle: &Datacircle) -> [(&'static str, ToolServerHandle); 2] {
    let tools = datacircle.tools();
    [
        (
            "typed",
            ToolServer::new()
                .tool(tools.list_apis)
                .tool(tools.best_plans)
                .tool(tools.search_plans)
                .tool(tools.provider)
                .run(),
        ),
        (
            "dynamic",
            ToolServer::new().dynamic_tools(datacircle.dynamic_tools()).run(),
        ),
    ]
}

async fn stub(paths: Arc<Mutex<Vec<String>>>) -> String {
    serve(move |request: Request| {
        let paths = Arc::clone(&paths);
        async move {
            paths.lock().unwrap().push(request.target.clone());
            let api = request.query("api").unwrap_or_default();
            let query = request.query("query").unwrap_or_default();
            match request.path() {
                "/apis" => Answer::json(
                    200,
                    r#"[{"api":"Employee profile","slug":"linkedin-profile","sheetPage":"s"},{"api":"Employee email","slug":"email-finder","plans":3}]"#,
                ),
                "/apis/email-finder/best" => {
                    Answer::json(200, r#"{"api":"Employee email","plans":[{"provider":"A","rank":1,"terms":"long"}]}"#)
                }
                "/plans" if api == "Bright Data" || api == "bright-data" => {
                    Answer::json(400, r#"{"error":"api must be one of: Employee email"}"#)
                }
                "/plans" if query.contains('-') => Answer::json(200, r#"{"total":0,"plans":[]}"#),
                "/plans" => Answer::json(200, r#"{"total":1,"plans":[{"provider":"Bright Data","rank":2}]}"#),
                // As the API answers plans=best: each API's best plan alone, and how many it has there.
                "/providers/bright-data" if request.query("plans").as_deref() == Some("best") => Answer::json(
                    200,
                    r#"{"provider":"Bright Data","apis":[{"api":"Employee profile","planCount":1,"plans":[{"plan":"C"}]},{"api":"Employee email","rank":4,"planCount":2,"plans":[{"plan":"A","rank":4}]}]}"#,
                ),
                "/providers/bright-data" => Answer::json(
                    200,
                    r#"{"provider":"Bright Data","apis":[{"api":"Employee profile","plans":[{"plan":"C"}]},{"api":"Employee email","rank":4,"plans":[{"plan":"B","rank":9},{"plan":"A","rank":4}]}]}"#,
                ),
                "/providers/down" => Answer::status(502),
                "/providers/html" => Answer::status(200).header("Content-Type", "text/html"),
                _ => Answer::json(404, r#"{"error":"no API has the slug nope"}"#),
            }
        }
    })
    .await
}

#[tokio::test]
async fn definitions() {
    let datacircle = Datacircle::new();
    for (how, handle) in servers(&datacircle) {
        let definitions = handle.tool_defs(None).await.unwrap();
        let names: Vec<&str> = definitions.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, NAMES, "{how}");
        for definition in &definitions {
            let schema = serde_json::to_value(&definition.parameters).unwrap();
            assert_eq!(schema["type"], "object", "{how} {}", definition.name);
            assert!(
                definition.description.contains("https://datacircle.dev"),
                "{how} {}",
                definition.name
            );
        }
        for definition in &definitions {
            let annotations = &definition.annotations;
            assert!(
                annotations.read_only() && !annotations.destructive(),
                "{how} {}",
                definition.name
            );
        }
        let required = |name: &str| {
            let definition = definitions.iter().find(|d| d.name == name).unwrap();
            serde_json::to_value(&definition.parameters).unwrap()["required"].clone()
        };
        assert_eq!(required("datacircle_best_plans"), serde_json::json!(["slug"]), "{how}");
        assert_eq!(required("datacircle_list_apis"), serde_json::Value::Null, "{how}");
    }
}

#[tokio::test]
async fn calls() {
    let paths = Arc::new(Mutex::new(Vec::new()));
    let base = stub(Arc::clone(&paths)).await;
    let datacircle = Datacircle::builder().base_url(&base).build();
    for (how, handle) in servers(&datacircle) {
        paths.lock().unwrap().clear();
        let cases: &[(&str, &str, bool, &str)] = &[
            ("datacircle_list_apis", r#"{"query":"email"}"#, false, r#""total":1"#),
            ("datacircle_list_apis", r#"{}"#, false, r#""total":2"#),
            (
                "datacircle_best_plans",
                r#"{"slug":"Email Finder","limit":"2"}"#,
                false,
                r#""provider":"A""#,
            ),
            (
                "datacircle_search_plans",
                r#"{"api":"Bright Data"}"#,
                false,
                "No API is named",
            ),
            (
                "datacircle_search_plans",
                r#"{"api":"Bright Data","query":"growth"}"#,
                true,
                r#"No API is named \"Bright Data\". datacircle_list_apis gives every API's name and slug."#,
            ),
            (
                "datacircle_search_plans",
                r#"{"api":"bright-data","query":null}"#,
                false,
                r#"these are the plans whose name holds \"bright data\".","plans":[{"provider":"Bright Data""#,
            ),
            (
                "datacircle_search_plans",
                r#"{"query":"bright-data","sort":"price","limit":null}"#,
                false,
                r#""plans":[{"provider":"Bright Data""#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"Bright Data"}"#,
                false,
                r#""apis":[{"api":"Employee email","best":{"plan":"A""#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"bright-data","limit":1}"#,
                false,
                r#""ranked":1,"total":2"#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"bright-data"}"#,
                false,
                r#""best":{"plan":"A"},"plans":2,"rank":4"#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"bright-data","limit":1}"#,
                false,
                r#"{"about":"Bright Data has plans on 2 APIs on Datacircle and a rank on 1 of them (1 is the best). Its best rank: 4, on Employee email.","apis":["#,
            ),
            (
                "datacircle_best_plans",
                r#"{"slug":"nope"}"#,
                true,
                "no API has the slug nope. datacircle_list_apis gives every API's slug. A provider's plans: datacircle_search_plans",
            ),
            (
                "datacircle_best_plans",
                r#"{"provider":"Bright Data","limit":2}"#,
                true,
                "Give an API's slug, like email-finder: datacircle_list_apis gives every slug. A provider's plans:",
            ),
            (
                "datacircle_list_apis",
                r#"{"query":"Bright Data"}"#,
                false,
                r#""note":"No API's name holds every word of \"Bright Data\". A provider's plans: datacircle_search_plans"#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"down"}"#,
                true,
                r#"{"error":"Datacircle's API answered 502: try again later"}"#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"html"}"#,
                true,
                r#"{"error":"Datacircle's API answered no JSON: "#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"nope"}"#,
                true,
                "no API has the slug nope. datacircle_search_plans with words of its name as query gives each plan's provider.",
            ),
            ("datacircle_list_apis", "null", false, r#""total":2"#),
            (
                "datacircle_list_apis",
                r#"{"query":"employee email"}"#,
                false,
                r#"{"apis":[{"api":"Employee email""#,
            ),
        ];
        for (name, args, fails, has) in cases {
            let got = call(&handle, name, args).await;
            assert_eq!(
                matches!(got, Got::Failed { .. }),
                *fails,
                "{how} {name}({args}) = {got:?}"
            );
            assert!(
                got.text().contains(has),
                "{how} {name}({args}) = {got:?}, want it to hold {has}"
            );
            assert!(
                !got.text().contains("terms") && !got.text().contains("sheetPage"),
                "{how} {name} kept a key it drops: {got:?}"
            );
            if *fails {
                assert!(got.text().starts_with(r#"{"error":"#), "{how} {name}({args}) = {got:?}");
            }
        }
        let got = call(&handle, "datacircle_list_apis", r#"{"query":"employee email"}"#).await;
        assert!(
            !got.text().contains("note"),
            "{how}: a note on a query an API's name holds every word of: {got:?}"
        );
        let paths = paths.lock().unwrap().clone();
        assert_eq!(paths[2], "/apis/email-finder/best?limit=2", "{how}");
        assert_eq!(paths[10], "/plans?query=bright+data&sort=price", "{how}");
        assert_eq!(paths[11], "/providers/bright-data?plans=best", "{how}");

        // The kinds a host's policies read.
        let kind = |got: Got| match got {
            Got::Failed {
                kind,
                status,
                retryable,
                ..
            } => (kind, status, retryable),
            Got::Output(text) => panic!("{how}: no failure: {text}"),
        };
        assert_eq!(
            kind(call(&handle, "datacircle_best_plans", r#"{"slug":"nope"}"#).await).0,
            ToolErrorKind::NotFound,
            "{how}"
        );
        assert_eq!(
            kind(call(&handle, "datacircle_best_plans", "{}").await).0,
            ToolErrorKind::InvalidArgs,
            "{how}"
        );
        assert_eq!(
            kind(
                call(
                    &handle,
                    "datacircle_search_plans",
                    r#"{"api":"Bright Data","query":"x"}"#
                )
                .await
            ),
            (ToolErrorKind::InvalidArgs, Some(400), Some(false)),
            "{how}"
        );
        assert_eq!(
            kind(call(&handle, "datacircle_provider", r#"{"slug":"down"}"#).await),
            (ToolErrorKind::Provider, Some(502), Some(true)),
            "{how}"
        );
        let bad = call(
            &handle,
            "datacircle_best_plans",
            r#"{"slug":"email-finder","limit":[2]}"#,
        )
        .await;
        assert!(
            matches!(
                bad,
                Got::Failed {
                    kind: ToolErrorKind::InvalidArgs,
                    ..
                }
            ),
            "{how}: {bad:?}"
        );
        let other = call(&handle, "get_weather", "{}").await;
        assert!(
            matches!(
                other,
                Got::Failed {
                    kind: ToolErrorKind::NotFound,
                    ..
                }
            ),
            "{how}: {other:?}"
        );
    }
}

/// Every call asks for a packed answer and reads it unpacked: some of the API's answers pass 10 MB whole.
#[tokio::test]
async fn gzip() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&asked);
    let base = serve(move |request: Request| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().unwrap().push((request.path().to_owned(), request.gzip()));
            // 2,000 APIs: about 200 kB whole, a few kB packed.
            let many: Vec<String> = (0..2000)
                .map(|n| format!(r#"{{"api":"API {n}","slug":"api-{n}","plans":3,"sheetPage":"https://datacircle.dev/{n}"}}"#))
                .collect();
            match request.path() {
                "/apis" => Answer::json(200, format!("[{}]", many.join(","))),
                "/apis/email-finder/best" => Answer::json(200, r#"{"api":"Employee email","plans":[{"provider":"A","rank":1}]}"#),
                "/plans" => Answer::json(200, r#"{"total":1,"plans":[{"provider":"Bright Data","rank":2}]}"#),
                _ => Answer::json(
                    200,
                    r#"{"provider":"Bright Data","apis":[{"api":"Employee email","rank":4,"planCount":2,"plans":[{"plan":"A","rank":4}]}]}"#,
                ),
            }
        }
    })
    .await;
    let datacircle = Datacircle::builder().base_url(&base).build();
    for (how, handle) in servers(&datacircle) {
        asked.lock().unwrap().clear();
        for (name, args, has) in [
            ("datacircle_list_apis", "{}", r#""total":2000"#),
            (
                "datacircle_best_plans",
                r#"{"slug":"email-finder"}"#,
                r#""provider":"A""#,
            ),
            (
                "datacircle_search_plans",
                r#"{"query":"bright"}"#,
                r#""provider":"Bright Data""#,
            ),
            ("datacircle_provider", r#"{"slug":"bright-data"}"#, r#""plans":2"#),
        ] {
            let got = call(&handle, name, args).await;
            assert!(
                matches!(&got, Got::Output(text) if text.contains(has)),
                "{how} {name}: {got:?}"
            );
        }
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 4, "{how}: {asked:?}");
        assert!(
            asked.iter().all(|(_, gzip)| *gzip),
            "{how}: a call asked no gzip: {asked:?}"
        );
    }
}

/// A 429 is waited for once, as its Retry-After says; a second one is the model's to read.
#[tokio::test]
async fn rate_limit() {
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&seen);
    let base = serve(move |request: Request| {
        let n = counter.fetch_add(1, Ordering::SeqCst);
        async move {
            match (request.path(), n) {
                ("/apis", 0) => {
                    Answer::json(429, r#"{"error":"Too many calls: 60 a minute"}"#).header("Retry-After", "1")
                }
                ("/apis", _) => Answer::json(200, r#"[{"api":"Employee email","slug":"email-finder"}]"#),
                _ => Answer::json(429, r#"{"error":"Too many calls: 60 a minute"}"#).header("Retry-After", "1"),
            }
        }
    })
    .await;
    let datacircle = Datacircle::builder().base_url(&base).build();
    for (how, handle) in servers(&datacircle) {
        seen.store(0, Ordering::SeqCst);
        let started = Instant::now();
        let got = call(&handle, "datacircle_list_apis", "{}").await;
        assert!(started.elapsed() >= Duration::from_secs(1), "{how}: no wait");
        assert!(
            matches!(&got, Got::Output(text) if text.contains("email-finder")),
            "{how}: {got:?}"
        );
        assert_eq!(seen.load(Ordering::SeqCst), 2, "{how}");

        seen.store(1, Ordering::SeqCst);
        let got = call(&handle, "datacircle_best_plans", r#"{"slug":"email-finder"}"#).await;
        assert_eq!(seen.load(Ordering::SeqCst), 3, "{how}: called again after a second 429");
        match got {
            Got::Failed { kind, model, .. } => {
                assert_eq!(kind, ToolErrorKind::RateLimited, "{how}");
                assert_eq!(model, r#"{"error":"Too many calls: 60 a minute"}"#, "{how}");
            }
            Got::Output(text) => panic!("{how}: {text}"),
        }
    }
}

#[tokio::test]
async fn down_and_timeout() {
    let down = Datacircle::builder().base_url(closed_address().await).build();
    for (how, handle) in servers(&down) {
        match call(&handle, "datacircle_list_apis", "{}").await {
            Got::Failed { kind, model, .. } => {
                assert_eq!(kind, ToolErrorKind::Network, "{how}");
                assert!(
                    model.starts_with(r#"{"error":"Datacircle's API could not be reached: "#),
                    "{how}: {model}"
                );
            }
            got => panic!("{how}: {got:?}"),
        }
    }
    let slow = serve(|_| async { Answer::json(200, "[]").after(Duration::from_secs(3)) }).await;
    let slow = Datacircle::builder()
        .base_url(slow)
        .timeout(Duration::from_millis(300))
        .build();
    for (how, handle) in servers(&slow) {
        let started = Instant::now();
        match call(&handle, "datacircle_list_apis", "{}").await {
            Got::Failed { kind, model, .. } => {
                assert_eq!(kind, ToolErrorKind::Timeout, "{how}");
                assert_eq!(
                    model, r#"{"error":"Datacircle's API did not answer in time: try again later"}"#,
                    "{how}"
                );
            }
            got => panic!("{how}: {got:?}"),
        }
        assert!(started.elapsed() < Duration::from_secs(2), "{how}");
    }
}

/// Each tool once on the API itself: `DATACIRCLE_LIVE=1 cargo test --test tools live -- --nocapture`.
#[tokio::test]
async fn live() {
    if std::env::var("DATACIRCLE_LIVE").is_err() {
        eprintln!("DATACIRCLE_LIVE is unset: no call of the API itself");
        return;
    }
    let datacircle = Datacircle::new();
    for (how, handle) in servers(&datacircle) {
        let cases: &[(&str, &str, bool, &str)] = &[
            (
                "datacircle_list_apis",
                r#"{"query":"email finder","limit":3}"#,
                false,
                r#""slug":"email-finder""#,
            ),
            (
                "datacircle_best_plans",
                r#"{"slug":"email-finder","limit":3}"#,
                false,
                r#""rank":1"#,
            ),
            (
                "datacircle_search_plans",
                r#"{"query":"bright data","sort":"price","limit":3}"#,
                false,
                r#""provider":"Bright Data""#,
            ),
            (
                "datacircle_provider",
                r#"{"slug":"Bright Data","limit":3}"#,
                false,
                r#"{"about":"Bright Data has plans on"#,
            ),
            (
                "datacircle_best_plans",
                r#"{"slug":"bright-data"}"#,
                true,
                r#"{"error":"#,
            ),
        ];
        for (name, args, fails, has) in cases {
            let got = call(&handle, name, args).await;
            println!("{how} {name}({args}) = {:.300}", got.text());
            assert_eq!(
                matches!(got, Got::Failed { .. }),
                *fails,
                "{how} {name}({args}) = {got:?}"
            );
            assert!(
                got.text().contains(has),
                "{how} {name}({args}) = {got:?}, want it to hold {has}"
            );
        }
    }
}
