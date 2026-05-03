use std::collections::HashMap;

use serde_json::Value;
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HookType {
    OnStart,
    PreTool,
    PostTool,
    OnError,
    OnFinal,
}

pub type HookCallback = Box<dyn Fn(&Value) -> Option<Value> + Send + Sync>;

pub struct HookResult {
    pub proceed: bool,
    pub modified_context: Option<Value>,
}

pub struct HarnessHooks {
    handlers: HashMap<HookType, Vec<HookCallback>>,
}

impl HarnessHooks {
    pub fn new() -> Self {
        let mut handlers = HashMap::new();
        handlers.insert(HookType::OnStart, Vec::new());
        handlers.insert(HookType::PreTool, Vec::new());
        handlers.insert(HookType::PostTool, Vec::new());
        handlers.insert(HookType::OnError, Vec::new());
        handlers.insert(HookType::OnFinal, Vec::new());
        Self { handlers }
    }

    pub fn register(&mut self, hook_type: HookType, callback: HookCallback) {
        self.handlers.entry(hook_type).or_default().push(callback);
    }

    pub fn fire(&self, hook_type: HookType, context: &Value) -> HookResult {
        let handlers = match self.handlers.get(&hook_type) {
            Some(h) if !h.is_empty() => h,
            _ => return HookResult { proceed: true, modified_context: None },
        };

        let mut current = context.clone();

        for handler in handlers {
            match handler(&current) {
                None => continue,
                Some(result) => {
                    if let Some(obj) = current.as_object_mut() {
                        if let Some(result_obj) = result.as_object() {
                            for (k, v) in result_obj {
                                obj.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    if let Some(proceed) = current.get("_proceed").and_then(|v| v.as_bool()) {
                        if !proceed {
                            info!("Hook {:?} halted execution", hook_type);
                            return HookResult {
                                proceed: false,
                                modified_context: Some(current),
                            };
                        }
                    }
                }
            }
        }

        HookResult {
            proceed: true,
            modified_context: Some(current),
        }
    }

    pub fn clear(&mut self, hook_type: Option<HookType>) {
        match hook_type {
            Some(ht) => {
                if let Some(v) = self.handlers.get_mut(&ht) {
                    v.clear();
                }
            }
            None => {
                for v in self.handlers.values_mut() {
                    v.clear();
                }
            }
        }
    }
}

impl std::fmt::Debug for HarnessHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let counts: Vec<String> = self
            .handlers
            .iter()
            .map(|(ht, v)| format!("{ht:?}: {}", v.len()))
            .collect();
        f.debug_struct("HarnessHooks")
            .field("handlers", &counts.join(", "))
            .finish()
    }
}

impl Default for HarnessHooks {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fire_with_no_handlers_proceeds() {
        let hooks = HarnessHooks::new();
        let result = hooks.fire(HookType::OnStart, &json!({"step": 1}));
        assert!(result.proceed);
    }

    #[test]
    fn hook_can_modify_context() {
        let mut hooks = HarnessHooks::new();
        hooks.register(HookType::PreTool, Box::new(|_ctx| {
            Some(json!({"added": true}))
        }));
        let result = hooks.fire(HookType::PreTool, &json!({"tool_name": "calc"}));
        assert!(result.proceed);
        let ctx = result.modified_context.unwrap();
        assert_eq!(ctx["added"], true);
    }

    #[test]
    fn hook_can_halt_execution() {
        let mut hooks = HarnessHooks::new();
        hooks.register(HookType::PreTool, Box::new(|_ctx| {
            let mut r = _ctx.clone();
            r.as_object_mut().unwrap().insert("_proceed".into(), json!(false));
            Some(r)
        }));
        let result = hooks.fire(HookType::PreTool, &json!({"tool_name": "calc"}));
        assert!(!result.proceed);
    }

    #[test]
    fn clear_specific_hook_type() {
        let mut hooks = HarnessHooks::new();
        hooks.register(HookType::PreTool, Box::new(|_| None));
        hooks.register(HookType::PostTool, Box::new(|_| None));
        hooks.clear(Some(HookType::PreTool));
        let result = hooks.fire(HookType::PreTool, &json!({}));
        assert!(result.proceed);
    }
}
