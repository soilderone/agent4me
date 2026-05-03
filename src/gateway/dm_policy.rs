use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::RwLock;

use rand::Rng;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DmPolicy {
    Open,
    Pairing,
    Closed,
}

impl Default for DmPolicy {
    fn default() -> Self {
        Self::Pairing
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct AllowedSenders {
    senders: HashSet<String>,
}

#[derive(Debug)]
pub struct PendingPairing {
    pub code: String,
    pub platform: String,
    pub user_id: String,
    pub user_name: String,
    pub timestamp: std::time::Instant,
}

pub struct DmGuard {
    policy: DmPolicy,
    allowed: RwLock<HashSet<String>>,
    pending: RwLock<HashMap<String, PendingPairing>>,
    store_path: std::path::PathBuf,
}

impl DmGuard {
    pub fn new(policy: DmPolicy) -> Self {
        let store_path = std::path::PathBuf::from(".agent-rs/allowed_senders.json");
        let allowed = Self::load_allowed(&store_path);
        Self {
            policy,
            allowed: RwLock::new(allowed),
            pending: RwLock::new(HashMap::new()),
            store_path,
        }
    }

    pub fn from_env() -> Self {
        let policy = match std::env::var("AGENT_DM_POLICY").unwrap_or_default().as_str() {
            "open" => DmPolicy::Open,
            "closed" => DmPolicy::Closed,
            _ => DmPolicy::Pairing,
        };
        Self::new(policy)
    }

    pub fn check_sender(&self, platform: &str, user_id: &str, user_name: &str) -> DmCheckResult {
        if matches!(self.policy, DmPolicy::Open) {
            return DmCheckResult::Allowed;
        }

        let key = format!("{}:{}", platform, user_id);
        let allowed = self.allowed.read().unwrap();
        if allowed.contains(&key) {
            return DmCheckResult::Allowed;
        }
        drop(allowed);

        if matches!(self.policy, DmPolicy::Closed) {
            return DmCheckResult::Rejected("DM 已关闭".to_string());
        }

        let code = format!("{:06}", rand::thread_rng().gen_range(100000..999999));
        let mut pending = self.pending.write().unwrap();
        pending.insert(key.clone(), PendingPairing {
            code: code.clone(),
            platform: platform.to_string(),
            user_id: user_id.to_string(),
            user_name: user_name.to_string(),
            timestamp: std::time::Instant::now(),
        });

        DmCheckResult::NeedsPairing(code)
    }

    pub fn approve_pairing(&self, code: &str) -> Result<String, String> {
        let mut pending = self.pending.write().unwrap();
        let mut found: Option<String> = None;
        for (key, pairing) in pending.iter() {
            if pairing.code == code {
                found = Some(key.clone());
                break;
            }
        }

        if let Some(key) = found {
            let pairing = pending.remove(&key).unwrap();
            let mut allowed = self.allowed.write().unwrap();
            allowed.insert(key.clone());
            self.save_allowed(&allowed);
            info!("[dm] Approved pairing for {} ({})", pairing.user_name, key);
            Ok(format!("已批准 {} ({})", pairing.user_name, key))
        } else {
            Err("配对码无效或已过期".to_string())
        }
    }

    pub fn list_pending(&self) -> Vec<(String, String, String, String)> {
        let pending = self.pending.read().unwrap();
        pending.iter().map(|(key, p)| {
            (key.clone(), p.code.clone(), p.platform.clone(), p.user_name.clone())
        }).collect()
    }

    fn load_allowed(path: &Path) -> HashSet<String> {
        if !path.exists() {
            return HashSet::new();
        }
        let content = std::fs::read_to_string(path).unwrap_or_default();
        let data: AllowedSenders = serde_json::from_str(&content).unwrap_or(AllowedSenders { senders: HashSet::new() });
        data.senders
    }

    fn save_allowed(&self, set: &HashSet<String>) {
        let data = AllowedSenders { senders: set.clone() };
        if let Some(parent) = self.store_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&data) {
            let _ = std::fs::write(&self.store_path, json);
        }
    }
}

pub enum DmCheckResult {
    Allowed,
    NeedsPairing(String),
    Rejected(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_policy_allows_all() {
        let guard = DmGuard::new(DmPolicy::Open);
        match guard.check_sender("test", "user1", "Alice") {
            DmCheckResult::Allowed => {}
            other => panic!("expected Allowed, got: {:?}", format!("{:?}", other).len()),
        }
    }

    #[test]
    fn closed_policy_rejects_all() {
        let guard = DmGuard::new(DmPolicy::Closed);
        match guard.check_sender("test", "user1", "Alice") {
            DmCheckResult::Rejected(msg) => assert!(msg.contains("关闭")),
            other => panic!("expected Rejected"),
        }
    }

    #[test]
    fn pairing_generates_code_for_unknown() {
        let guard = DmGuard::new(DmPolicy::Pairing);
        match guard.check_sender("test", "unknown_user", "Bob") {
            DmCheckResult::NeedsPairing(code) => {
                assert_eq!(code.len(), 6);
                assert!(code.chars().all(|c| c.is_ascii_digit()));
            }
            other => panic!("expected NeedsPairing"),
        }
    }

    #[test]
    fn approve_pairing_adds_to_allowed() {
        let guard = DmGuard::new(DmPolicy::Pairing);
        let code = match guard.check_sender("test", "user1", "Charlie") {
            DmCheckResult::NeedsPairing(c) => c,
            _ => panic!("expected NeedsPairing"),
        };
        let result = guard.approve_pairing(&code);
        assert!(result.is_ok());

        match guard.check_sender("test", "user1", "Charlie") {
            DmCheckResult::Allowed => {}
            other => panic!("expected Allowed after approval"),
        }
    }

    #[test]
    fn invalid_pairing_code_rejected() {
        let guard = DmGuard::new(DmPolicy::Pairing);
        let result = guard.approve_pairing("000000");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("无效"));
    }

    #[test]
    fn default_policy_is_pairing() {
        assert_eq!(DmPolicy::default(), DmPolicy::Pairing);
    }
}
