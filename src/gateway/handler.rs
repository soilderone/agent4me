use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};
use tracing::{error, info, warn};

use crate::core::agent::Agent;
use crate::gateway::message::{GatewayMessage, GatewayReply, ReplyType};

type SessionAgents = Arc<RwLock<HashMap<String, Arc<Mutex<Agent>>>>>;

pub struct GatewayHandler {
    agents: SessionAgents,
    agent_factory: Arc<dyn Fn() -> Agent + Send + Sync>,
}

impl GatewayHandler {
    pub fn new(factory: Arc<dyn Fn() -> Agent + Send + Sync>) -> Self {
        Self {
            agents: Arc::new(RwLock::new(HashMap::new())),
            agent_factory: factory,
        }
    }

    pub async fn handle(&self, msg: GatewayMessage) -> GatewayReply {
        let session_key = format!("{}:{}", msg.platform, msg.chat_id);

        info!(
            "[gateway] {} message from {} (chat={}, type={:?}): {}",
            msg.platform, msg.user_name, msg.chat_id, msg.chat_type,
            truncate(&msg.text, 80)
        );

        let agent = self.get_or_create_agent(&session_key).await;

        let reply_text = {
            let mut ag = agent.lock().await;
            ag.run(&msg.text).await
        };

        let reply_type = if reply_text.contains("##") || reply_text.contains("**") || reply_text.contains("```") {
            ReplyType::Markdown
        } else {
            ReplyType::Text
        };

        GatewayReply {
            chat_id: msg.chat_id.clone(),
            text: reply_text,
            msg_type: reply_type,
        }
    }

    async fn get_or_create_agent(&self, session_key: &str) -> Arc<Mutex<Agent>> {
        {
            let agents = self.agents.read().await;
            if let Some(agent) = agents.get(session_key) {
                return agent.clone();
            }
        }

        let mut agents = self.agents.write().await;

        if let Some(agent) = agents.get(session_key) {
            return agent.clone();
        }

        info!("[gateway] Creating new agent session for {}", session_key);
        let mut new_agent = (self.agent_factory)();
        let platform = session_key.split(':').next().unwrap_or("gateway");
        new_agent.set_session_identity(platform, session_key);
        let agent = Arc::new(Mutex::new(new_agent));
        agents.insert(session_key.to_string(), agent.clone());

        if agents.len() > 100 {
            let oldest_key = agents.keys().next().cloned();
            if let Some(key) = oldest_key {
                warn!("[gateway] Evicting oldest session: {}", key);
                agents.remove(&key);
            }
        }

        agent
    }

    pub async fn active_sessions(&self) -> usize {
        self.agents.read().await.len()
    }

    pub async fn reset_session(&self, session_key: &str) -> bool {
        let mut agents = self.agents.write().await;
        agents.remove(session_key).is_some()
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        let truncated = &s[..s.floor_char_boundary(max)];
        format!("{}...", truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_short() {
        assert_eq!(truncate("hello", 10), "hello");
    }

    #[test]
    fn truncate_long() {
        let s = "a".repeat(200);
        let t = truncate(&s, 50);
        assert!(t.len() < 200);
        assert!(t.ends_with("..."));
    }

    #[tokio::test]
    async fn handler_active_sessions_empty() {
        let handler = GatewayHandler::new(Arc::new(|| unreachable!()));
        assert_eq!(handler.active_sessions().await, 0);
    }

    #[tokio::test]
    async fn handler_reset_nonexistent() {
        let handler = GatewayHandler::new(Arc::new(|| unreachable!()));
        assert!(!handler.reset_session("nonexistent").await);
    }
}
