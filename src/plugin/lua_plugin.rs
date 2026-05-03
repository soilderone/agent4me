use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use mlua::{Lua, Value as LuaValue};
use tracing::{debug, warn};

use crate::plugin::context::{Plugin, PluginContext};
use crate::plugin::lua_tool::LuaTool;

pub struct LuaPlugin {
    name: String,
    script: String,
    path: String,
    description: String,
}

impl LuaPlugin {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let script = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read Lua plugin: {}", e))?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let path_str = path.to_string_lossy().to_string();
        let description = format!("Lua plugin from {}", path_str);
        Ok(Self {
            name,
            script,
            path: path_str,
            description,
        })
    }

    pub fn from_script(name: &str, script: &str) -> Self {
        Self {
            name: name.to_string(),
            script: script.to_string(),
            path: format!("<memory:{}.lua>", name),
            description: format!("Lua plugin <memory:{}.lua>", name),
        }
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
}

impl Plugin for LuaPlugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn version(&self) -> &str {
        "1.0.0"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn init(&self, ctx: &mut PluginContext) {
        let lua = Self::create_sandboxed_lua();

        let registrations: Arc<Mutex<Vec<(String, String, String)>>> =
            Arc::new(Mutex::new(Vec::new()));
        let regs_clone = registrations.clone();

        let register_fn = lua
            .create_function(move |_, (tool_name, tool_desc, handler_name): (String, String, String)| {
                regs_clone
                    .lock()
                    .unwrap()
                    .push((tool_name, tool_desc, handler_name));
                Ok(())
            })
            .unwrap();

        let ctx_table = lua.create_table().unwrap();
        ctx_table.set("register_tool", register_fn).unwrap();
        let _ = lua.globals().set("ctx", ctx_table);

        match lua
            .load(&self.script)
            .set_name(&format!("{}.lua", self.name))
            .exec()
        {
            Ok(_) => {
                debug!("Lua plugin '{}' initialized", self.name);
            }
            Err(e) => {
                warn!("Lua plugin '{}' init error: {}", self.name, e);
                return;
            }
        }

        let regs = registrations.lock().unwrap();
        let script = &self.script;
        let plugin_name = &self.name;
        for (tool_name, tool_desc, handler_name) in regs.iter() {
            let tool = Arc::new(LuaTool {
                plugin_name: plugin_name.clone(),
                name: tool_name.clone(),
                description: tool_desc.clone(),
                script: script.clone(),
                handler_name: handler_name.clone(),
            });
            ctx.register_tool(tool);
        }
    }
}
