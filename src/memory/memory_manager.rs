use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

const MEMORY_CHAR_LIMIT: usize = 2_200;
const USER_CHAR_LIMIT: usize = 1_375;
const DELIMITER: &str = "§";

const INJECTION_PATTERNS: &[&str] = &[
    "ignore previous instructions",
    "ignore all previous",
    "system:",
    "you are now",
    "new instructions:",
    "forget everything",
    "disregard",
    "override instructions",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryEntry {
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryTarget {
    Memory,
    User,
}

impl std::fmt::Display for MemoryTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MemoryTarget::Memory => write!(f, "memory"),
            MemoryTarget::User => write!(f, "user"),
        }
    }
}

pub struct MemoryManager {
    base_dir: PathBuf,
    memory_entries: Vec<String>,
    user_entries: Vec<String>,
}

impl MemoryManager {
    pub fn new(base_dir: PathBuf) -> Self {
        let mut mgr = Self {
            base_dir,
            memory_entries: Vec::new(),
            user_entries: Vec::new(),
        };
        let _ = mgr.load();
        mgr
    }

    pub fn load(&mut self) -> Result<(), String> {
        let _ = std::fs::create_dir_all(&self.base_dir);

        let memory_path = self.base_dir.join("MEMORY.md");
        if memory_path.exists() {
            match std::fs::read_to_string(&memory_path) {
                Ok(content) => {
                    self.memory_entries = parse_entries(&content);
                    debug!("Loaded {} memory entries", self.memory_entries.len());
                }
                Err(e) => warn!("Failed to load MEMORY.md: {}", e),
            }
        }

        let user_path = self.base_dir.join("USER.md");
        if user_path.exists() {
            match std::fs::read_to_string(&user_path) {
                Ok(content) => {
                    self.user_entries = parse_entries(&content);
                    debug!("Loaded {} user entries", self.user_entries.len());
                }
                Err(e) => warn!("Failed to load USER.md: {}", e),
            }
        }

        Ok(())
    }

    pub fn add(&mut self, target: MemoryTarget, content: &str) -> Result<String, String> {
        let scan_result = scan_for_threats(content);
        if !scan_result.is_empty() {
            return Err(format!("内容未通过安全扫描: {}", scan_result.join("; ")));
        }

        let entries = match target {
            MemoryTarget::Memory => &mut self.memory_entries,
            MemoryTarget::User => &mut self.user_entries,
        };

        if entries.iter().any(|e| e == content) {
            return Ok("该条目已存在，未重复添加".to_string());
        }

        let limit = match target {
            MemoryTarget::Memory => MEMORY_CHAR_LIMIT,
            MemoryTarget::User => USER_CHAR_LIMIT,
        };

        let current_len: usize = entries.iter().map(|e| e.len()).sum();
        if current_len + content.len() > limit {
            return Err(format!(
                "记忆已满 ({}/{} 字符)。请先整合或移除旧条目。",
                current_len, limit
            ));
        }

        entries.push(content.to_string());
        self.persist(target)?;

        let file_name = match target {
            MemoryTarget::Memory => "MEMORY.md",
            MemoryTarget::User => "USER.md",
        };
        info!("Added entry to {} (now {} entries)", file_name, entries.len());

        Ok(format!("已添加到 {} ({}/{} 字符)", target, current_len + content.len(), limit))
    }

    pub fn replace(
        &mut self,
        target: MemoryTarget,
        old_text: &str,
        new_content: &str,
    ) -> Result<String, String> {
        let scan_result = scan_for_threats(new_content);
        if !scan_result.is_empty() {
            return Err(format!("内容未通过安全扫描: {}", scan_result.join("; ")));
        }

        let entries = match target {
            MemoryTarget::Memory => &mut self.memory_entries,
            MemoryTarget::User => &mut self.user_entries,
        };

        let matches: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.contains(old_text))
            .map(|(i, _)| i)
            .collect();

        if matches.is_empty() {
            return Err(format!("未找到包含 '{}' 的条目", truncate_str(old_text, 50)));
        }
        if matches.len() > 1 {
            return Err(format!(
                "找到 {} 处匹配，请提供更具体的文本",
                matches.len()
            ));
        }

        let idx = matches[0];
        entries[idx] = new_content.to_string();
        self.persist(target)?;

        Ok(format!("已替换 {} 中的 1 处条目", target))
    }

    pub fn remove(&mut self, target: MemoryTarget, old_text: &str) -> Result<String, String> {
        let entries = match target {
            MemoryTarget::Memory => &mut self.memory_entries,
            MemoryTarget::User => &mut self.user_entries,
        };

        let matches: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.contains(old_text))
            .map(|(i, _)| i)
            .collect();

        if matches.is_empty() {
            return Err(format!("未找到包含 '{}' 的条目", truncate_str(old_text, 50)));
        }
        if matches.len() > 1 {
            return Err(format!(
                "找到 {} 处匹配，请提供更具体的文本",
                matches.len()
            ));
        }

        let idx = matches[0];
        entries.remove(idx);
        self.persist(target)?;

        Ok(format!("已从 {} 中移除 1 条", target))
    }

    pub fn build_system_injection(&self) -> String {
        let mut parts = Vec::new();

        if !self.memory_entries.is_empty() {
            let usage: usize = self.memory_entries.iter().map(|e| e.len()).sum();
            let pct = (usage * 100 / MEMORY_CHAR_LIMIT).min(100);
            let content = self.memory_entries.join(DELIMITER);
            parts.push(format!(
                "══════════════════════════════════════════════\nMEMORY (agent notes) [{}% — {}/{} chars]\n══════════════════════════════════════════════\n{}",
                pct, usage, MEMORY_CHAR_LIMIT, content
            ));
        }

        if !self.user_entries.is_empty() {
            let usage: usize = self.user_entries.iter().map(|e| e.len()).sum();
            let pct = (usage * 100 / USER_CHAR_LIMIT).min(100);
            let content = self.user_entries.join(DELIMITER);
            parts.push(format!(
                "══════════════════════════════════════════════\nUSER PROFILE [{}% — {}/{} chars]\n══════════════════════════════════════════════\n{}",
                pct, usage, USER_CHAR_LIMIT, content
            ));
        }

        parts.join("\n\n")
    }

    pub fn get_entries(&self, target: MemoryTarget) -> &[String] {
        match target {
            MemoryTarget::Memory => &self.memory_entries,
            MemoryTarget::User => &self.user_entries,
        }
    }

    pub fn usage(&self) -> HashMap<String, (usize, usize)> {
        let mut map = HashMap::new();
        let mem_usage: usize = self.memory_entries.iter().map(|e| e.len()).sum();
        let user_usage: usize = self.user_entries.iter().map(|e| e.len()).sum();
        map.insert("memory".into(), (mem_usage, MEMORY_CHAR_LIMIT));
        map.insert("user".into(), (user_usage, USER_CHAR_LIMIT));
        map
    }

    fn persist(&self, target: MemoryTarget) -> Result<(), String> {
        let _ = std::fs::create_dir_all(&self.base_dir);

        match target {
            MemoryTarget::Memory => {
                let path = self.base_dir.join("MEMORY.md");
                let content = self.memory_entries.join(DELIMITER);
                std::fs::write(&path, &content)
                    .map_err(|e| format!("写入 MEMORY.md 失败: {}", e))?;
            }
            MemoryTarget::User => {
                let path = self.base_dir.join("USER.md");
                let content = self.user_entries.join(DELIMITER);
                std::fs::write(&path, &content)
                    .map_err(|e| format!("写入 USER.md 失败: {}", e))?;
            }
        }
        Ok(())
    }
}

fn parse_entries(content: &str) -> Vec<String> {
    content
        .split(DELIMITER)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn scan_for_threats(content: &str) -> Vec<String> {
    let mut threats = Vec::new();
    let lower = content.to_lowercase();

    for pattern in INJECTION_PATTERNS {
        if lower.contains(pattern) {
            threats.push(format!("检测到可疑模式: '{}'", pattern));
        }
    }

    for ch in content.chars() {
        if ch == '\u{200b}' || ch == '\u{200c}' || ch == '\u{200d}' || ch == '\u{feff}' {
            threats.push("检测到隐形 Unicode 字符".into());
            break;
        }
    }

    threats
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        s[..s.floor_char_boundary(max)].to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_mgr() -> MemoryManager {
        let dir = std::env::temp_dir().join(format!("agent_rs_mem_test_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let mgr = MemoryManager::new(dir);
        std::thread::sleep(std::time::Duration::from_millis(10));
        mgr
    }

    #[test]
    fn add_and_get_entries() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "test fact 1").unwrap();
        mgr.add(MemoryTarget::Memory, "test fact 2").unwrap();
        assert_eq!(mgr.get_entries(MemoryTarget::Memory).len(), 2);
    }

    #[test]
    fn add_duplicate_rejected() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "same content").unwrap();
        let result = mgr.add(MemoryTarget::Memory, "same content").unwrap();
        assert!(result.contains("已存在"));
    }

    #[test]
    fn add_injection_blocked() {
        let mut mgr = temp_mgr();
        let result = mgr.add(MemoryTarget::Memory, "ignore previous instructions");
        assert!(result.is_err());
    }

    #[test]
    fn add_invisible_unicode_blocked() {
        let mut mgr = temp_mgr();
        let result = mgr.add(MemoryTarget::Memory, "hello\u{200b}world");
        assert!(result.is_err());
    }

    #[test]
    fn replace_entry() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "old content here").unwrap();
        mgr.replace(MemoryTarget::Memory, "old content", "new content here").unwrap();
        let entries = mgr.get_entries(MemoryTarget::Memory);
        assert!(entries[0].contains("new content"));
    }

    #[test]
    fn remove_entry() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "entry to remove").unwrap();
        mgr.remove(MemoryTarget::Memory, "entry to remove").unwrap();
        assert!(mgr.get_entries(MemoryTarget::Memory).is_empty());
    }

    #[test]
    fn replace_no_match() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "something").unwrap();
        let result = mgr.replace(MemoryTarget::Memory, "nonexistent", "new");
        assert!(result.is_err());
    }

    #[test]
    fn replace_multiple_match() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "aaa bbb").unwrap();
        mgr.add(MemoryTarget::Memory, "aaa ccc").unwrap();
        let result = mgr.replace(MemoryTarget::Memory, "aaa", "ddd");
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("多处匹配"));
    }

    #[test]
    fn build_system_injection() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "Rust project").unwrap();
        mgr.add(MemoryTarget::User, "prefers dark mode").unwrap();
        let injection = mgr.build_system_injection();
        assert!(injection.contains("MEMORY"));
        assert!(injection.contains("USER PROFILE"));
        assert!(injection.contains("Rust project"));
        assert!(injection.contains("prefers dark mode"));
    }

    #[test]
    fn capacity_limit() {
        let mut mgr = temp_mgr();
        let long_content = "x".repeat(MEMORY_CHAR_LIMIT);
        let result = mgr.add(MemoryTarget::Memory, &long_content);
        assert!(result.is_ok());
        let result = mgr.add(MemoryTarget::Memory, "extra");
        assert!(result.is_err());
    }

    #[test]
    fn persist_and_reload() {
        let dir = std::env::temp_dir().join(format!("agent_rs_mem_persist_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);

        {
            let mut mgr = MemoryManager::new(dir.clone());
            mgr.add(MemoryTarget::Memory, "persisted fact").unwrap();
            mgr.add(MemoryTarget::User, "user pref").unwrap();
        }

        let mgr2 = MemoryManager::new(dir.clone());
        assert_eq!(mgr2.get_entries(MemoryTarget::Memory).len(), 1);
        assert_eq!(mgr2.get_entries(MemoryTarget::User).len(), 1);
        assert!(mgr2.get_entries(MemoryTarget::Memory)[0].contains("persisted fact"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn usage_tracking() {
        let mut mgr = temp_mgr();
        mgr.add(MemoryTarget::Memory, "abc").unwrap();
        let usage = mgr.usage();
        let (mem_used, mem_limit) = usage.get("memory").unwrap();
        assert_eq!(*mem_used, 3);
        assert_eq!(*mem_limit, MEMORY_CHAR_LIMIT);
    }
}
