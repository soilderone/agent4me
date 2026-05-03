use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Default, Deserialize)]
pub struct AgentToml {
    pub agent: Option<AgentSection>,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentSection {
    pub model: Option<String>,
    pub temperature: Option<f32>,
    pub max_react_steps: Option<u32>,
    pub timeout: Option<u64>,
    pub tool_timeout: Option<u64>,
    pub max_context_messages: Option<usize>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub context_token_budget: Option<usize>,
    pub gateway: Option<GatewaySection>,
    pub terminal: Option<TerminalSection>,
    pub voice: Option<VoiceSection>,
}

#[derive(Debug, Default, Deserialize)]
pub struct GatewaySection {
    pub port: Option<u16>,
    pub secret: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct TerminalSection {
    pub backend: Option<String>,
    pub docker_image: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct VoiceSection {
    pub tts_provider: Option<String>,
    pub stt_provider: Option<String>,
}

impl AgentToml {
    pub fn load(path: &Path) -> Option<Self> {
        let content = std::fs::read_to_string(path).ok()?;
        toml::from_str(&content).ok()
    }

    pub fn discover() -> Option<Self> {
        for name in &["agent.toml", ".agent.toml", ".agent-rs/agent.toml"] {
            let path = Path::new(name);
            if path.exists() {
                if let Some(config) = Self::load(path) {
                    return Some(config);
                }
            }
        }
        if let Some(home) = dirs::home_dir() {
            let path = home.join(".agent-rs").join("agent.toml");
            if path.exists() {
                return Self::load(&path);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config() {
        let config = AgentToml::default();
        assert!(config.agent.is_none());
    }

    #[test]
    fn parse_minimal_toml() {
        let toml_str = r#"
[agent]
model = "gpt-4"
temperature = 0.7
max_react_steps = 10
"#;
        let config: AgentToml = toml::from_str(toml_str).unwrap();
        let agent = config.agent.unwrap();
        assert_eq!(agent.model.as_deref(), Some("gpt-4"));
        assert!((agent.temperature.unwrap() - 0.7).abs() < 0.01);
        assert_eq!(agent.max_react_steps, Some(10));
    }

    #[test]
    fn missing_file_returns_none() {
        let result = AgentToml::load(Path::new("/nonexistent/path/agent.toml"));
        assert!(result.is_none());
    }

    #[test]
    fn parse_full_config() {
        let toml_str = r#"
[agent]
model = "claude-3"
temperature = 0.5
timeout = 120
tool_timeout = 30
max_context_messages = 50
api_key = "sk-test"
base_url = "https://api.example.com"
context_token_budget = 8000

[agent.gateway]
port = 8080
secret = "mysecret"

[agent.terminal]
backend = "docker"
docker_image = "agent-runner:latest"

[agent.voice]
tts_provider = "openai"
stt_provider = "whisper"
"#;
        let config: AgentToml = toml::from_str(toml_str).unwrap();
        let agent = config.agent.unwrap();
        assert_eq!(agent.model.as_deref(), Some("claude-3"));
        assert_eq!(agent.timeout, Some(120));
        assert_eq!(agent.context_token_budget, Some(8000));

        let gw = agent.gateway.unwrap();
        assert_eq!(gw.port, Some(8080));
        assert_eq!(gw.secret.as_deref(), Some("mysecret"));

        let term = agent.terminal.unwrap();
        assert_eq!(term.backend.as_deref(), Some("docker"));

        let voice = agent.voice.unwrap();
        assert_eq!(voice.tts_provider.as_deref(), Some("openai"));
        assert_eq!(voice.stt_provider.as_deref(), Some("whisper"));
    }
}
