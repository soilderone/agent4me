use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::gateway::message::GatewayMessage;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub session_key: String,
    pub platform: String,
    pub chat_id: String,
    pub user_id: String,
    pub user_name: String,
    pub message_count: u64,
    pub created_at: DateTime<Utc>,
    pub last_active: DateTime<Utc>,
}

pub struct SessionStore {
    sessions: std::sync::RwLock<HashMap<String, SessionInfo>>,
    max_sessions: usize,
}

impl SessionStore {
    pub fn new(max_sessions: usize) -> Self {
        Self {
            sessions: std::sync::RwLock::new(HashMap::new()),
            max_sessions,
        }
    }

    fn read_sessions(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, SessionInfo>> {
        self.sessions.read().unwrap_or_else(|e| {
            warn!("[session] Poisoned read lock, recovering: {}", e);
            e.into_inner()
        })
    }

    fn write_sessions(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<String, SessionInfo>> {
        self.sessions.write().unwrap_or_else(|e| {
            warn!("[session] Poisoned write lock, recovering: {}", e);
            e.into_inner()
        })
    }

    pub fn record_message(&self, msg: &GatewayMessage) {
        let key = format!("{}:{}", msg.platform, msg.chat_id);
        let now = Utc::now();

        let mut sessions = self.write_sessions();

        if let Some(info) = sessions.get_mut(&key) {
            info.message_count += 1;
            info.last_active = now;
            info.user_name = msg.user_name.clone();
            debug!("[session] Updated {} (count={})", key, info.message_count);
        } else {
            if sessions.len() >= self.max_sessions {
                self.evict_oldest(&mut sessions);
            }

            let info = SessionInfo {
                session_key: key.clone(),
                platform: msg.platform.clone(),
                chat_id: msg.chat_id.clone(),
                user_id: msg.user_id.clone(),
                user_name: msg.user_name.clone(),
                message_count: 1,
                created_at: now,
                last_active: now,
            };
            debug!("[session] Created {} for {}", key, msg.user_name);
            sessions.insert(key, info);
        }
    }

    pub fn get(&self, key: &str) -> Option<SessionInfo> {
        self.read_sessions().get(key).cloned()
    }

    pub fn list_active(&self) -> Vec<SessionInfo> {
        let sessions = self.read_sessions();
        let mut list: Vec<SessionInfo> = sessions.values().cloned().collect();
        list.sort_by(|a, b| b.last_active.cmp(&a.last_active));
        list
    }

    pub fn remove(&self, key: &str) -> bool {
        self.write_sessions().remove(key).is_some()
    }

    pub fn len(&self) -> usize {
        self.read_sessions().len()
    }

    fn evict_oldest(&self, sessions: &mut HashMap<String, SessionInfo>) {
        if let Some(oldest_key) = sessions
            .iter()
            .min_by_key(|(_, v)| v.last_active)
            .map(|(k, _)| k.clone())
        {
            debug!("[session] Evicting oldest: {}", oldest_key);
            sessions.remove(&oldest_key);
        }
    }
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new(200)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::message::ChatType;

    fn make_msg(platform: &str, chat_id: &str, user: &str) -> GatewayMessage {
        GatewayMessage {
            platform: platform.into(),
            chat_id: chat_id.into(),
            user_id: format!("{}_id", user),
            user_name: user.into(),
            text: "test".into(),
            message_id: "msg_1".into(),
            chat_type: ChatType::Group,
            reply_token: None,
            raw: serde_json::json!({}),
        }
    }

    #[test]
    fn record_and_get() {
        let store = SessionStore::new(10);
        let msg = make_msg("dingtalk", "chat1", "Alice");
        store.record_message(&msg);

        let info = store.get("dingtalk:chat1").unwrap();
        assert_eq!(info.platform, "dingtalk");
        assert_eq!(info.message_count, 1);
    }

    #[test]
    fn record_increments_count() {
        let store = SessionStore::new(10);
        let msg = make_msg("dingtalk", "chat1", "Alice");
        store.record_message(&msg);
        store.record_message(&msg);
        store.record_message(&msg);

        let info = store.get("dingtalk:chat1").unwrap();
        assert_eq!(info.message_count, 3);
    }

    #[test]
    fn eviction_on_overflow() {
        let store = SessionStore::new(2);
        store.record_message(&make_msg("p", "c1", "A"));
        store.record_message(&make_msg("p", "c2", "B"));
        store.record_message(&make_msg("p", "c3", "C"));

        assert_eq!(store.len(), 2);
        assert!(store.get("p:c3").is_some());
    }

    #[test]
    fn remove_session() {
        let store = SessionStore::new(10);
        store.record_message(&make_msg("p", "c1", "A"));
        assert!(store.remove("p:c1"));
        assert!(store.get("p:c1").is_none());
    }

    #[test]
    fn list_active_sorted() {
        let store = SessionStore::new(10);
        store.record_message(&make_msg("p", "c1", "A"));
        store.record_message(&make_msg("p", "c2", "B"));
        store.record_message(&make_msg("p", "c1", "A"));

        let list = store.list_active();
        assert_eq!(list[0].chat_id, "c1");
    }

    #[test]
    fn new_store_is_empty() {
        let store = SessionStore::new(100);
        assert_eq!(store.len(), 0);
        assert!(store.list_active().is_empty());
        assert!(store.get("nonexistent").is_none());
    }

    #[test]
    fn concurrent_access() {
        use std::sync::Arc;
        use std::thread;

        let store = Arc::new(SessionStore::new(100));
        let mut handles = vec![];

        for i in 0..4 {
            let s = Arc::clone(&store);
            handles.push(thread::spawn(move || {
                let msg = make_msg("p", &format!("c{}", i), &format!("User{}", i));
                s.record_message(&msg);
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        assert_eq!(store.len(), 4);
    }
}
