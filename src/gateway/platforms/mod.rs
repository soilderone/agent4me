use async_trait::async_trait;
use serde_json::Value;

use crate::error::Result;
use crate::gateway::message::{GatewayMessage, GatewayReply, OutboundMessage};

pub mod dingtalk;
pub mod feishu;
pub mod wecom;

#[async_trait]
pub trait Platform: Send + Sync {
    fn name(&self) -> &str;

    fn is_enabled(&self) -> bool;

    fn is_bidirectional(&self) -> bool {
        false
    }

    async fn parse_incoming(&self, headers: &[(String, String)], body: &[u8]) -> Result<Vec<GatewayMessage>>;

    async fn send_reply(&self, reply: &GatewayReply, original: &GatewayMessage) -> Result<()>;

    async fn send_outbound(&self, msg: &OutboundMessage) -> Result<()>;

    fn verify_challenge(&self, body: &[u8]) -> Option<Vec<u8>>;
}

pub struct PlatformRegistry {
    platforms: Vec<Box<dyn Platform>>,
}

impl PlatformRegistry {
    pub fn new() -> Self {
        Self {
            platforms: Vec::new(),
        }
    }

    pub fn register(&mut self, platform: Box<dyn Platform>) {
        let name = platform.name().to_string();
        let enabled = platform.is_enabled();
        tracing::info!("[gateway] Platform '{}' registered (enabled={})", name, enabled);
        self.platforms.push(platform);
    }

    pub fn enabled_platforms(&self) -> Vec<&dyn Platform> {
        self.platforms
            .iter()
            .filter(|p| p.is_enabled())
            .map(|p| p.as_ref())
            .collect()
    }

    pub fn find(&self, name: &str) -> Option<&dyn Platform> {
        self.platforms
            .iter()
            .find(|p| p.name() == name)
            .map(|p| p.as_ref())
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut dyn Platform> {
        self.platforms
            .iter_mut()
            .find(|p| p.name() == name)
            .map(|p| p.as_mut())
    }

    pub fn list(&self) -> Vec<String> {
        self.platforms.iter().map(|p| p.name().to_string()).collect()
    }
}

impl Default for PlatformRegistry {
    fn default() -> Self {
        Self::new()
    }
}
