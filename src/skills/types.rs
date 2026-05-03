use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillMetadata {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, rename = "allowed-tools")]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub risk: Option<String>,
    #[serde(default)]
    pub source: Option<String>,

    #[serde(skip)]
    pub source_path: PathBuf,
    #[serde(skip)]
    pub scope: SkillScope,
}

impl SkillMetadata {
    pub fn display_line(&self) -> String {
        let desc = self.description.as_deref().unwrap_or("(no description)");
        let scope_icon = match self.scope {
            SkillScope::Global => "[全局]",
            SkillScope::Project => "[项目]",
        };
        let category = self.category.as_deref().unwrap_or("general");
        format!("  {} {} — {} ({})", scope_icon, self.name, desc, category)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillScope {
    Global,
    Project,
}

impl std::fmt::Display for SkillScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SkillScope::Global => write!(f, "global"),
            SkillScope::Project => write!(f, "project"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub metadata: SkillMetadata,
    pub body: String,
}

impl Skill {
    pub fn full_content(&self) -> String {
        format!("# Skill: {}\n\n{}", self.metadata.name, self.body)
    }

    pub fn token_estimate(&self) -> usize {
        (self.body.len() / 4).max(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillAction {
    List,
    Activate,
    Deactivate,
    Status,
    Install,
    Search,
    Update,
    Uninstall,
}

impl SkillAction {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "list" | "ls" => Some(Self::List),
            "activate" | "load" | "on" => Some(Self::Activate),
            "deactivate" | "unload" | "off" => Some(Self::Deactivate),
            "status" | "active" | "info" => Some(Self::Status),
            "install" | "add" => Some(Self::Install),
            "search" | "find" => Some(Self::Search),
            "update" | "upgrade" => Some(Self::Update),
            "uninstall" | "remove" | "rm" => Some(Self::Uninstall),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum InstallSource {
    Clawhub { slug: String },
    Github { owner: String, repo: String, path: Option<String> },
    Url(String),
    Local(PathBuf),
}

impl InstallSource {
    pub fn parse(source: &str) -> Option<Self> {
        if source.starts_with("clawhub:") {
            let slug = source.strip_prefix("clawhub:")?.to_string();
            if !slug.is_empty() {
                return Some(Self::Clawhub { slug });
            }
        }
        if source.starts_with("github:") {
            let rest = source.strip_prefix("github:")?;
            let parts: Vec<&str> = rest.splitn(3, '/').collect();
            if parts.len() >= 2 {
                return Some(Self::Github {
                    owner: parts[0].to_string(),
                    repo: parts[1].to_string(),
                    path: parts.get(2).map(|s| s.to_string()),
                });
            }
        }
        if source.starts_with("http://") || source.starts_with("https://") {
            return Some(Self::Url(source.to_string()));
        }
        let path = PathBuf::from(source);
        if path.exists() {
            return Some(Self::Local(path));
        }
        None
    }

    pub fn display(&self) -> String {
        match self {
            Self::Clawhub { slug } => format!("clawhub:{}", slug),
            Self::Github { owner, repo, path } => {
                match path {
                    Some(p) => format!("github:{}/{}/{}", owner, repo, p),
                    None => format!("github:{}/{}", owner, repo),
                }
            }
            Self::Url(u) => u.clone(),
            Self::Local(p) => p.display().to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallRecord {
    pub name: String,
    pub source: String,
    pub version: Option<String>,
    #[serde(with = "chrono::serde::ts_seconds")]
    pub installed_at: chrono::DateTime<chrono::Local>,
    pub hash: String,
    pub scan_risk: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockFile {
    pub version: u32,
    pub skills: std::collections::HashMap<String, InstallRecord>,
}

impl LockFile {
    pub fn new() -> Self {
        Self {
            version: 1,
            skills: std::collections::HashMap::new(),
        }
    }

    pub fn add_record(&mut self, record: InstallRecord) {
        self.skills.insert(record.name.clone(), record);
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.skills.remove(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&InstallRecord> {
        self.skills.get(name)
    }
}

impl Default for LockFile {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct InstallResult {
    pub name: String,
    pub version: Option<String>,
    pub source: String,
    pub path: PathBuf,
    pub scan_result: ScanResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub safe: bool,
    pub risk_level: RiskLevel,
    pub warnings: Vec<String>,
    pub blocked: Vec<String>,
}

impl ScanResult {
    pub fn safe() -> Self {
        Self {
            safe: true,
            risk_level: RiskLevel::Safe,
            warnings: Vec::new(),
            blocked: Vec::new(),
        }
    }

    pub fn with_warnings(warnings: Vec<String>, risk: RiskLevel) -> Self {
        Self {
            safe: risk < RiskLevel::High,
            risk_level: risk,
            warnings,
            blocked: Vec::new(),
        }
    }

    pub fn blocked(reasons: Vec<String>) -> Self {
        Self {
            safe: false,
            risk_level: RiskLevel::Critical,
            warnings: Vec::new(),
            blocked: reasons,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskLevel {
    Safe,
    Low,
    Medium,
    High,
    Critical,
}

impl std::fmt::Display for RiskLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RiskLevel::Safe => write!(f, "safe"),
            RiskLevel::Low => write!(f, "low"),
            RiskLevel::Medium => write!(f, "medium"),
            RiskLevel::High => write!(f, "high"),
            RiskLevel::Critical => write!(f, "critical"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSearchResult {
    pub name: String,
    pub description: Option<String>,
    pub source: String,
    pub installed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_action_parsing() {
        assert_eq!(SkillAction::from_str("list"), Some(SkillAction::List));
        assert_eq!(SkillAction::from_str("install"), Some(SkillAction::Install));
        assert_eq!(SkillAction::from_str("search"), Some(SkillAction::Search));
        assert_eq!(SkillAction::from_str("update"), Some(SkillAction::Update));
        assert_eq!(SkillAction::from_str("uninstall"), Some(SkillAction::Uninstall));
        assert_eq!(SkillAction::from_str("rm"), Some(SkillAction::Uninstall));
        assert_eq!(SkillAction::from_str("xyz"), None);
    }

    #[test]
    fn install_source_parse_clawhub() {
        let src = InstallSource::parse("clawhub:python-pro").unwrap();
        match src {
            InstallSource::Clawhub { slug } => assert_eq!(slug, "python-pro"),
            _ => panic!("wrong type"),
        }
    }

    #[test]
    fn install_source_parse_github() {
        let src = InstallSource::parse("github:anthropics/skills").unwrap();
        match src {
            InstallSource::Github { owner, repo, path } => {
                assert_eq!(owner, "anthropics");
                assert_eq!(repo, "skills");
                assert!(path.is_none());
            }
            _ => panic!("wrong type"),
        }
    }

    #[test]
    fn install_source_parse_github_with_path() {
        let src = InstallSource::parse("github:anthropics/skills/code-review").unwrap();
        match src {
            InstallSource::Github { owner, repo, path } => {
                assert_eq!(path, Some("code-review".to_string()));
            }
            _ => panic!("wrong type"),
        }
    }

    #[test]
    fn install_source_parse_url() {
        let src = InstallSource::parse("https://example.com/SKILL.md").unwrap();
        match src {
            InstallSource::Url(u) => assert_eq!(u, "https://example.com/SKILL.md"),
            _ => panic!("wrong type"),
        }
    }

    #[test]
    fn risk_level_ordering() {
        assert!(RiskLevel::Safe < RiskLevel::Low);
        assert!(RiskLevel::Low < RiskLevel::Medium);
        assert!(RiskLevel::Medium < RiskLevel::High);
        assert!(RiskLevel::High < RiskLevel::Critical);
    }

    #[test]
    fn lock_file_add_remove() {
        let mut lock = LockFile::new();
        lock.add_record(InstallRecord {
            name: "test".into(),
            source: "clawhub:test".into(),
            version: Some("1.0".into()),
            installed_at: chrono::Local::now(),
            hash: "abc".into(),
            scan_risk: "safe".into(),
        });
        assert!(lock.get("test").is_some());
        assert!(lock.remove("test"));
        assert!(lock.get("test").is_none());
    }
}
