//! The four tools as Rig takes them: typed [`Tool`]s, and the same as [`DynamicTool`]s.

use std::{future::Future, pin::Pin, sync::Arc};

use rig_core::{
    completion::ToolAnnotations,
    message::ToolName,
    tool::{DynamicTool, Tool, ToolContext, ToolExecutionError, ToolOutput},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{BestPlansArgs, Datacircle, Error, ListApisArgs, ProviderArgs, SearchPlansArgs};

pub(crate) const LIST_APIS: &str = "datacircle_list_apis";
pub(crate) const BEST_PLANS: &str = "datacircle_best_plans";
pub(crate) const SEARCH_PLANS: &str = "datacircle_search_plans";
pub(crate) const PROVIDER: &str = "datacircle_provider";

const LIST_APIS_ABOUT: &str = "Lists the GTM APIs on Datacircle's sheet (https://datacircle.dev), with each API's slug, how many plans and providers it has and its best plan. Call it for an API's slug you don't know: datacircle_best_plans takes a slug, like email-finder. A provider's plans are in datacircle_search_plans and datacircle_provider.";
const BEST_PLANS_ABOUT: &str = "Gives an API's plans best first by their score out of 100 on Datacircle's benchmark (https://datacircle.dev), each with its rank, provider, plan, $ per 1,000 calls and its page. perThousand is a plan's price of 1,000 items in dollars, pay the plan's whole price in its currency.";
const SEARCH_PLANS_ABOUT: &str = "Searches every plan on Datacircle's sheet (https://datacircle.dev), or one API's, by provider or plan name, sorted by score, provider or price. Gives how many were found and up to limit of them. perThousand is a plan's price of 1,000 items in dollars, pay the plan's whole price in its currency.";
const PROVIDER_ABOUT: &str = "Gives the APIs one provider sells and its rank on each on Datacircle's benchmark (https://datacircle.dev), with its best plan there, its best rank first. total counts the APIs it sells, ranked those where it has a rank (its place among the API's providers, 1 the best).";

fn text(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

fn count(low: i64, high: Option<i64>, about: &str) -> Value {
    let mut field = json!({ "type": "integer", "minimum": low, "description": about });
    if let Some(high) = high {
        field["maximum"] = json!(high);
    }
    field
}

fn parameters(name: &str) -> Value {
    let (properties, required) = match name {
        LIST_APIS => (
            json!({
                "query": text("Words of the API's name or slug, like email or linkedin profile: the APIs that hold the most of them come first. The sheet's order when left out"),
                "limit": count(1, Some(200), "How many APIs to give, 1 to 200. 10 when left out: the sheet has about 150"),
            }),
            vec![],
        ),
        BEST_PLANS => (
            json!({
                "slug": text("The API's slug, like email-finder or linkedin-profile, as datacircle_list_apis gives it"),
                "limit": count(1, Some(50), "How many plans to give, 1 to 50. 10 when left out"),
            }),
            vec!["slug"],
        ),
        SEARCH_PLANS => (
            json!({
                "api": text("Only this API's plans: its name or slug, like email-finder. A provider's name goes in query, never here. Every API when left out"),
                "query": text("Words that must all appear in the provider's or plan's name, like bright data"),
                "sort": {
                    "type": "string",
                    "enum": ["score", "provider", "price"],
                    "description": "score (best first, the default), provider (A to Z) or price ($ per 1,000, lowest first)",
                },
                "limit": count(1, Some(50), "How many plans to give, 1 to 50. 10 when left out"),
                "offset": count(0, None, "How many found plans to skip first. 0 when left out"),
            }),
            vec![],
        ),
        _ => (
            json!({
                "slug": text("The provider's slug, like bright-data, or its name, like Bright Data: the name is made a slug"),
                "limit": count(1, Some(200), "How many of its APIs to give, its best rank first, 1 to 200. 10 when left out"),
            }),
            vec!["slug"],
        ),
    };
    let mut schema = json!({ "type": "object", "properties": properties });
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    schema
}

fn annotations(title: &str) -> ToolAnnotations {
    ToolAnnotations::default()
        .with_title(title)
        .with_read_only(true)
        .with_open_world(true)
}

macro_rules! datacircle_tool {
    ($(#[$doc:meta])* $tool:ident, $name:expr, $about:expr, $title:expr, $args:ty, $call:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug)]
        pub struct $tool {
            datacircle: Datacircle,
        }

        impl $tool {
            /// The tool, calling where `datacircle` does.
            pub fn new(datacircle: &Datacircle) -> Self {
                Self { datacircle: datacircle.clone() }
            }
        }

        impl Default for $tool {
            fn default() -> Self {
                Self::new(&Datacircle::new())
            }
        }

        impl Tool for $tool {
            const NAME: &'static str = $name;
            type Args = $args;
            type Output = Value;
            type Error = Error;

            fn description(&self) -> String {
                $about.to_owned()
            }

            fn parameters(&self) -> Value {
                parameters($name)
            }

            fn annotations(&self) -> ToolAnnotations {
                annotations($title)
            }

            fn map_error(&self, error: Error) -> ToolExecutionError {
                error.into_tool_error()
            }

            async fn call(&self, _context: &mut ToolContext, args: $args) -> Result<Value, Error> {
                self.datacircle.$call(args).await
            }
        }
    };
}

datacircle_tool!(
    /// `datacircle_list_apis`: the GTM APIs on the sheet, each with its slug, how many plans and providers it has and
    /// its best plan (`GET /apis`).
    ListApisTool,
    LIST_APIS,
    LIST_APIS_ABOUT,
    "List the GTM APIs",
    ListApisArgs,
    list_apis
);
datacircle_tool!(
    /// `datacircle_best_plans`: an API's plans, best first by score, each with its rank, price and page
    /// (`GET /apis/{slug}/best`).
    BestPlansTool,
    BEST_PLANS,
    BEST_PLANS_ABOUT,
    "Best plans of a GTM API",
    BestPlansArgs,
    best_plans
);
datacircle_tool!(
    /// `datacircle_search_plans`: every plan, or an API's, by provider or plan name, by score, provider or price
    /// (`GET /plans`).
    SearchPlansTool,
    SEARCH_PLANS,
    SEARCH_PLANS_ABOUT,
    "Search GTM API plans",
    SearchPlansArgs,
    search_plans
);
datacircle_tool!(
    /// `datacircle_provider`: the APIs one provider sells and its rank on each, its best rank first
    /// (`GET /providers/{slug}?plans=best`).
    ProviderTool,
    PROVIDER,
    PROVIDER_ABOUT,
    "A GTM API provider's ranks",
    ProviderArgs,
    provider
);

/// The four typed tools, from [`Datacircle::tools`].
#[derive(Clone, Debug)]
pub struct Tools {
    /// `datacircle_list_apis`.
    pub list_apis: ListApisTool,
    /// `datacircle_best_plans`.
    pub best_plans: BestPlansTool,
    /// `datacircle_search_plans`.
    pub search_plans: SearchPlansTool,
    /// `datacircle_provider`.
    pub provider: ProviderTool,
}

type Answer = Pin<Box<dyn Future<Output = Result<ToolOutput, ToolExecutionError>> + Send>>;

/// One runtime-defined tool on a call of `datacircle`: its arguments decoded as the typed tool's are.
fn dynamic_one<A, F, Fut>(
    datacircle: &Datacircle,
    name: &'static str,
    about: &str,
    title: &str,
    call: F,
) -> Option<DynamicTool>
where
    A: DeserializeOwned + Send + 'static,
    F: Fn(Datacircle, A) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, Error>> + Send + 'static,
{
    let datacircle = datacircle.clone();
    let call = Arc::new(call);
    let tool = DynamicTool::new(
        ToolName::new(name).ok()?,
        about,
        parameters(name),
        move |arguments: Value| -> Answer {
            let datacircle = datacircle.clone();
            let call = Arc::clone(&call);
            Box::pin(async move {
                // A model that sends no arguments sends null: no argument at all.
                let arguments = if arguments.is_null() { json!({}) } else { arguments };
                let args: A = serde_json::from_value(arguments).map_err(|error| {
                    let words = format!("The arguments are no JSON object of {name}'s parameters: {error}");
                    ToolExecutionError::invalid_args(words.clone())
                        .with_model_output(ToolOutput::json(json!({ "error": words })))
                })?;
                call(datacircle, args)
                    .await
                    .map(ToolOutput::json)
                    .map_err(Error::into_tool_error)
            })
        },
    );
    Some(tool.with_annotations(annotations(title)))
}

pub(crate) fn dynamic(datacircle: &Datacircle) -> Vec<DynamicTool> {
    [
        dynamic_one(
            datacircle,
            LIST_APIS,
            LIST_APIS_ABOUT,
            "List the GTM APIs",
            |d, a: ListApisArgs| async move { d.list_apis(a).await },
        ),
        dynamic_one(
            datacircle,
            BEST_PLANS,
            BEST_PLANS_ABOUT,
            "Best plans of a GTM API",
            |d, a: BestPlansArgs| async move { d.best_plans(a).await },
        ),
        dynamic_one(
            datacircle,
            SEARCH_PLANS,
            SEARCH_PLANS_ABOUT,
            "Search GTM API plans",
            |d, a: SearchPlansArgs| async move { d.search_plans(a).await },
        ),
        dynamic_one(
            datacircle,
            PROVIDER,
            PROVIDER_ABOUT,
            "A GTM API provider's ranks",
            |d, a: ProviderArgs| async move { d.provider(a).await },
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}
