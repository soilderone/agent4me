use thiserror::Error;

#[derive(Error, Debug)]
pub enum AgentError {
    #[error("LLM error: {0}")]
    Llm(String),

    #[error("Tool '{name}' execution failed: {reason}")]
    Tool { name: String, reason: String },

    #[error("Tool '{name}' timed out after {timeout}s")]
    ToolTimeout { name: String, timeout: u64 },

    #[error("Tool '{0}' not found")]
    ToolNotFound(String),

    #[error("Guardrails blocked tool '{name}': {reason}")]
    Guardrails { name: String, reason: String },

    #[error("Loop detected: tool '{name}' repeated {count} times")]
    LoopDetected { name: String, count: usize },

    #[error("Config error: {0}")]
    Config(String),

    #[error("Storage error: {0}")]
    Storage(String),

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("MCP error: {0}")]
    Mcp(String),

    #[error("Gateway error: {0}")]
    Gateway(String),

    #[error("Skill error: {0}")]
    Skill(String),

    #[error("Plugin error: {0}")]
    Plugin(String),

    #[error("Rate limited, retry after {retry_after}s")]
    RateLimited { retry_after: u64 },

    #[error("Timeout: {0}")]
    Timeout(String),

    #[error("Operation cancelled")]
    Cancelled,

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, AgentError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_formats_correctly() {
        let err = AgentError::Llm("timeout".to_string());
        assert_eq!(format!("{err}"), "LLM error: timeout");

        let err = AgentError::Tool {
            name: "calc".to_string(),
            reason: "overflow".to_string(),
        };
        assert!(format!("{err}").contains("calc"));
        assert!(format!("{err}").contains("overflow"));

        let err = AgentError::RateLimited { retry_after: 30 };
        assert!(format!("{err}").contains("30"));
    }

    #[test]
    fn from_io_error() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file missing");
        let err: AgentError = io_err.into();
        assert!(matches!(err, AgentError::Io(_)));
        assert!(format!("{err}").contains("file missing"));
    }

    #[test]
    fn from_json_error() {
        let json_err = serde_json::from_str::<i32>("not a number").unwrap_err();
        let err: AgentError = json_err.into();
        assert!(matches!(err, AgentError::Json(_)));
    }

    #[test]
    fn other_variant_for_chaining() {
        fn inner() -> std::result::Result<(), AgentError> {
            Err(AgentError::Config("bad value".to_string()))
        }
        fn outer() -> std::result::Result<(), AgentError> {
            inner().map_err(|e| AgentError::Other(format!("wrapper: {e}")))?;
            Ok(())
        }
        let err = outer().unwrap_err();
        assert!(format!("{err}").contains("wrapper:"));
        assert!(format!("{err}").contains("bad value"));
    }
}
