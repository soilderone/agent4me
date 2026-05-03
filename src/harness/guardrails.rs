use std::collections::HashMap;

use serde_json::Value;
use tracing::{debug, warn};

pub use crate::tools::base::Permission;

#[derive(Debug, Clone)]
pub struct GuardResult {
    pub allowed: bool,
    pub reason: String,
}

pub type ApprovalCallback = Box<dyn Fn(&str, &Value) -> bool + Send + Sync>;

pub struct Guardrails {
    default: Permission,
    permissions: HashMap<String, Permission>,
    denied_patterns: Vec<String>,
    approval_callback: Option<ApprovalCallback>,
}

impl Guardrails {
    pub fn new(default: Permission) -> Self {
        Self {
            default,
            permissions: HashMap::new(),
            denied_patterns: Vec::new(),
            approval_callback: None,
        }
    }

    pub fn set_permission(&mut self, tool_name: &str, level: Permission, override_existing: bool) {
        if !override_existing && self.permissions.contains_key(tool_name) {
            return;
        }
        self.permissions.insert(tool_name.to_string(), level);
        debug!("Set permission: {} -> {}", tool_name, level);
    }

    pub fn set_bulk(&mut self, mapping: HashMap<String, Permission>) {
        for (name, level) in mapping {
            self.set_permission(&name, level, true);
        }
    }

    pub fn set_approval_callback(&mut self, cb: ApprovalCallback) {
        self.approval_callback = Some(cb);
    }

    pub fn add_denied_pattern(&mut self, pattern: &str) {
        self.denied_patterns.push(pattern.to_lowercase());
    }

    pub fn check(&self, tool_name: &str, arguments: &Value) -> GuardResult {
        let permission = self
            .permissions
            .get(tool_name)
            .copied()
            .unwrap_or(self.default);

        if permission == Permission::Deny {
            warn!("Tool '{}' is denied by guardrails", tool_name);
            return GuardResult {
                allowed: false,
                reason: format!("工具 '{}' 已被权限系统禁止", tool_name),
            };
        }

        if permission == Permission::Confirm {
            if let Some(ref cb) = self.approval_callback {
                if !cb(tool_name, arguments) {
                    return GuardResult {
                        allowed: false,
                        reason: format!("工具 '{}' 需要用户确认，已被拒绝", tool_name),
                    };
                }
            }
        }

        let args_str = arguments.to_string().to_lowercase();
        for pattern in &self.denied_patterns {
            if args_str.contains(pattern) {
                return GuardResult {
                    allowed: false,
                    reason: format!("参数包含禁止的内容模式：'{}'", pattern),
                };
            }
        }

        GuardResult {
            allowed: true,
            reason: String::new(),
        }
    }

    pub fn get_permissions(&self) -> HashMap<String, String> {
        self.permissions
            .iter()
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect()
    }
}

impl Default for Guardrails {
    fn default() -> Self {
        Self::new(Permission::Auto)
    }
}

impl std::fmt::Debug for Guardrails {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Guardrails")
            .field("default", &self.default)
            .field("permissions", &self.permissions)
            .field("denied_patterns", &self.denied_patterns)
            .field("has_approval_callback", &self.approval_callback.is_some())
            .finish()
    }
}

pub struct LoopDetector {
    max_repeats: usize,
    history: Vec<CallSignature>,
}

#[derive(Debug)]
struct CallSignature {
    tool_name: String,
    args_hash: String,
}

impl LoopDetector {
    pub fn new(max_repeats: usize) -> Self {
        Self {
            max_repeats,
            history: Vec::new(),
        }
    }

    pub fn record(&mut self, tool_name: &str, arguments: &Value) -> bool {
        let args_hash = Self::hash_args(arguments);
        let sig = CallSignature {
            tool_name: tool_name.to_string(),
            args_hash,
        };

        let mut consecutive = 0;
        for past in self.history.iter().rev() {
            if past.tool_name != tool_name {
                break;
            }
            if past.args_hash == sig.args_hash {
                consecutive += 1;
            } else {
                break;
            }
        }

        self.history.push(sig);

        if self.history.len() > 100 {
            let drain_count = self.history.len() - 50;
            self.history.drain(..drain_count);
        }

        if consecutive >= self.max_repeats {
            warn!(
                "Loop detected: '{}' called {} times with similar args",
                tool_name,
                consecutive + 1
            );
            return true;
        }

        false
    }

    pub fn reset(&mut self) {
        self.history.clear();
    }

    pub fn call_count(&self) -> usize {
        self.history.len()
    }

    fn hash_args(arguments: &Value) -> String {
        let canonical = arguments.to_string();
        let mut hash: u32 = 5381;
        for byte in canonical.bytes() {
            hash = hash.wrapping_mul(33).wrapping_add(byte as u32);
        }
        format!("{:08x}", hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_allows_auto() {
        let g = Guardrails::default();
        let r = g.check("calc", &json!({}));
        assert!(r.allowed);
    }

    #[test]
    fn deny_blocks() {
        let mut g = Guardrails::default();
        g.set_permission("danger", Permission::Deny, true);
        let r = g.check("danger", &json!({}));
        assert!(!r.allowed);
    }

    #[test]
    fn deny_no_override() {
        let mut g = Guardrails::default();
        g.set_permission("danger", Permission::Deny, true);
        g.set_permission("danger", Permission::Auto, false);
        let r = g.check("danger", &json!({}));
        assert!(!r.allowed);
    }

    #[test]
    fn denied_pattern_blocks() {
        let mut g = Guardrails::default();
        g.add_denied_pattern("rm -rf");
        let r = g.check("shell", &json!({"cmd": "rm -rf /"}));
        assert!(!r.allowed);
    }

    #[test]
    fn loop_detector_triggers() {
        let mut ld = LoopDetector::new(3);
        for _ in 0..4 {
            ld.record("calc", &json!({"expr": "1+1"}));
        }
        assert!(ld.record("calc", &json!({"expr": "1+1"})));
    }

    #[test]
    fn loop_detector_different_args_resets() {
        let mut ld = LoopDetector::new(3);
        for _ in 0..3 {
            ld.record("calc", &json!({"expr": "1+1"}));
        }
        let detected = ld.record("calc", &json!({"expr": "2+2"}));
        assert!(!detected);
    }

    #[test]
    fn loop_detector_reset() {
        let mut ld = LoopDetector::new(2);
        ld.record("calc", &json!({"expr": "1+1"}));
        ld.record("calc", &json!({"expr": "1+1"}));
        ld.reset();
        assert_eq!(ld.call_count(), 0);
    }
}
