use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::error::Result;
use crate::skills::installer::SkillInstaller;
use crate::skills::loader::SkillLoader;
use crate::skills::types::{InstallSource, SkillAction};
use crate::tools::base::Tool;

pub struct SkillTool {
    loader: Arc<Mutex<SkillLoader>>,
    cached_description: String,
}

impl SkillTool {
    pub fn new(loader: Arc<Mutex<SkillLoader>>) -> Self {
        let discovered_info = {
            let l = loader.blocking_lock();
            let count = l.get_discovered().len();
            let names: Vec<String> = l.get_discovered().keys().take(8).cloned().collect();
            if count == 0 {
                "(无可用 skill)".to_string()
            } else if count <= 8 {
                format!(
                    "发现 {} 个 skill: {}. 可用操作: list/activate/deactivate/install/search/update/uninstall",
                    count, names.join(", ")
                )
            } else {
                format!(
                    "发现 {} 个 skill (前 {} 个): {}, ... 等. 可用操作: list/activate/deactivate/install/search/update/uninstall",
                    count, names.len(), names.join(", ")
                )
            }
        };

        let desc = format!(
            "管理和使用 Skills（技能包）。支持安装、搜索、激活、停用、卸载。安装源: clawhub:xxx, github:owner/repo, URL。{}",
            discovered_info
        );

        Self {
            loader,
            cached_description: desc,
        }
    }

    #[allow(clippy::new_ret_no_self)]
    pub fn create_with_installer(
        loader: Arc<Mutex<SkillLoader>>,
        skills_dir: PathBuf,
    ) -> (Self, Arc<SkillInstaller>) {
        let tool = Self::new(loader.clone());
        let installer = Arc::new(SkillInstaller::new(skills_dir, loader));
        (tool, installer)
    }
}

#[async_trait]
impl Tool for SkillTool {
    fn name(&self) -> &str {
        "skill"
    }

    fn description(&self) -> &str {
        &self.cached_description
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "activate", "deactivate", "status", "install", "search", "update", "uninstall", "view", "self_edit", "manage_create", "manage_patch", "manage_edit", "manage_delete"],
                    "description": "操作: list=查看所有, activate=激活, deactivate=停用, status=状态, install=安装, search=搜索, update=更新, uninstall=卸载, view=查看完整内容, self_edit=自创建/编辑技能, manage_create=创建新技能, manage_patch=精确替换, manage_edit=全量替换, manage_delete=删除技能"
                },
                "name": {
                    "type": "string",
                    "description": "skill 名称"
                },
                "source": {
                    "type": "string",
                    "description": "安装源 (install 时). 格式: clawhub:slug, github:owner/repo[/path], https://url, /local/path"
                },
                "query": {
                    "type": "string",
                    "description": "搜索关键词 (search 时)"
                },
                "content": {
                    "type": "string",
                    "description": "技能内容 (manage_create/manage_edit 时)"
                },
                "old_string": {
                    "type": "string",
                    "description": "要替换的旧文本 (manage_patch 时)"
                },
                "new_string": {
                    "type": "string",
                    "description": "替换后的新文本 (manage_patch 时)"
                }
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let action_str = args.get("action").and_then(|v| v.as_str()).unwrap_or("list");

        if action_str.starts_with("manage_") {
            return handle_manage(action_str, &args, &self.loader).await;
        }

        if action_str == "view" {
            let mut loader = self.loader.lock().await;
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            return handle_view(&mut loader, name);
        }

        if action_str == "self_edit" {
            let skill_name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");

            if skill_name.is_empty() || content.is_empty() {
                return Ok("错误: name 和 content 不能为空".to_string());
            }

            let skills_dir = self.loader.lock().await.skills_dir().join("skills");
            let _ = std::fs::create_dir_all(&skills_dir);
            let skill_path = skills_dir.join(skill_name);
            let _ = std::fs::create_dir_all(&skill_path);
            let file_path = skill_path.join("SKILL.md");

            return match std::fs::write(&file_path, content) {
                Ok(_) => {
                    let scanner = crate::skills::scanner::SecurityScanner::new();
                    let result = scanner.scan_content(content, "SKILL.md");
                    if !result.safe {
                        let warnings: Vec<String> = result.warnings.iter().take(3).cloned().collect();
                        Ok(format!("Skill '{}' 已创建但有安全警告: {}", skill_name, warnings.join(", ")))
                    } else {
                        Ok(format!("Skill '{}' 已创建/更新 ({} 字符)", skill_name, content.len()))
                    }
                }
                Err(e) => Ok(format!("创建 Skill '{}' 失败: {}", skill_name, e)),
            };
        }

        let action = SkillAction::from_str(action_str).ok_or_else(|| {
            crate::error::AgentError::Other(format!(
                "未知操作 '{}'。可用: list, activate, deactivate, status, install, search, update, uninstall, view, self_edit, manage_create, manage_patch, manage_edit, manage_delete",
                action_str
            ))
        })?;

        let mut loader = self.loader.lock().await;

        match action {
            SkillAction::List => {
                let lines = loader.list_available();
                Ok(lines.join("\n"))
            }
            SkillAction::Activate => {
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if name.is_empty() {
                    return Ok("请指定 skill 名称。示例: {\"action\": \"activate\", \"name\": \"python-pro\"}".to_string());
                }
                loader.activate(name)
            }
            SkillAction::Deactivate => {
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if name.is_empty() {
                    return Ok("请指定 skill 名称。示例: {\"action\": \"deactivate\", \"name\": \"python-pro\"}".to_string());
                }
                loader.deactivate(name)
            }
            SkillAction::Status => {
                let lines = loader.status();
                Ok(lines.join("\n"))
            }
            SkillAction::Install => {
                let source_str = args.get("source").and_then(|v| v.as_str()).unwrap_or("");
                if source_str.is_empty() {
                    return Ok(
                        "请指定安装源。示例:\n\
                         {\"action\": \"install\", \"source\": \"clawhub:python-pro\"}\n\
                         {\"action\": \"install\", \"source\": \"github:anthropics/skills\"}\n\
                         {\"action\": \"install\", \"source\": \"https://example.com/SKILL.md\"}"
                            .to_string(),
                    );
                }

                let source = match InstallSource::parse(source_str) {
                    Some(s) => s,
                    None => {
                        return Ok(format!(
                            "无法解析安装源 '{}'。支持格式: clawhub:slug, github:owner/repo, URL, 本地路径",
                            source_str
                        ))
                    }
                };

                drop(loader);

                let skills_dir = {
                    let l = self.loader.lock().await;
                    l.skills_dir().to_path_buf()
                };

                let installer = SkillInstaller::new(skills_dir, self.loader.clone());
                match installer.install(&source).await {
                    Ok(result) => {
                        let scan_info = if result.scan_result.warnings.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "\n安全扫描: {} ({} 个警告)",
                                result.scan_result.risk_level,
                                result.scan_result.warnings.len()
                            )
                        };
                        Ok(format!(
                            "Skill '{}' 安装成功！来源: {}{}",
                            result.name, result.source, scan_info
                        ))
                    }
                    Err(e) => Ok(format!("安装失败: {}", e)),
                }
            }
            SkillAction::Search => {
                let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
                if query.is_empty() {
                    return Ok("请指定搜索关键词。示例: {\"action\": \"search\", \"query\": \"python\"}".to_string());
                }

                drop(loader);

                let skills_dir = {
                    let l = self.loader.lock().await;
                    l.skills_dir().to_path_buf()
                };

                let installer = SkillInstaller::new(skills_dir, self.loader.clone());
                let results = installer.search(query).await;

                if results.is_empty() {
                    return Ok(format!("未找到与 '{}' 相关的 skill", query));
                }

                let mut lines = vec![format!("搜索 '{}' 结果 ({} 个):", query, results.len())];
                for r in &results {
                    let installed = if r.installed { " [已安装]" } else { "" };
                    let desc = r.description.as_deref().unwrap_or("(无描述)");
                    let source = &r.source;
                    lines.push(format!("  {} ({}) — {}{}", r.name, source, desc, installed));
                }
                Ok(lines.join("\n"))
            }
            SkillAction::Update => {
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                drop(loader);

                let skills_dir = {
                    let l = self.loader.lock().await;
                    l.skills_dir().to_path_buf()
                };

                let installer = SkillInstaller::new(skills_dir, self.loader.clone());
                let results = installer.update(if name.is_empty() { None } else { Some(name) }).await;
                Ok(results.join("\n"))
            }
            SkillAction::Uninstall => {
                let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if name.is_empty() {
                    return Ok("请指定要卸载的 skill 名称。示例: {\"action\": \"uninstall\", \"name\": \"python-pro\"}".to_string());
                }

                drop(loader);

                let skills_dir = {
                    let l = self.loader.lock().await;
                    l.skills_dir().to_path_buf()
                };

                let installer = SkillInstaller::new(skills_dir, self.loader.clone());
                match installer.uninstall(name).await {
                    Ok(msg) => Ok(msg),
                    Err(e) => Ok(format!("卸载失败: {}", e)),
                }
            }
        }
    }
}

fn handle_view(loader: &mut SkillLoader, name: &str) -> Result<String> {
    if name.is_empty() {
        let summaries = loader.skills_list_summary();
        if summaries.is_empty() {
            return Ok("没有发现任何 skill。".into());
        }
        let mut lines = vec![format!("可用 Skills ({} 个):", summaries.len())];
        for s in &summaries {
            let active = if s.activated { " ✓" } else { "" };
            lines.push(format!(
                "  {} — {} ({}){}",
                s.name,
                if s.description.is_empty() { "(无描述)" } else { &s.description },
                s.category,
                active
            ));
        }
        return Ok(lines.join("\n"));
    }
    loader.skill_view(name)
}

async fn handle_manage(
    action: &str,
    args: &Value,
    loader_arc: &Arc<Mutex<SkillLoader>>,
) -> Result<String> {
    let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
    if name.is_empty() {
        return Ok("请指定 skill 名称".to_string());
    }

    let mut loader = loader_arc.lock().await;

    match action {
        "manage_create" => {
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            if content.is_empty() {
                return Ok("请提供技能内容 (content 字段)".to_string());
            }
            loader.create_skill(name, content)
        }
        "manage_patch" => {
            let old = args.get("old_string").and_then(|v| v.as_str()).unwrap_or("");
            let new = args.get("new_string").and_then(|v| v.as_str()).unwrap_or("");
            if old.is_empty() || new.is_empty() {
                return Ok("请提供 old_string 和 new_string".to_string());
            }
            loader.patch_skill(name, old, new)
        }
        "manage_edit" => {
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            if content.is_empty() {
                return Ok("请提供完整的新内容 (content 字段)".to_string());
            }
            loader.edit_skill(name, content)
        }
        "manage_delete" => loader.delete_skill(name),
        _ => Ok(format!("未知管理操作: {}", action)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn skill_tool_list_empty() {
        let dir = std::env::temp_dir().join("agent_test_skill_tool_empty");
        let _ = std::fs::create_dir_all(&dir);
        let mut loader = SkillLoader::with_search_dirs(vec![dir.clone()]);
        loader.discover().unwrap();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(result.contains("没有发现"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn skill_tool_activate_and_status() {
        let dir = std::env::temp_dir().join("agent_test_skill_tool");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("my-skill")).unwrap();
        std::fs::write(
            dir.join("my-skill").join("SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n\n# Test\n\nDo stuff.",
        )
        .unwrap();

        let mut loader = SkillLoader::with_search_dirs(vec![dir.clone()]);
        loader.discover().unwrap();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(json!({"action": "activate", "name": "my-skill"})).await.unwrap();
        assert!(result.contains("已激活"));

        let result = tool.run(json!({"action": "status"})).await.unwrap();
        assert!(result.contains("my-skill"));

        let result = tool.run(json!({"action": "deactivate", "name": "my-skill"})).await.unwrap();
        assert!(result.contains("已停用"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn skill_tool_install_missing_source() {
        let loader = SkillLoader::new();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(json!({"action": "install"})).await.unwrap();
        assert!(result.contains("请指定安装源"));
    }

    #[tokio::test]
    async fn skill_tool_search_missing_query() {
        let loader = SkillLoader::new();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(json!({"action": "search"})).await.unwrap();
        assert!(result.contains("请指定搜索"));
    }

    #[tokio::test]
    async fn skill_tool_unknown_action() {
        let loader = SkillLoader::new();
        let tool = SkillTool::new(Arc::new(Mutex::new(loader)));

        let result = tool.run(json!({"action": "explode"})).await;
        assert!(result.is_err());
    }
}
