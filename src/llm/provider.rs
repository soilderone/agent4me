use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tracing::debug;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiMode {
    OpenAI,
    Anthropic,
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub api_mode: ApiMode,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Debug, Clone)]
pub struct ProviderRegistry {
    providers: HashMap<String, ProviderEntry>,
    default_provider: String,
}

#[derive(Debug, Clone)]
struct ProviderEntry {
    api_mode: ApiMode,
    base_url: String,
    key_env: String,
    model_prefix: Option<String>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        let mut providers = HashMap::new();

        providers.insert(
            "openai".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://api.openai.com/v1".into(),
                key_env: "AGENT_API_KEY".into(),
                model_prefix: None,
            },
        );

        providers.insert(
            "anthropic".into(),
            ProviderEntry {
                api_mode: ApiMode::Anthropic,
                base_url: "https://api.anthropic.com/v1".into(),
                key_env: "ANTHROPIC_API_KEY".into(),
                model_prefix: Some("claude".into()),
            },
        );

        providers.insert(
            "openrouter".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://openrouter.ai/api/v1".into(),
                key_env: "OPENROUTER_API_KEY".into(),
                model_prefix: None,
            },
        );

        providers.insert(
            "deepseek".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://api.deepseek.com/v1".into(),
                key_env: "DEEPSEEK_API_KEY".into(),
                model_prefix: Some("deepseek".into()),
            },
        );

        providers.insert(
            "zhipu".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://open.bigmodel.cn/api/paas/v4".into(),
                key_env: "ZHIPU_API_KEY".into(),
                model_prefix: Some("glm".into()),
            },
        );

        providers.insert(
            "moonshot".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://api.moonshot.cn/v1".into(),
                key_env: "MOONSHOT_API_KEY".into(),
                model_prefix: Some("moonshot".into()),
            },
        );

        providers.insert(
            "gemini".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                key_env: "GEMINI_API_KEY".into(),
                model_prefix: Some("gemini".into()),
            },
        );

        providers.insert(
            "custom".into(),
            ProviderEntry {
                api_mode: ApiMode::OpenAI,
                base_url: String::new(),
                key_env: "AGENT_API_KEY".into(),
                model_prefix: None,
            },
        );

        let default_provider = std::env::var("AGENT_PROVIDER")
            .unwrap_or_else(|_| "openai".into());

        Self {
            providers,
            default_provider,
        }
    }

    pub fn resolve(&self, model: &str) -> ProviderConfig {
        let provider_name = self.detect_provider(model);
        let entry = self.providers.get(&provider_name);

        match entry {
            Some(e) => {
                let api_key = std::env::var(&e.key_env)
                    .or_else(|_| std::env::var("AGENT_API_KEY".into()))
                    .unwrap_or_default();

                let base_url = if e.base_url.is_empty() {
                    std::env::var("AGENT_API_BASE_URL")
                        .unwrap_or_else(|_| "https://api.openai.com/v1".into())
                } else {
                    e.base_url.clone()
                };

                debug!(
                    "Resolved model '{}' -> provider '{}' (mode={:?})",
                    model, provider_name, e.api_mode
                );

                ProviderConfig {
                    api_mode: e.api_mode,
                    api_key,
                    base_url,
                    model: model.to_string(),
                }
            }
            None => {
                let api_key = std::env::var("AGENT_API_KEY").unwrap_or_default();
                let base_url =
                    std::env::var("AGENT_API_BASE_URL").unwrap_or_else(|_| "https://api.openai.com/v1".into());

                debug!(
                    "Unknown provider for model '{}', falling back to OpenAI-compatible",
                    model
                );

                ProviderConfig {
                    api_mode: ApiMode::OpenAI,
                    api_key,
                    base_url,
                    model: model.to_string(),
                }
            }
        }
    }

    fn detect_provider(&self, model: &str) -> String {
        let lower = model.to_lowercase();

        if let Ok(explicit) = std::env::var("AGENT_PROVIDER") {
            if !explicit.is_empty() {
                return explicit;
            }
        }

        if lower.starts_with("claude") || lower.contains("anthropic") {
            return "anthropic".into();
        }
        if lower.starts_with("gpt") || lower.starts_with("o1") || lower.starts_with("o3")
            || lower.starts_with("o4") || lower.contains("openai")
        {
            return "openai".into();
        }
        if lower.contains("deepseek") {
            return "deepseek".into();
        }
        if lower.starts_with("glm") || lower.contains("zhipu") {
            return "zhipu".into();
        }
        if lower.contains("moonshot") || lower.contains("kimi") {
            return "moonshot".into();
        }
        if lower.starts_with("gemini") || lower.contains("google") {
            return "gemini".into();
        }

        self.default_provider.clone()
    }

    pub fn list_providers(&self) -> Vec<ProviderInfo> {
        self.providers
            .iter()
            .map(|(name, entry)| ProviderInfo {
                name: name.clone(),
                api_mode: entry.api_mode,
                base_url: entry.base_url.clone(),
                key_env: entry.key_env.clone(),
            })
            .collect()
    }
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderInfo {
    pub name: String,
    pub api_mode: ApiMode,
    pub base_url: String,
    pub key_env: String,
}

impl std::fmt::Display for ApiMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiMode::OpenAI => write!(f, "openai"),
            ApiMode::Anthropic => write!(f, "anthropic"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_claude() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("claude-sonnet-4-20250514"), "anthropic");
        assert_eq!(reg.detect_provider("claude-3.5-haiku"), "anthropic");
    }

    #[test]
    fn detect_gpt() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("gpt-4o"), "openai");
        assert_eq!(reg.detect_provider("gpt-3.5-turbo"), "openai");
    }

    #[test]
    fn detect_deepseek() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("deepseek-chat"), "deepseek");
        assert_eq!(reg.detect_provider("deepseek-coder"), "deepseek");
    }

    #[test]
    fn detect_glm() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("glm-4"), "zhipu");
        assert_eq!(reg.detect_provider("glm-4-flash"), "zhipu");
    }

    #[test]
    fn detect_gemini() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("gemini-pro"), "gemini");
        assert_eq!(reg.detect_provider("gemini-2.0-flash"), "gemini");
    }

    #[test]
    fn detect_moonshot() {
        let reg = ProviderRegistry::new();
        assert_eq!(reg.detect_provider("moonshot-v1"), "moonshot");
    }

    #[test]
    fn resolve_returns_config() {
        let reg = ProviderRegistry::new();
        let config = reg.resolve("gpt-4o");
        assert_eq!(config.model, "gpt-4o");
        assert_eq!(config.api_mode, ApiMode::OpenAI);
    }

    #[test]
    fn resolve_claude_anthropic_mode() {
        let reg = ProviderRegistry::new();
        let config = reg.resolve("claude-sonnet-4-20250514");
        assert_eq!(config.api_mode, ApiMode::Anthropic);
    }

    #[test]
    fn list_providers_not_empty() {
        let reg = ProviderRegistry::new();
        let list = reg.list_providers();
        assert!(!list.is_empty());
        assert!(list.iter().any(|p| p.name == "openai"));
        assert!(list.iter().any(|p| p.name == "anthropic"));
    }
}
