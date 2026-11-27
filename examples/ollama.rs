//! The four tools in an agent on an Ollama model, through each of Rig's three Ollama routes (its OpenAI-compatible
//! chat, its native `/api/chat` and its Anthropic-compatible `/v1/messages`), with the calls the model made.
//!
//! ```sh
//! OLLAMA_API_BASE_URL=https://ollama.com OLLAMA_API_KEY=... cargo run --example ollama -- gpt-oss:120b
//! ```

use rig::{agent::AgentBuilder, providers::ollama::Ollama};
use rig_datacircle::Datacircle;
use serde_json::Value;

const QUESTION: &str = "Which 3 providers are best for an email finder API, and what do 1,000 emails cost with each? \
                        Then: on how many APIs does Bright Data have a rank? Answer in 4 short lines.";

/// The tool calls in a run's messages: each one's name and arguments.
fn calls(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let (Some(Value::String(name)), Some(arguments)) = (map.get("name"), map.get("arguments"))
                && name.starts_with("datacircle_")
            {
                found.push(format!("{name}({arguments})"));
            }
            map.values().for_each(|value| calls(value, found));
        }
        Value::Array(items) => items.iter().for_each(|value| calls(value, found)),
        _ => {}
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let model = std::env::args().nth(1).unwrap_or_else(|| "gpt-oss:120b".to_owned());
    let ollama = Ollama::from_env()?;
    let tools = Datacircle::new().dynamic_tools();
    for route in ["completion", "native_completion", "anthropic_completion"] {
        let builder = match route {
            "completion" => AgentBuilder::new(ollama.completion(&model)),
            "native_completion" => AgentBuilder::new(ollama.native_completion(&model)),
            _ => AgentBuilder::new(ollama.anthropic_completion(&model)),
        };
        let agent = builder.dynamic_tools(tools.clone()).default_max_turns(8).build();
        println!("== {route} ({model})");
        match agent.prompt(QUESTION).await {
            Ok(answer) => {
                let mut found = Vec::new();
                calls(&serde_json::to_value(answer.messages())?, &mut found);
                found.dedup();
                for call in &found {
                    println!("called {call}");
                }
                println!("{}\n", answer.output());
            }
            Err(error) => println!("failed: {error}\n"),
        }
    }
    Ok(())
}
