use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tracing::{debug, info, warn, error};

use crate::core::agent::Agent;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatConfig {
    pub enabled: bool,
    pub interval_minutes: u64,
    pub prompt: String,
    pub target_platform: Option<String>,
    pub target_chat_id: Option<String>,
}

impl Default for HeartbeatConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 60,
            prompt: "生成一份简要的状态报告：检查是否有未完成的任务、待处理的提醒、或者需要关注的事项。".to_string(),
            target_platform: None,
            target_chat_id: None,
        }
    }
}

pub struct HeartbeatService {
    config: HeartbeatConfig,
    agent: Arc<Mutex<Agent>>,
    running: Arc<Mutex<bool>>,
}

impl HeartbeatService {
    pub fn new(config: HeartbeatConfig, agent: Arc<Mutex<Agent>>) -> Self {
        Self {
            config,
            agent,
            running: Arc::new(Mutex::new(false)),
        }
    }

    pub fn from_env(agent: Arc<Mutex<Agent>>) -> Self {
        let config = HeartbeatConfig {
            enabled: std::env::var("AGENT_HEARTBEAT_ENABLED")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(false),
            interval_minutes: std::env::var("AGENT_HEARTBEAT_INTERVAL")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(60),
            prompt: std::env::var("AGENT_HEARTBEAT_PROMPT")
                .unwrap_or_else(|_| HeartbeatConfig::default().prompt),
            target_platform: std::env::var("AGENT_HEARTBEAT_PLATFORM").ok(),
            target_chat_id: std::env::var("AGENT_HEARTBEAT_CHAT_ID").ok(),
        };
        Self::new(config, agent)
    }

    pub async fn start(&self) {
        if !self.config.enabled {
            debug!("[heartbeat] Disabled, not starting");
            return;
        }

        let mut running = self.running.lock().await;
        if *running {
            return;
        }
        *running = true;
        drop(running);

        let interval = Duration::from_secs(self.config.interval_minutes * 60);
        let prompt = self.config.prompt.clone();
        let agent = self.agent.clone();
        let running_flag = self.running.clone();

        info!("[heartbeat] Starting with interval {}min", self.config.interval_minutes);

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.tick().await; // First tick is immediate

            loop {
                ticker.tick().await;

                if !*running_flag.lock().await {
                    info!("[heartbeat] Stopped");
                    break;
                }

                info!("[heartbeat] Triggering heartbeat");
                let mut ag = agent.lock().await;
                match ag.run(&prompt).await {
                    answer => {
                        debug!("[heartbeat] Response: {} chars", answer.len());
                        // In a full implementation, this would send the response
                        // to the configured platform/chat_id via the gateway
                    }
                }
            }
        });
    }

    pub async fn stop(&self) {
        let mut running = self.running.lock().await;
        *running = false;
        info!("[heartbeat] Stopping");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_disabled() {
        let config = HeartbeatConfig::default();
        assert!(!config.enabled);
    }

    #[test]
    fn default_config_values() {
        let config = HeartbeatConfig::default();
        assert_eq!(config.interval_minutes, 60);
        assert!(!config.prompt.is_empty());
        assert!(config.target_platform.is_none());
        assert!(config.target_chat_id.is_none());
    }

    #[test]
    fn config_custom_values() {
        let config = HeartbeatConfig {
            enabled: true,
            interval_minutes: 30,
            prompt: "custom prompt".to_string(),
            target_platform: Some("dingtalk".to_string()),
            target_chat_id: Some("chat_123".to_string()),
        };
        assert!(config.enabled);
        assert_eq!(config.interval_minutes, 30);
        assert_eq!(config.prompt, "custom prompt");
        assert_eq!(config.target_platform.as_deref(), Some("dingtalk"));
        assert_eq!(config.target_chat_id.as_deref(), Some("chat_123"));
    }
}
