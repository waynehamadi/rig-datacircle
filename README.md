# Datacircle tools for Rig

Find the best GTM APIs. We benchmark all the GTM APIs and we put the results on our website: https://datacircle.dev

This Rust crate gives [Rig](https://github.com/0xPlaygrounds/rig) agents four tools on Datacircle's open API, https://api.datacircle.dev/v1. You need no key and no account.

| Tool | What the tool gives | Call |
| --- | --- | --- |
| `datacircle_list_apis` | Every GTM API on Datacircle, with the API's slug, number of plans, number of providers and best plan | `GET /apis` |
| `datacircle_best_plans` | One API's plans, sorted by score out of 100, best first. Each plan comes with a rank and a price per 1,000 calls | `GET /apis/{slug}/best` |
| `datacircle_search_plans` | Plans that match a provider or plan name, on all APIs or on one API. Sort by score, provider or price | `GET /plans` |
| `datacircle_provider` | The APIs a provider sells, the provider's rank on each API and its best plan there | `GET /providers/{slug}?plans=best` |

## Install

```sh
cargo add rig-datacircle --git https://github.com/waynehamadi/rig-datacircle --tag v0.1.1
```

It works with Rig 0.47 (the `rig` crate or `rig-core`) and Rust 1.97.1 or later.

## An agent with the four tools

`Datacircle::dynamic_tools` gives the four tools for an agent's `.dynamic_tools(...)`:

```rust,no_run
use rig::agent::AgentBuilder;
use rig::providers::openai::{self, OpenAI};
use rig_datacircle::Datacircle;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let agent = AgentBuilder::new(OpenAI::from_env()?.completion(openai::GPT_5_2)) // OPENAI_API_KEY
        .dynamic_tools(Datacircle::new().dynamic_tools())
        .default_max_turns(5)
        .build();
    let answer = agent.prompt("Which 3 providers are best for an email finder API?").await?;
    println!("{}", answer.output());
    Ok(())
}
```

Any model of Rig works the same way, like `Ollama::from_env()?.completion("gpt-oss:120b")`. A streamed run, `agent.prompt(...).stream()`, calls the tools the same way.

`Datacircle::tools` gives the same four tools as typed `Tool`s, one for each `.tool(...)`. Your own tools go beside them:

```rust,no_run
use rig::agent::AgentBuilder;
use rig::providers::openai::{self, OpenAI};
use rig_datacircle::Datacircle;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tools = Datacircle::new().tools();
    let agent = AgentBuilder::new(OpenAI::from_env()?.completion(openai::GPT_5_2))
        .tool(tools.list_apis)
        .tool(tools.best_plans)
        .tool(tools.search_plans)
        .tool(tools.provider)
        // .tool(YourTool)
        .build();
    Ok(())
}
```

A tool server takes them too: `ToolServer::new().dynamic_tools(Datacircle::new().dynamic_tools())`.

## Call a tool yourself

```rust,no_run
use rig_datacircle::{BestPlansArgs, Datacircle};

#[tokio::main]
async fn main() -> Result<(), rig_datacircle::Error> {
    let plans = Datacircle::new()
        .best_plans(BestPlansArgs { slug: Some("email-finder".into()), limit: Some(3) })
        .await?;
    println!("{plans}");
    Ok(())
}
```

## What a tool gives

Each tool gives back a JSON object. Each plan comes with its rank, provider, plan, score, price per 1,000 (`perThousand`, in dollars) and its page on datacircle.dev. That page lists every field. A tool also takes an API's or a provider's name where it asks for a slug.

When the API gives no data, like for a slug it doesn't know, the model gets `{"error": "..."}` with the API's own words and what to send instead, so the model can call again. A network failure is given the same way. Rig gets the failure as a `ToolExecutionError` of the kind that fits:

| Failure | Kind |
| --- | --- |
| Arguments no call can take, like an empty slug, or a 400 | `invalid_args` |
| A slug the API doesn't know (404) | `not_found` |
| Too many calls (429), after one wait | `rate_limited` |
| A 5xx answer, which may work if you call again | `provider` |
| No answer in time | `timeout` |
| The API can't be reached | `network` |

## Settings

```rust,no_run
use std::time::Duration;
use rig_datacircle::Datacircle;

let datacircle = Datacircle::builder()
    .timeout(Duration::from_secs(10)) // 30 s when left out
    .build();
```

`.http_client(...)` takes a `reqwest::Client` of your own (a proxy, your TLS). The crate's calls use rustls. The `native-tls` feature uses your system's TLS instead: `default-features = false, features = ["native-tls"]`.

## Network

Each tool call makes one HTTPS GET request to https://api.datacircle.dev/v1, or a few when `datacircle_search_plans` tries a name again another way, and nothing else. The request holds only the tool's own arguments: no key, no config, nothing from your chats. The API takes up to 60 calls a minute from one IP address. The tool waits once, for a minute at most, when the API asks the tool to wait. The crate stores nothing.

## Links

- Datacircle: https://datacircle.dev
- The API: https://datacircle.dev/api
- The API's spec: https://api.datacircle.dev/v1/openapi.json
- What each key means: https://datacircle.dev/fields

MIT license.
