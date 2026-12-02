//! Four [Rig](https://github.com/0xPlaygrounds/rig) tools on Datacircle's open API: find the best GTM APIs.
//!
//! We benchmark all the GTM APIs and we put the results on our website, <https://datacircle.dev>. The API needs no key
//! and no account: <https://api.datacircle.dev/v1> (its spec: <https://api.datacircle.dev/v1/openapi.json>).
//!
//! | Tool | Call | What it gives |
//! |---|---|---|
//! | [`ListApisTool`] `datacircle_list_apis` | `GET /apis` | every API on the sheet, its slug and its best plan |
//! | [`BestPlansTool`] `datacircle_best_plans` | `GET /apis/{slug}/best` | an API's plans, best first |
//! | [`SearchPlansTool`] `datacircle_search_plans` | `GET /plans` | plans by API, provider or plan name, by score, name or price |
//! | [`ProviderTool`] `datacircle_provider` | `GET /providers/{slug}?plans=best` | the APIs one provider sells, its rank and best plan on each |
//!
//! ```no_run
//! use rig::agent::AgentBuilder;
//! use rig::providers::openai::{self, OpenAI};
//! use rig_datacircle::Datacircle;
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let datacircle = Datacircle::new();
//! let agent = AgentBuilder::new(OpenAI::from_env()?.completion(openai::GPT_5_2))
//!     .dynamic_tools(datacircle.dynamic_tools())
//!     .default_max_turns(5)
//!     .build();
//! let answer = agent.prompt("Which email finder API is best?").await?.output();
//! # let _ = answer;
//! # Ok(())
//! # }
//! ```
//!
//! Each tool is also a typed [`rig_core::tool::Tool`] for `.tool(...)`: [`Datacircle::tools`] gives the four.

// The README's examples, compiled as doc tests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

mod client;
mod error;
mod logic;
mod tools;

pub use client::BASE_URL;
pub use error::Error;
pub use logic::{BestPlansArgs, ListApisArgs, ProviderArgs, SearchPlansArgs};
pub use tools::{BestPlansTool, ListApisTool, ProviderTool, SearchPlansTool, Tools};

use std::{sync::Arc, time::Duration};

use rig_core::tool::DynamicTool;
use serde_json::Value;

/// The four tools' names, in the order [`Datacircle::dynamic_tools`] gives them.
pub const NAMES: [&str; 4] = [
    tools::LIST_APIS,
    tools::BEST_PLANS,
    tools::SEARCH_PLANS,
    tools::PROVIDER,
];

/// Datacircle's open API: its tools, and its calls as they run them. Cheap to clone: its clones share one HTTP client.
#[derive(Clone, Debug)]
pub struct Datacircle {
    client: Arc<client::Client>,
}

impl Default for Datacircle {
    fn default() -> Self {
        Self::new()
    }
}

impl Datacircle {
    /// Calls [`BASE_URL`], each call waiting 30 s at most.
    pub fn new() -> Self {
        Self::builder().build()
    }

    /// Sets where the tools call, and how long a call may take.
    pub fn builder() -> DatacircleBuilder {
        DatacircleBuilder::default()
    }

    /// The four typed tools, for an agent's `.tool(...)` each.
    pub fn tools(&self) -> Tools {
        Tools {
            list_apis: ListApisTool::new(self),
            best_plans: BestPlansTool::new(self),
            search_plans: SearchPlansTool::new(self),
            provider: ProviderTool::new(self),
        }
    }

    /// The four tools as runtime-defined tools, for an agent's `.dynamic_tools(...)` or a tool server's.
    pub fn dynamic_tools(&self) -> Vec<DynamicTool> {
        tools::dynamic(self)
    }

    /// `datacircle_list_apis`: the APIs on the sheet, those whose name holds the most of `query`'s words first.
    pub async fn list_apis(&self, args: ListApisArgs) -> Result<Value, Error> {
        logic::list_apis(&self.client, args).await
    }

    /// `datacircle_best_plans`: an API's plans, best first.
    pub async fn best_plans(&self, args: BestPlansArgs) -> Result<Value, Error> {
        logic::best_plans(&self.client, args).await
    }

    /// `datacircle_search_plans`: the plans of every API or one, by provider or plan name.
    pub async fn search_plans(&self, args: SearchPlansArgs) -> Result<Value, Error> {
        logic::search_plans(&self.client, args).await
    }

    /// `datacircle_provider`: the APIs one provider sells and its rank on each, its best rank first.
    pub async fn provider(&self, args: ProviderArgs) -> Result<Value, Error> {
        logic::provider(&self.client, args).await
    }
}

/// Builds a [`Datacircle`]: where it calls and how long a call may take.
#[derive(Debug, Default)]
pub struct DatacircleBuilder {
    base_url: Option<String>,
    timeout: Option<Duration>,
    http: Option<reqwest::Client>,
}

impl DatacircleBuilder {
    /// The API's address, [`BASE_URL`] when left out.
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    /// How long one call may take, 30 s when left out. A 429 is waited for once on top of it, as its Retry-After
    /// says, a minute at most.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// An HTTP client of the app's own (its proxy, its TLS): its own timeout then holds, [`Self::timeout`] none.
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    /// The [`Datacircle`] these settings make.
    pub fn build(self) -> Datacircle {
        let base = self
            .base_url
            .unwrap_or_else(|| BASE_URL.to_owned())
            .trim_end_matches('/')
            .to_owned();
        let http = self.http.unwrap_or_else(|| {
            reqwest::Client::builder()
                .timeout(self.timeout.unwrap_or(Duration::from_secs(30)))
                .build()
                .unwrap_or_default()
        });
        Datacircle {
            client: Arc::new(client::Client::new(base, http)),
        }
    }
}
