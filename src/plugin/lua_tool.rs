use async_trait::async_trait;
use mlua::{Lua, Value as LuaValue};
use serde_json::Value;

use crate::error::Result;
use crate::tools::base::{Permission, Tool};

pub struct LuaTool {
    pub plugin_name: String,
    pub name: String,
    pub description: String,
    pub script: String,
    pub handler_name: String,
}

fn create_sandboxed_lua() -> Lua {
    let lua = Lua::new();
    let globals = lua.globals();
    let _ = globals.set("io", LuaValue::Nil);
    let _ = globals.set("os", LuaValue::Nil);
    let _ = globals.set("debug", LuaValue::Nil);
    let _ = globals.set("package", LuaValue::Nil);
    let _ = globals.set("require", LuaValue::Nil);
    let _ = globals.set("dofile", LuaValue::Nil);
    let _ = globals.set("loadfile", LuaValue::Nil);
    lua
}

#[async_trait]
impl Tool for LuaTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn parameters(&self) -> Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "input": {
                    "type": "string",
                    "description": "Input for the Lua tool"
                }
            },
            "required": ["input"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "plugin"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let input = args
            .get("input")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| args.to_string());

        let lua = create_sandboxed_lua();

        lua.load(&self.script)
            .set_name(&format!("{}.lua", self.plugin_name))
            .exec()
            .map_err(|e| crate::error::AgentError::Plugin(format!("Lua load error: {}", e)))?;

        let handler: mlua::Function = lua
            .globals()
            .get(&self.handler_name)
            .map_err(|e| {
                crate::error::AgentError::Plugin(format!(
                    "Lua handler '{}' not found: {}",
                    self.handler_name, e
                ))
            })?;

        handler
            .call::<_, String>(input)
            .map_err(|e| crate::error::AgentError::Plugin(format!("Lua error: {}", e)))
    }
}
