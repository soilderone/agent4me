use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::error::{AgentError, Result};
use crate::tools::base::{Permission, Tool};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct TodoItem {
    id: usize,
    description: String,
    status: TodoStatus,
    priority: TodoPriority,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
enum TodoPriority {
    High,
    Medium,
    Low,
}

pub struct TodoTool {
    items: Arc<Mutex<Vec<TodoItem>>>,
    next_id: Arc<Mutex<usize>>,
}

impl TodoTool {
    pub fn new() -> Self {
        Self {
            items: Arc::new(Mutex::new(Vec::new())),
            next_id: Arc::new(Mutex::new(1)),
        }
    }
}

#[async_trait]
impl Tool for TodoTool {
    fn name(&self) -> &str {
        "todo"
    }

    fn description(&self) -> &str {
        "Manage a task list for planning and tracking progress. Create, update, list, and complete tasks."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["create", "update", "list", "complete", "delete", "clear"],
                    "description": "Action: create=add task, update=change status/priority, list=show all, complete=mark done, delete=remove, clear=remove all"
                },
                "description": {
                    "type": "string",
                    "description": "Task description (create)"
                },
                "id": {
                    "type": "integer",
                    "description": "Task ID (update/complete/delete)"
                },
                "status": {
                    "type": "string",
                    "enum": ["pending", "in_progress", "completed"],
                    "description": "New status (update)"
                },
                "priority": {
                    "type": "string",
                    "enum": ["high", "medium", "low"],
                    "description": "Priority level (create/update)"
                }
            },
            "required": ["action"]
        })
    }

    fn permission(&self) -> Permission {
        Permission::Auto
    }

    fn category(&self) -> &str {
        "planning"
    }

    async fn run(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("list")
            .to_lowercase();

        let mut items = self.items.lock().await;

        match action.as_str() {
            "create" => {
                let desc = args
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if desc.is_empty() {
                    return Ok("错误：任务描述不能为空".to_string());
                }

                let priority = parse_priority(
                    args.get("priority").and_then(|v| v.as_str()).unwrap_or("medium"),
                );

                let mut id_gen = self.next_id.lock().await;
                let id = *id_gen;
                *id_gen += 1;
                items.push(TodoItem {
                    id,
                    description: desc.to_string(),
                    status: TodoStatus::Pending,
                    priority,
                });

                Ok(format!("已创建任务 #{}: {} ({:?} 优先级)", id, desc, priority))
            }
            "update" => {
                let id = args.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let item = items
                    .iter_mut()
                    .find(|i| i.id == id)
                    .ok_or_else(|| AgentError::Other(format!("任务 #{} 不存在", id)))?;

                if let Some(status) = args.get("status").and_then(|v| v.as_str()) {
                    item.status = parse_status(status);
                }
                if let Some(pri) = args.get("priority").and_then(|v| v.as_str()) {
                    item.priority = parse_priority(pri);
                }

                Ok(format!("已更新任务 #{}", id))
            }
            "complete" => {
                let id = args.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let item = items
                    .iter_mut()
                    .find(|i| i.id == id)
                    .ok_or_else(|| AgentError::Other(format!("任务 #{} 不存在", id)))?;
                item.status = TodoStatus::Completed;
                Ok(format!("已完成任务 #{}: {}", id, item.description))
            }
            "delete" => {
                let id = args.get("id").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let before = items.len();
                items.retain(|i| i.id != id);
                if items.len() < before {
                    Ok(format!("已删除任务 #{}", id))
                } else {
                    Ok(format!("任务 #{} 不存在", id))
                }
            }
            "clear" => {
                items.clear();
                Ok("已清除所有任务".to_string())
            }
            "list" | _ => {
                if items.is_empty() {
                    return Ok("任务列表为空。使用 create 添加任务。".to_string());
                }

                let pending: Vec<&TodoItem> = items
                    .iter()
                    .filter(|i| !matches!(i.status, TodoStatus::Completed))
                    .collect();
                let completed: Vec<&TodoItem> = items
                    .iter()
                    .filter(|i| matches!(i.status, TodoStatus::Completed))
                    .collect();

                let mut lines = vec![format!("任务列表 ({} 个, {} 完成)", items.len(), completed.len())];

                if !pending.is_empty() {
                    lines.push(String::new());
                    lines.push("进行中:".to_string());
                    for item in &pending {
                        let status_icon = match item.status {
                            TodoStatus::InProgress => "⏳",
                            _ => "○",
                        };
                        let pri = format!("{:?}", item.priority).to_lowercase();
                        lines.push(format!(
                            "  {} #{} [{}] {} — {}",
                            status_icon, item.id, pri, item.description, format_status(item.status)
                        ));
                    }
                }

                if !completed.is_empty() {
                    lines.push(String::new());
                    lines.push(format!("已完成 ({}):", completed.len()));
                    for item in &completed {
                        lines.push(format!("  ✓ #{} {}", item.id, item.description));
                    }
                }

                Ok(lines.join("\n"))
            }
        }
    }
}

fn parse_status(s: &str) -> TodoStatus {
    match s {
        "in_progress" => TodoStatus::InProgress,
        "completed" => TodoStatus::Completed,
        _ => TodoStatus::Pending,
    }
}

fn format_status(s: TodoStatus) -> &'static str {
    match s {
        TodoStatus::Pending => "待处理",
        TodoStatus::InProgress => "进行中",
        TodoStatus::Completed => "已完成",
    }
}

fn parse_priority(s: &str) -> TodoPriority {
    match s {
        "high" => TodoPriority::High,
        "low" => TodoPriority::Low,
        _ => TodoPriority::Medium,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn todo_create_and_list() {
        let tool = TodoTool::new();
        tool.run(json!({"action": "create", "description": "Task 1"})).await.unwrap();
        tool.run(json!({"action": "create", "description": "Task 2", "priority": "high"})).await.unwrap();

        let result = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(result.contains("Task 1"));
        assert!(result.contains("Task 2"));
        assert!(result.contains("2 个"));
    }

    #[tokio::test]
    async fn todo_complete() {
        let tool = TodoTool::new();
        tool.run(json!({"action": "create", "description": "Do thing"})).await.unwrap();
        let result = tool.run(json!({"action": "complete", "id": 1})).await.unwrap();
        assert!(result.contains("已完成"));

        let list = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(list.contains("已完成"));
    }

    #[tokio::test]
    async fn todo_delete() {
        let tool = TodoTool::new();
        tool.run(json!({"action": "create", "description": "Delete me"})).await.unwrap();
        tool.run(json!({"action": "delete", "id": 1})).await.unwrap();

        let list = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(list.contains("为空"));
    }

    #[tokio::test]
    async fn todo_clear() {
        let tool = TodoTool::new();
        tool.run(json!({"action": "create", "description": "A"})).await.unwrap();
        tool.run(json!({"action": "create", "description": "B"})).await.unwrap();
        tool.run(json!({"action": "clear"})).await.unwrap();

        let list = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(list.contains("为空"));
    }

    #[tokio::test]
    async fn todo_create_empty() {
        let tool = TodoTool::new();
        let result = tool.run(json!({"action": "create", "description": ""})).await.unwrap();
        assert!(result.contains("错误"));
    }

    #[tokio::test]
    async fn todo_empty_list() {
        let tool = TodoTool::new();
        let result = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(result.contains("为空"));
    }

    #[tokio::test]
    async fn todo_invalid_action() {
        let tool = TodoTool::new();
        let result = tool.run(json!({"action": "foobar"})).await.unwrap();
        assert!(result.contains("为空") || result.contains("列表"));
    }

    #[tokio::test]
    async fn todo_id_increment() {
        let tool = TodoTool::new();
        tool.run(json!({"action": "create", "description": "First"})).await.unwrap();
        tool.run(json!({"action": "create", "description": "Second"})).await.unwrap();
        let list = tool.run(json!({"action": "list"})).await.unwrap();
        assert!(list.contains("#1"));
        assert!(list.contains("#2"));
    }
}
