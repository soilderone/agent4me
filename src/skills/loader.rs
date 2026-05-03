use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};

use crate::error::{AgentError, Result};
use crate::skills::types::{Skill, SkillMetadata, SkillScope};

const SKILL_FILE: &str = "SKILL.md";

#[derive(Debug, Clone)]
pub struct SkillSummary {
    pub name: String,
    pub description: String,
    pub category: String,
    pub activated: bool,
    pub token_estimate: usize,
}

pub struct SkillLoader {
    discovered: HashMap<String, SkillMetadata>,
    activated: HashMap<String, Skill>,
    search_dirs: Vec<PathBuf>,
    skills_dir: PathBuf,
}

impl SkillLoader {
    pub fn new() -> Self {
        let search_dirs = Self::default_search_dirs();
        let skills_dir = PathBuf::from(".agent-rs/skills");
        Self {
            discovered: HashMap::new(),
            activated: HashMap::new(),
            search_dirs,
            skills_dir,
        }
    }

    pub fn with_search_dirs(search_dirs: Vec<PathBuf>) -> Self {
        let skills_dir = search_dirs
            .iter()
            .find(|d| d.to_string_lossy().contains(".agent-rs"))
            .cloned()
            .unwrap_or_else(|| PathBuf::from(".agent-rs/skills"));
        Self {
            discovered: HashMap::new(),
            activated: HashMap::new(),
            search_dirs,
            skills_dir,
        }
    }

    pub fn skills_dir(&self) -> &Path {
        &self.skills_dir
    }

    pub fn discover(&mut self) -> Result<Vec<&SkillMetadata>> {
        self.discovered.clear();

        let global_dirs = self.global_dirs();
        let project_dirs = self.project_dirs();

        for dir in &global_dirs {
            self.scan_dir(dir, SkillScope::Global);
        }

        for dir in &project_dirs {
            self.scan_dir(dir, SkillScope::Project);
        }

        info!("Discovered {} skills", self.discovered.len());
        Ok(self.discovered.values().collect())
    }

    pub fn load(&self, name: &str) -> Result<Skill> {
        let meta = self
            .discovered
            .get(name)
            .ok_or_else(|| AgentError::Other(format!("Skill '{}' not found", name)))?;

        let content = std::fs::read_to_string(&meta.source_path)
            .map_err(|e| AgentError::Other(format!("Failed to read skill '{}': {}", name, e)))?;

        let body = parse_skill_body(&content);

        Ok(Skill {
            metadata: meta.clone(),
            body,
        })
    }

    pub fn activate(&mut self, name: &str) -> Result<String> {
        if self.activated.contains_key(name) {
            return Ok(format!("Skill '{}' 已经激活", name));
        }

        let skill = self.load(name)?;
        let token_est = skill.token_estimate();
        self.activated.insert(name.to_string(), skill);

        info!("Activated skill '{}' (~{} tokens)", name, token_est);
        Ok(format!(
            "Skill '{}' 已激活 ({} tokens). 指令已注入上下文。",
            name, token_est
        ))
    }

    pub fn deactivate(&mut self, name: &str) -> Result<String> {
        if self.activated.remove(name).is_some() {
            info!("Deactivated skill '{}'", name);
            Ok(format!("Skill '{}' 已停用，指令已从上下文移除。", name))
        } else {
            Ok(format!("Skill '{}' 未处于激活状态", name))
        }
    }

    pub fn get_activated(&self) -> &HashMap<String, Skill> {
        &self.activated
    }

    pub fn get_discovered(&self) -> &HashMap<String, SkillMetadata> {
        &self.discovered
    }

    pub fn list_available(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.discovered.is_empty() {
            lines.push("没有发现任何 skill。".to_string());
            lines.push("在以下目录放置 SKILL.md 文件即可添加 skill：".to_string());
            for dir in &self.search_dirs {
                lines.push(format!("  - {}", dir.display()));
            }
            return lines;
        }

        lines.push(format!("可用 Skills ({} 个):", self.discovered.len()));
        lines.push(String::new());

        let mut sorted: Vec<&SkillMetadata> = self.discovered.values().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));

        for meta in &sorted {
            let active_marker = if self.activated.contains_key(&meta.name) {
                " [已激活]"
            } else {
                ""
            };
            let desc = meta.description.as_deref().unwrap_or("(无描述)");
            let category = meta.category.as_deref().unwrap_or("general");
            let scope = match meta.scope {
                SkillScope::Global => "全局",
                SkillScope::Project => "项目",
            };
            lines.push(format!(
                "  {} — {} ({}, {}){}",
                meta.name, desc, category, scope, active_marker
            ));
        }

        lines
    }

    pub fn status(&self) -> Vec<String> {
        let mut lines = Vec::new();

        if self.activated.is_empty() {
            lines.push("当前没有激活的 skill。".to_string());
            if !self.discovered.is_empty() {
                lines.push(format!("使用 skill({{action: \"activate\", name: \"xxx\"}}) 激活。"));
            }
            return lines;
        }

        lines.push(format!("已激活 Skills ({} 个):", self.activated.len()));
        let mut total_tokens = 0;
        for (name, skill) in &self.activated {
            let tokens = skill.token_estimate();
            total_tokens += tokens;
            let desc = skill
                .metadata
                .description
                .as_deref()
                .unwrap_or("");
            lines.push(format!("  {} — {} (~{} tokens)", name, desc, tokens));
        }
        lines.push(format!("\n  总计 ~{} tokens", total_tokens));

        lines
    }

    pub fn build_activated_content(&self) -> Vec<(String, String)> {
        self.activated
            .values()
            .map(|skill| {
                (
                    format!("skill:{}", skill.metadata.name),
                    skill.full_content(),
                )
            })
            .collect()
    }

    pub fn skills_list_summary(&self) -> Vec<SkillSummary> {
        let mut sorted: Vec<&SkillMetadata> = self.discovered.values().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));

        sorted
            .iter()
            .map(|meta| SkillSummary {
                name: meta.name.clone(),
                description: meta.description.clone().unwrap_or_default(),
                category: meta.category.clone().unwrap_or_else(|| "general".into()),
                activated: self.activated.contains_key(&meta.name),
                token_estimate: self
                    .activated
                    .get(&meta.name)
                    .map(|s| s.token_estimate())
                    .unwrap_or(0),
            })
            .collect()
    }

    pub fn skill_view(&self, name: &str) -> Result<String> {
        let skill = self.activated.get(name);
        if let Some(s) = skill {
            return Ok(s.full_content());
        }

        let loaded = self.load(name)?;
        Ok(loaded.full_content())
    }

    pub fn create_skill(&mut self, name: &str, content: &str) -> Result<String> {
        validate_skill_name(name)?;

        let skill_dir = self.skills_dir.join(name);
        std::fs::create_dir_all(&skill_dir)
            .map_err(|e| AgentError::Other(format!("创建目录失败: {}", e)))?;

        let full_content = format!(
            "---\nname: {}\ndescription: Agent-created skill\ncategory: agent-created\ntags: [auto]\n---\n\n{}",
            name, content
        );

        let skill_path = skill_dir.join(SKILL_FILE);
        std::fs::write(&skill_path, &full_content)
            .map_err(|e| AgentError::Other(format!("写入失败: {}", e)))?;

        self.scan_dir(&self.skills_dir, SkillScope::Project);

        info!("Agent created skill '{}'", name);
        Ok(format!("已创建 skill '{}' 并重新扫描", name))
    }

    pub fn patch_skill(&mut self, name: &str, old_string: &str, new_string: &str) -> Result<String> {
        let meta = self
            .discovered
            .get(name)
            .ok_or_else(|| AgentError::Other(format!("Skill '{}' 未找到", name)))?;

        let content = std::fs::read_to_string(&meta.source_path)
            .map_err(|e| AgentError::Other(format!("读取失败: {}", e)))?;

        let count = content.matches(old_string).count();
        if count == 0 {
            return Err(AgentError::Other("未找到匹配内容".into()));
        }
        if count > 1 {
            return Err(AgentError::Other(format!(
                "找到 {} 处匹配，old_string 必须唯一",
                count
            )));
        }

        let new_content = content.replacen(old_string, new_string, 1);
        std::fs::write(&meta.source_path, &new_content)
            .map_err(|e| AgentError::Other(format!("写入失败: {}", e)))?;

        if self.activated.contains_key(name) {
            let _ = self.activate(name);
        }

        Ok(format!("已 patch skill '{}' 中的 1 处内容", name))
    }

    pub fn edit_skill(&mut self, name: &str, content: &str) -> Result<String> {
        let meta = self
            .discovered
            .get(name)
            .ok_or_else(|| AgentError::Other(format!("Skill '{}' 未找到", name)))?;

        std::fs::write(&meta.source_path, content)
            .map_err(|e| AgentError::Other(format!("写入失败: {}", e)))?;

        if self.activated.contains_key(name) {
            let _ = self.activate(name);
        }

        Ok(format!("已全量更新 skill '{}'", name))
    }

    pub fn delete_skill(&mut self, name: &str) -> Result<String> {
        let meta = self
            .discovered
            .get(name)
            .ok_or_else(|| AgentError::Other(format!("Skill '{}' 未找到", name)))?;

        if let Some(parent) = meta.source_path.parent() {
            std::fs::remove_dir_all(parent)
                .map_err(|e| AgentError::Other(format!("删除失败: {}", e)))?;
        }

        self.activated.remove(name);
        self.discovered.remove(name);

        Ok(format!("已删除 skill '{}'", name))
    }

    fn scan_dir(&mut self, dir: &Path, scope: SkillScope) {
        if !dir.exists() {
            return;
        }

        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) => {
                debug!("Cannot read skill dir {}: {}", dir.display(), e);
                return;
            }
        };

        for entry in entries.flatten() {
            let skill_path = entry.path().join(SKILL_FILE);
            if !skill_path.exists() {
                continue;
            }

            match parse_skill_metadata(&skill_path) {
                Ok(mut meta) => {
                    meta.scope = scope;
                    let name = meta.name.clone();

                    let should_insert = match self.discovered.get(&name) {
                        None => true,
                        Some(existing) => {
                            scope == SkillScope::Project
                                && existing.scope == SkillScope::Global
                        }
                    };

                    if should_insert {
                        debug!(
                            "Found skill '{}' at {} ({})",
                            name,
                            skill_path.display(),
                            scope
                        );
                        self.discovered.insert(name, meta);
                    }
                }
                Err(e) => {
                    warn!(
                        "Failed to parse skill at {}: {}",
                        skill_path.display(),
                        e
                    );
                }
            }
        }
    }

    fn default_search_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();

        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".agent-rs").join("skills"));
            dirs.push(home.join(".agents").join("skills"));
            dirs.push(home.join(".claude").join("skills"));
        }

        dirs.push(PathBuf::from(".agent-rs").join("skills"));

        dirs
    }

    fn global_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(home) = dirs::home_dir() {
            dirs.push(home.join(".agent-rs").join("skills"));
            dirs.push(home.join(".agents").join("skills"));
            dirs.push(home.join(".claude").join("skills"));
        }
        dirs
    }

    fn project_dirs(&self) -> Vec<PathBuf> {
        vec![PathBuf::from(".agent-rs").join("skills")]
    }
}

impl Default for SkillLoader {
    fn default() -> Self {
        Self::new()
    }
}

pub fn parse_skill_metadata(path: &Path) -> Result<SkillMetadata> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| AgentError::Other(format!("Cannot read {}: {}", path.display(), e)))?;

    let frontmatter = extract_frontmatter(&content)
        .ok_or_else(|| AgentError::Other(format!("No YAML frontmatter in {}", path.display())))?;

    let mut meta: SkillMetadata = serde_yaml::from_str(&frontmatter)
        .map_err(|e| AgentError::Other(format!("Invalid frontmatter in {}: {}", path.display(), e)))?;

    if meta.name.is_empty() {
        return Err(AgentError::Other(format!(
            "Skill name is empty in {}",
            path.display()
        )));
    }

    validate_skill_name(&meta.name)?;

    meta.source_path = path.to_path_buf();
    Ok(meta)
}

pub fn parse_skill_metadata_from_content(content: &str) -> Result<SkillMetadata> {
    let frontmatter = extract_frontmatter(content)
        .ok_or_else(|| AgentError::Other("No YAML frontmatter in content".to_string()))?;

    let mut meta: SkillMetadata = serde_yaml::from_str(&frontmatter)
        .map_err(|e| AgentError::Other(format!("Invalid frontmatter: {}", e)))?;

    if meta.name.is_empty() {
        return Err(AgentError::Other("Skill name is empty".to_string()));
    }

    validate_skill_name(&meta.name)?;
    Ok(meta)
}

fn extract_frontmatter(content: &str) -> Option<String> {
    let trimmed = content.trim_start();
    if !trimmed.starts_with("---") {
        return None;
    }

    let after_first = &trimmed[3..];
    let start = after_first
        .find(|c: char| !c.is_whitespace())
        .unwrap_or(0);

    let rest = &after_first[start..];
    let end = rest.find("\n---").or_else(|| rest.find("\r\n---"))?;

    Some(rest[..end].to_string())
}

fn parse_skill_body(content: &str) -> String {
    let trimmed = content.trim_start();
    if !trimmed.starts_with("---") {
        return content.to_string();
    }

    let after_first = &trimmed[3..];

    if let Some(body_start) = after_first.find("\n---") {
        let body = &after_first[body_start + 4..];
        return body.trim().to_string();
    }

    if let Some(body_start) = after_first.find("\r\n---") {
        let body = &after_first[body_start + 5..];
        return body.trim().to_string();
    }

    content.to_string()
}

fn validate_skill_name(name: &str) -> Result<()> {
    if name.len() > 64 {
        return Err(AgentError::Other(format!(
            "Skill name '{}' exceeds 64 characters",
            name
        )));
    }

    let valid = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');

    if !valid {
        return Err(AgentError::Other(format!(
            "Skill name '{}' must match [a-z0-9-]",
            name
        )));
    }

    if name.starts_with('-') || name.ends_with('-') {
        return Err(AgentError::Other(format!(
            "Skill name '{}' cannot start or end with '-'",
            name
        )));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_frontmatter_valid() {
        let content = "---\nname: test\ndescription: a test\n---\nBody here";
        let fm = extract_frontmatter(content).unwrap();
        assert!(fm.contains("name: test"));
    }

    #[test]
    fn extract_frontmatter_no_fences() {
        let content = "Just regular text";
        assert!(extract_frontmatter(content).is_none());
    }

    #[test]
    fn parse_body() {
        let content = "---\nname: test\n---\n\n# My Skill\n\nDo stuff.";
        let body = parse_skill_body(content);
        assert!(body.contains("My Skill"));
        assert!(!body.contains("---"));
    }

    #[test]
    fn validate_name_valid() {
        assert!(validate_skill_name("python-pro").is_ok());
        assert!(validate_skill_name("data-science-expert").is_ok());
        assert!(validate_skill_name("a123").is_ok());
    }

    #[test]
    fn validate_name_invalid() {
        assert!(validate_skill_name("Python-Pro").is_err());
        assert!(validate_skill_name("-bad").is_err());
        assert!(validate_skill_name("bad-").is_err());
        assert!(validate_skill_name("has space").is_err());
    }

    #[test]
    fn loader_discover_empty_dir() {
        let dir = std::env::temp_dir().join("agent_test_skills_empty");
        let _ = std::fs::create_dir_all(&dir);
        let mut loader = SkillLoader::with_search_dirs(vec![dir]);
        let result = loader.discover().unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn loader_activate_deactivate() {
        let dir = std::env::temp_dir().join("agent_test_skills_activate");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("test-skill")).unwrap();
        std::fs::write(
            dir.join("test-skill").join("SKILL.md"),
            "---\nname: test-skill\ndescription: a test skill\n---\n\n# Test\n\nDo things.",
        )
        .unwrap();

        let mut loader = SkillLoader::with_search_dirs(vec![dir.clone()]);
        loader.discover().unwrap();
        assert_eq!(loader.get_discovered().len(), 1);

        let msg = loader.activate("test-skill").unwrap();
        assert!(msg.contains("已激活"));

        let skill = loader.get_activated().get("test-skill").unwrap();
        assert!(skill.body.contains("Do things"));

        let msg = loader.deactivate("test-skill").unwrap();
        assert!(msg.contains("已停用"));
        assert!(loader.get_activated().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_overrides_global() {
        let global_dir = std::env::temp_dir().join("agent_test_skills_global");
        let project_dir = std::env::temp_dir().join("agent_test_skills_project");

        let _ = std::fs::remove_dir_all(&global_dir);
        let _ = std::fs::remove_dir_all(&project_dir);

        std::fs::create_dir_all(global_dir.join("my-skill")).unwrap();
        std::fs::write(
            global_dir.join("my-skill").join("SKILL.md"),
            "---\nname: my-skill\ndescription: global version\n---\n\nGlobal content.",
        )
        .unwrap();

        std::fs::create_dir_all(project_dir.join("my-skill")).unwrap();
        std::fs::write(
            project_dir.join("my-skill").join("SKILL.md"),
            "---\nname: my-skill\ndescription: project version\n---\n\nProject content.",
        )
        .unwrap();

        let mut loader = SkillLoader::new();
        loader.search_dirs = vec![global_dir.clone(), project_dir.clone()];

        loader.discover().unwrap();
        let meta = loader.get_discovered().get("my-skill").unwrap();
        assert_eq!(meta.description.as_deref(), Some("project version"));
        assert_eq!(meta.scope, SkillScope::Project);

        let skill = loader.load("my-skill").unwrap();
        assert!(skill.body.contains("Project content"));

        let _ = std::fs::remove_dir_all(&global_dir);
        let _ = std::fs::remove_dir_all(&project_dir);
    }
}
