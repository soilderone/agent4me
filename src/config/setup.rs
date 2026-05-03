use std::io::Write;

use crate::config::Config;
use crate::error::Result;

const PROVIDERS: &[(&str, &str, &str)] = &[
    ("OpenAI",          "gpt-4o",                    "https://api.openai.com/v1"),
    ("Anthropic",       "claude-sonnet-4-20250514",  "https://api.anthropic.com/v1"),
    ("DeepSeek",        "deepseek-chat",             "https://api.deepseek.com/v1"),
    ("智谱 (GLM)",      "glm-4-plus",                "https://open.bigmodel.cn/api/paas/v4"),
    ("Moonshot (Kimi)", "moonshot-v1-8k",            "https://api.moonshot.cn/v1"),
    ("OpenRouter",      "openai/gpt-4o",             "https://openrouter.ai/api/v1"),
    ("Gemini",          "gemini-2.0-flash",          "https://generativelanguage.googleapis.com/v1beta/openai"),
    ("Custom / 自定义", "",                           ""),
];

const MODELS: &[(&str, &[&str])] = &[
    ("OpenAI",     &["gpt-4o", "gpt-4o-mini", "gpt-4-turbo", "o1", "o3-mini"]),
    ("Anthropic",  &["claude-sonnet-4-20250514", "claude-haiku-4-20250514", "claude-3.5-sonnet-20241022"]),
    ("DeepSeek",   &["deepseek-chat", "deepseek-reasoner"]),
    ("智谱 (GLM)", &["glm-4-plus", "glm-4-flash", "glm-4-long", "glm-4-air"]),
    ("Moonshot",   &["moonshot-v1-8k", "moonshot-v1-32k", "moonshot-v1-128k"]),
    ("OpenRouter", &["openai/gpt-4o", "anthropic/claude-sonnet-4-20250514", "google/gemini-2.0-flash", "deepseek/deepseek-chat"]),
    ("Gemini",     &["gemini-2.0-flash", "gemini-2.0-pro"]),
];

const TEMPERATURES: &[(&str, f32)] = &[
    ("0.0  — 确定性 (代码/数学)", 0.0),
    ("0.3  — 低随机 (分析/摘要)", 0.3),
    ("0.7  — 平衡 (通用对话)", 0.7),
    ("1.0  — 创造性 (写作/头脑风暴)", 1.0),
];

const MAX_STEPS: &[(&str, usize)] = &[
    ("5   — 快速响应", 5),
    ("10  — 标准", 10),
    ("20  — 深度推理", 20),
    ("50  — 复杂任务", 50),
];

pub fn run_interactive_setup() -> Result<Config> {
    println!();
    println!("╔══════════════════════════════════════════════╗");
    println!("║        Agent-RS 交互式配置向导               ║");
    println!("╚══════════════════════════════════════════════╝");
    println!();

    let provider_names: Vec<&str> = PROVIDERS.iter().map(|(n, _, _)| *n).collect();
    let provider_idx = match inquire::Select::new("▸ 选择 AI 提供商:", provider_names)
        .with_help_message("↑↓ 选择, Enter 确认")
        .prompt()
    {
        Ok(idx) => idx,
        Err(_) => return Err(crate::error::AgentError::Other("用户取消".into())),
    };

    let (provider_name, default_model, default_base_url) = PROVIDERS[provider_idx];

    let model = select_model(provider_name, default_model)?;

    let base_url = if default_base_url.is_empty() {
        inquire::Text::new("▸ API Base URL:")
            .with_default("https://api.openai.com/v1")
            .prompt()
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string()
    } else {
        let custom = inquire::Text::new("▸ API Base URL (留空使用默认):")
            .with_default(default_base_url)
            .prompt()
            .unwrap_or_default();
        if custom.trim().is_empty() {
            default_base_url.to_string()
        } else {
            custom.trim_end_matches('/').to_string()
        }
    };

    let api_key = match inquire::Password::new("▸ API Key:")
        .with_help_message("输入时不会显示字符")
        .without_confirmation()
        .prompt()
    {
        Ok(k) => k,
        Err(_) => return Err(crate::error::AgentError::Other("用户取消".into())),
    };

    if api_key.is_empty() {
        return Err(crate::error::AgentError::Other("API Key 不能为空".into()));
    }

    let temp_labels: Vec<String> = TEMPERATURES.iter().map(|(l, _)| l.to_string()).collect();
    let temperature = match inquire::Select::new("▸ 选择温度 (Temperature):", temp_labels)
        .with_help_message("↑↓ 选择")
        .prompt()
    {
        Ok(choice) => TEMPERATURES.iter().find(|(l, _)| l == &choice).map(|(_, v)| *v).unwrap_or(0.7),
        Err(_) => 0.7,
    };

    let steps_labels: Vec<String> = MAX_STEPS.iter().map(|(l, _)| l.to_string()).collect();
    let max_steps = match inquire::Select::new("▸ 最大推理步数:", steps_labels)
        .with_help_message("↑↓ 选择")
        .prompt()
    {
        Ok(choice) => MAX_STEPS.iter().find(|(l, _)| l == &choice).map(|(_, v)| *v).unwrap_or(10),
        Err(_) => 10,
    };

    let config = Config {
        api_base_url: base_url,
        api_key,
        model,
        max_react_steps: max_steps,
        temperature,
        ..Config::default()
    };

    println!();
    println!("  ─────────────────────────────────────");
    println!("  配置摘要:");
    println!("    提供商:   {}", provider_name);
    println!("    模型:     {}", config.model);
    println!("    Base URL: {}", config.api_base_url);
    let key_display = if config.api_key.len() > 8 {
        format!("{}...{}", &config.api_key[..4], &config.api_key[config.api_key.len()-4..])
    } else {
        "***".to_string()
    };
    println!("    Key:      {}", key_display);
    println!("    温度:     {}", config.temperature);
    println!("    最大步数: {}", config.max_react_steps);
    println!("  ─────────────────────────────────────");

    if inquire::Confirm::new("  保存配置到 .env 文件?")
        .with_default(true)
        .prompt()
        .unwrap_or(false)
    {
        if let Err(e) = save_to_env_file(&config) {
            println!("  ⚠ 保存 .env 失败: {}", e);
        } else {
            println!("  ✓ 配置已保存到 .env 文件");
        }
    }

    println!();
    Ok(config)
}

fn select_model(provider: &str, default: &str) -> Result<String> {
    let models = MODELS.iter()
        .find(|(name, _)| provider.starts_with(name))
        .map(|(_, m)| *m)
        .unwrap_or(&[]);

    if models.is_empty() {
        return Ok(inquire::Text::new("▸ 输入模型名称:")
            .with_default(default)
            .prompt()
            .unwrap_or_else(|_| default.to_string()));
    }

    let model_list: Vec<String> = models.iter().map(|m| m.to_string()).collect();
    let mut options = model_list.clone();
    options.push("(自定义输入)".to_string());

    match inquire::Select::new("▸ 选择模型:", options)
        .with_help_message("↑↓ 选择")
        .prompt()
    {
        Ok(choice) => {
            if choice == "(自定义输入)" {
                Ok(inquire::Text::new("  模型名称:")
                    .with_default(default)
                    .prompt()
                    .unwrap_or_else(|_| default.to_string()))
            } else {
                Ok(choice)
            }
        }
        Err(_) => Ok(default.to_string()),
    }
}

fn save_to_env_file(config: &Config) -> std::io::Result<()> {
    let mut content = String::new();
    content.push_str("# Agent-RS Configuration\n");
    content.push_str("# Generated by interactive setup wizard\n\n");
    content.push_str(&format!("AGENT_API_KEY={}\n", config.api_key));
    content.push_str(&format!("AGENT_MODEL={}\n", config.model));
    content.push_str(&format!("AGENT_API_BASE_URL={}\n", config.api_base_url));
    content.push_str(&format!("AGENT_TEMPERATURE={}\n", config.temperature));
    content.push_str(&format!("AGENT_MAX_REACT_STEPS={}\n", config.max_react_steps));
    content.push_str(&format!("AGENT_MAX_CONTEXT_MESSAGES={}\n", config.max_context_messages));
    content.push_str(&format!("AGENT_TIMEOUT={}\n", config.timeout));
    content.push_str(&format!("AGENT_TOOL_TIMEOUT={}\n", config.tool_timeout));
    content.push_str(&format!("AGENT_DATABASE_URL={}\n", config.database_url));
    std::fs::write(".env", content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_list_not_empty() {
        assert!(!PROVIDERS.is_empty());
        assert_eq!(PROVIDERS.len(), 8);
    }

    #[test]
    fn models_for_each_provider() {
        for (name, _, _) in PROVIDERS {
            if *name != "Custom / 自定义" {
                let found = MODELS.iter().any(|(n, _)| n.starts_with(*name));
                assert!(found, "No models for: {}", name);
            }
        }
    }

    #[test]
    fn temperatures_not_empty() {
        assert!(!TEMPERATURES.is_empty());
    }

    #[test]
    fn max_steps_not_empty() {
        assert!(!MAX_STEPS.is_empty());
    }
}
