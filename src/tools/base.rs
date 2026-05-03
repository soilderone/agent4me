use async_trait::async_trait;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Auto,
    Confirm,
    Deny,
}

impl std::fmt::Display for Permission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Permission::Auto => write!(f, "auto"),
            Permission::Confirm => write!(f, "confirm"),
            Permission::Deny => write!(f, "deny"),
        }
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters(&self) -> Value;
    async fn run(&self, args: Value) -> crate::error::Result<String>;

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "read"
    }

    fn validate_args(&self, args: &Value) -> Vec<String> {
        let schema = self.parameters();
        let required = schema.get("required").and_then(|r| r.as_array());
        let mut errors = Vec::new();

        if let Some(req) = required {
            for param in req {
                if let Some(name) = param.as_str() {
                    if args.get(name).is_none_or(|v| v.is_null()) {
                        errors.push(format!("Missing required parameter: {name}"));
                    }
                }
            }
        }

        errors
    }
}
