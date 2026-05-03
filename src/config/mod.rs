pub mod file;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub api_base_url: String,
    pub api_key: String,
    pub model: String,
    pub max_react_steps: usize,
    pub max_context_messages: usize,
    pub temperature: f32,
    pub timeout: u64,
    pub max_retries: u32,
    pub tool_timeout: u64,
    pub max_loop_repeats: usize,
    pub context_token_budget: usize,
    pub image_api_base_url: String,
    pub image_api_key: String,
    pub image_model: String,
    pub image_size: String,
    pub xhs_output_dir: String,
    pub database_url: String,
    pub verbose: bool,
    pub debug: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "gpt-4o".into(),
            max_react_steps: 10,
            max_context_messages: 20,
            temperature: 0.7,
            timeout: 60,
            max_retries: 3,
            tool_timeout: 30,
            max_loop_repeats: 3,
            context_token_budget: 4000,
            image_api_base_url: String::new(),
            image_api_key: String::new(),
            image_model: "dall-e-3".into(),
            image_size: "1024x1024".into(),
            xhs_output_dir: "./xhs_output".into(),
            database_url: "agent.db".into(),
            verbose: false,
            debug: false,
        }
    }
}

impl Config {
    pub fn from_env() -> crate::error::Result<Self> {
        let mut cfg = Self::default();

        if let Ok(v) = std::env::var("AGENT_API_BASE_URL") {
            cfg.api_base_url = v.trim_end_matches('/').to_string();
        }
        if let Ok(v) = std::env::var("AGENT_API_KEY") {
            cfg.api_key = v;
        }
        if let Ok(v) = std::env::var("AGENT_MODEL") {
            cfg.model = v;
        }
        if let Ok(v) = std::env::var("AGENT_MAX_REACT_STEPS") {
            cfg.max_react_steps = v.parse().unwrap_or(10);
        }
        if let Ok(v) = std::env::var("AGENT_MAX_CONTEXT_MESSAGES") {
            cfg.max_context_messages = v.parse().unwrap_or(20);
        }
        if let Ok(v) = std::env::var("AGENT_TEMPERATURE") {
            cfg.temperature = v.parse().unwrap_or(0.7);
        }
        if let Ok(v) = std::env::var("AGENT_TIMEOUT") {
            cfg.timeout = v.parse().unwrap_or(60);
        }
        if let Ok(v) = std::env::var("AGENT_MAX_RETRIES") {
            cfg.max_retries = v.parse().unwrap_or(3);
        }
        if let Ok(v) = std::env::var("AGENT_TOOL_TIMEOUT") {
            cfg.tool_timeout = v.parse().unwrap_or(30);
        }
        if let Ok(v) = std::env::var("AGENT_MAX_LOOP_REPEATS") {
            cfg.max_loop_repeats = v.parse().unwrap_or(3);
        }
        if let Ok(v) = std::env::var("AGENT_CONTEXT_TOKEN_BUDGET") {
            cfg.context_token_budget = v.parse().unwrap_or(4000);
        }
        if let Ok(v) = std::env::var("AGENT_IMAGE_API_BASE_URL") {
            cfg.image_api_base_url = v.trim_end_matches('/').to_string();
        }
        if let Ok(v) = std::env::var("AGENT_IMAGE_API_KEY") {
            cfg.image_api_key = v;
        }
        if let Ok(v) = std::env::var("AGENT_IMAGE_MODEL") {
            cfg.image_model = v;
        }
        if let Ok(v) = std::env::var("AGENT_IMAGE_SIZE") {
            cfg.image_size = v;
        }
        if let Ok(v) = std::env::var("AGENT_XHS_OUTPUT_DIR") {
            cfg.xhs_output_dir = v;
        }
        if let Ok(v) = std::env::var("AGENT_DATABASE_URL") {
            cfg.database_url = v;
        }
        if let Ok(v) = std::env::var("AGENT_VERBOSE") {
            cfg.verbose = ["1", "true", "yes"].contains(&v.to_lowercase().as_str());
        }
        if let Ok(v) = std::env::var("AGENT_DEBUG") {
            cfg.debug = ["1", "true", "yes"].contains(&v.to_lowercase().as_str());
        }

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn effective_image_base_url(&self) -> &str {
        if self.image_api_base_url.is_empty() {
            &self.api_base_url
        } else {
            &self.image_api_base_url
        }
    }

    pub fn effective_image_api_key(&self) -> &str {
        if self.image_api_key.is_empty() {
            &self.api_key
        } else {
            &self.image_api_key
        }
    }

    fn validate(&self) -> crate::error::Result<()> {
        let mut errors = Vec::new();

        if self.api_key.is_empty() {
            errors.push("AGENT_API_KEY is not set".to_string());
        }
        if !(0.0..=2.0).contains(&self.temperature) {
            errors.push(format!("temperature should be in [0, 2], got {}", self.temperature));
        }
        if self.max_react_steps < 1 {
            errors.push(format!("max_react_steps should be >= 1, got {}", self.max_react_steps));
        }
        if self.max_context_messages < 4 {
            errors.push(format!("max_context_messages should be >= 4, got {}", self.max_context_messages));
        }

        if !errors.is_empty() {
            return Err(crate::error::AgentError::Config(
                format!("Config validation failed:\n{}", errors.iter().map(|e| format!("  - {e}")).collect::<Vec<_>>().join("\n")),
            ));
        }
        Ok(())
    }
}

pub mod setup;
