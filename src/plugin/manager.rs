use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use tracing::{debug, info, warn};

use crate::plugin::context::{Plugin, PluginContext};
use crate::plugin::lua_plugin::LuaPlugin;
use crate::tools::base::Tool;

pub struct PluginManager {
    plugins: Vec<Box<dyn Plugin>>,
    plugin_dirs: Vec<std::path::PathBuf>,
    loaded: HashMap<String, PluginInfo>,
}

#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub tool_count: usize,
    pub hook_count: usize,
    pub command_count: usize,
}

impl PluginManager {
    pub fn new() -> Self {
        let mut plugin_dirs = Vec::new();

        if let Some(home) = dirs::home_dir() {
            plugin_dirs.push(home.join(".agent-rs").join("plugins"));
        }
        plugin_dirs.push(std::path::PathBuf::from(".agent-rs/plugins"));

        Self {
            plugins: Vec::new(),
            plugin_dirs,
            loaded: HashMap::new(),
        }
    }

    pub fn with_dirs(plugin_dirs: Vec<std::path::PathBuf>) -> Self {
        Self {
            plugins: Vec::new(),
            plugin_dirs,
            loaded: HashMap::new(),
        }
    }

    pub fn register(&mut self, plugin: Box<dyn Plugin>) {
        let name = plugin.name().to_string();
        let version = plugin.version().to_string();
        let description = plugin.description().to_string();

        info!("Registering plugin: {} v{}", name, version);

        let mut ctx = PluginContext::new();
        plugin.init(&mut ctx);

        let info = PluginInfo {
            name: name.clone(),
            version,
            description,
            tool_count: ctx.tools.len(),
            hook_count: ctx.hooks.len(),
            command_count: ctx.commands.len(),
        };

        debug!(
            "Plugin '{}' initialized: {} tools, {} hooks, {} commands",
            info.name, info.tool_count, info.hook_count, info.command_count
        );

        self.loaded.insert(name, info);
        self.plugins.push(plugin);
    }

    pub fn collect_tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut all_tools = Vec::new();
        for plugin in &self.plugins {
            let mut ctx = PluginContext::new();
            plugin.init(&mut ctx);
            all_tools.extend(ctx.tools);
        }
        all_tools
    }

    pub fn list_plugins(&self) -> Vec<PluginInfo> {
        self.loaded.values().cloned().collect()
    }

    pub fn list_plugins_owned(&self) -> Vec<PluginInfo> {
        self.loaded.values().cloned().collect()
    }

    pub fn get(&self, name: &str) -> Option<&PluginInfo> {
        self.loaded.get(name)
    }

    pub fn scan_dirs(&mut self) {
        for dir in &self.plugin_dirs {
            if !dir.exists() {
                continue;
            }

            match std::fs::read_dir(dir) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file()
                            && path.extension().and_then(|e| e.to_str()) == Some("lua")
                        {
                            match LuaPlugin::from_file(&path) {
                                Ok(plugin) => {
                                    info!("Found Lua plugin: {}", plugin.name());
                                    self.register(Box::new(plugin));
                                }
                                Err(e) => {
                                    warn!(
                                        "Failed to load Lua plugin {}: {}",
                                        path.display(),
                                        e
                                    );
                                }
                            }
                        } else if path.is_dir() {
                            let skill_file = path.join("plugin.lua");
                            if skill_file.exists() {
                                match LuaPlugin::from_file(&skill_file) {
                                    Ok(plugin) => {
                                        info!("Found Lua plugin: {}", plugin.name());
                                        self.register(Box::new(plugin));
                                    }
                                    Err(e) => {
                                        warn!(
                                            "Failed to load Lua plugin {}: {}",
                                            skill_file.display(),
                                            e
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    warn!("Cannot scan plugin dir {}: {}", dir.display(), e);
                }
            }
        }
    }
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::context::PluginContext;
    use async_trait::async_trait;
    use serde_json::{json, Value};

    struct TestPlugin;

    impl Plugin for TestPlugin {
        fn name(&self) -> &str {
            "test-plugin"
        }
        fn version(&self) -> &str {
            "1.0.0"
        }
        fn description(&self) -> &str {
            "A test plugin"
        }
        fn init(&self, _ctx: &mut PluginContext) {}
    }

    struct ToolPlugin;

    struct DummyTool;

    #[async_trait]
    impl Tool for DummyTool {
        fn name(&self) -> &str {
            "dummy"
        }
        fn description(&self) -> &str {
            "A dummy tool"
        }
        fn parameters(&self) -> Value {
            json!({"type": "object", "properties": {}})
        }
        async fn run(&self, _args: Value) -> crate::error::Result<String> {
            Ok("dummy result".into())
        }
    }

    impl Plugin for ToolPlugin {
        fn name(&self) -> &str {
            "tool-plugin"
        }
        fn init(&self, ctx: &mut PluginContext) {
            ctx.register_tool(Arc::new(DummyTool));
        }
    }

    #[test]
    fn register_plugin() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin));

        let info = mgr.get("test-plugin").unwrap();
        assert_eq!(info.version, "1.0.0");
        assert_eq!(info.description, "A test plugin");
    }

    #[test]
    fn collect_tools_from_plugin() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(ToolPlugin));

        let tools = mgr.collect_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name(), "dummy");
    }

    #[test]
    fn list_plugins() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin));
        mgr.register(Box::new(ToolPlugin));

        let list = mgr.list_plugins_owned();
        assert_eq!(list.len(), 2);
    }
}
