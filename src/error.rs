use rig_core::tool::{ToolExecutionError, ToolOutput};
use serde_json::json;

/// A call that gave no data. Its words are what the model reads, as `{"error": ...}`: the API's own, or what to send
/// instead, so that it can call again.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Arguments no call can take, like an empty slug: what to send instead.
    #[error("{0}")]
    Advice(String),
    /// A 4xx answer, with the API's words, and what to send instead where the tool knows it.
    #[error("{message}")]
    Api {
        /// Its HTTP status.
        status: u16,
        /// Its words.
        message: String,
    },
    /// Another answer than 200 or a 4xx.
    #[error("Datacircle's API answered {0}: try again later")]
    Status(u16),
    /// No answer in time.
    #[error("Datacircle's API did not answer in time: try again later")]
    Timeout,
    /// The API could not be reached.
    #[error("Datacircle's API could not be reached: {0}")]
    Network(String),
    /// An answer that is no JSON of the API's.
    #[error("Datacircle's API answered no JSON: {0}")]
    Decode(String),
}

impl Error {
    pub(crate) fn from_reqwest(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Network(error.without_url().to_string())
        }
    }

    /// The error as Rig hands it on: its kind for the host's policies, its words for the model.
    pub(crate) fn into_tool_error(self) -> ToolExecutionError {
        let message = self.to_string();
        let error = match &self {
            Self::Advice(_) => ToolExecutionError::invalid_args(message.clone()),
            Self::Api { status: 404, .. } => ToolExecutionError::not_found(message.clone()),
            Self::Api { status: 429, .. } => ToolExecutionError::rate_limited(message.clone()),
            Self::Api { status, .. } => ToolExecutionError::invalid_args(message.clone()).with_http_status(*status),
            Self::Status(status) => ToolExecutionError::provider(message.clone())
                .with_http_status(*status)
                .with_retryable(*status >= 500),
            Self::Timeout => ToolExecutionError::timeout(message.clone()),
            Self::Network(_) => ToolExecutionError::network(message.clone()),
            Self::Decode(_) => ToolExecutionError::provider(message.clone()).with_retryable(false),
        };
        error
            .with_model_output(ToolOutput::json(json!({ "error": message })))
            .with_source(self)
    }
}
