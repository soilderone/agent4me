use std::sync::Arc;

use serde_json::Value;

use crate::harness::hooks::{HookCallback, HookType};
use crate::tools::base::Tool;

pub struct PluginContext {
    pub tools: Vec<Arc<dyn Tool>>,
    pub hooks: Vec<(HookType, HookCallback)>,
    pub commands: Vec<(String, String)>,
}

impl PluginContext {
    pub fn new() -> Self {
        Self {
            tools: Vec::new(),
            hooks: Vec::new(),
            commands: Vec::new(),
        }
    }

    pub fn register_tool(&mut self, tool: Arc<dyn Tool>) {
        let name = tool.name().to_string();
        tracing::info!("Plugin registered tool: {}", name);
        self.tools.push(tool);
    }

    pub fn register_hook(&mut self, hook_type: HookType, callback: HookCallback) {
        tracing::info!("Plugin registered hook: {:?}", hook_type);
        self.hooks.push((hook_type, callback));
    }

    pub fn register_command(&mut self, name: &str, description: &str) {
        tracing::info!("Plugin registered command: {}", name);
        self.commands.push((name.to_string(), description.to_string()));
    }
}

impl Default for PluginContext {
    fn default() -> Self {
        Self::new()
    }
}

pub trait Plugin: Send + Sync {
    fn name(&self) -> &str;
    fn version(&self) -> &str {
        "0.1.0"
    }
    fn description(&self) -> &str {
        ""
    }
    fn init(&self, ctx: &mut PluginContext);
}
