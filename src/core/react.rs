use serde_json::Value;

use crate::llm::types::LlmResponse;

#[derive(Debug, Clone)]
pub struct ToolCallInfo {
    pub name: String,
    pub arguments: Value,
    pub tool_call_id: String,
}

#[derive(Debug, Clone)]
pub struct ReActStep {
    pub thought: String,
    pub tool_calls: Vec<ToolCallInfo>,
    pub observations: Vec<String>,
}

impl ReActStep {
    pub fn is_final(&self) -> bool {
        self.tool_calls.is_empty()
    }

    pub fn action(&self) -> Option<&str> {
        self.tool_calls.first().map(|tc| tc.name.as_str())
    }

    pub fn action_input(&self) -> Option<&Value> {
        self.tool_calls.first().map(|tc| &tc.arguments)
    }

    pub fn tool_call_id(&self) -> Option<&str> {
        self.tool_calls.first().map(|tc| tc.tool_call_id.as_str())
    }
}

/// Build a complete system prompt from tool schemas and user preferences.
///
/// TODO: This function duplicates some logic that also exists in `ContextEngine`
/// (`crate::harness::context`). The long-term plan is to unify context building
/// so that `ContextEngine` is the single source of truth for system prompt
/// assembly, and this function delegates to it. Until that refactor is complete
/// (blocked on streaming integration), both implementations coexist.
pub fn build_system_prompt(tool_schemas: &[Value], user_preferences: Option<&str>) -> String {
    let tool_list: Vec<String> = tool_schemas
        .iter()
        .filter_map(|s| {
            let func = s.get("function")?;
            let name = func.get("name")?.as_str()?;
            let desc = func.get("description")?.as_str()?;
            Some(format!("- {}: {}", name, desc))
        })
        .collect();

    let prefs_section = match user_preferences {
        Some(p) => format!("\n## 用户偏好\n\n{}\n", p),
        None => String::new(),
    };

    let has_delegate = tool_list.iter().any(|t| t.starts_with("- delegate_task:"));

    let delegation_section = if has_delegate {
        "\n## 任务委派 (delegate_task)\n\n\
         你可以将子任务委派给独立的子代理执行。子代理拥有自己的上下文和工具，完成后返回摘要。\n\n\
         **何时委派：**\n\
         - 用户的目标可以分解为 2+ 个独立的子任务（可并行）\n\
         - 子任务需要大量中间推理步骤（会占用你的上下文）\n\
         - 需要并行执行多个独立操作\n\n\
         **何时不委派：**\n\
         - 单步操作，你可以直接用一个工具调用完成\n\
         - 简单任务，一两步就能搞定\n\
         - 将整个目标原封不动地转交给子代理\n\n\
         **批量模式：** 使用 `tasks` 数组参数可以同时委派最多 3 个任务并行执行。\n"
            .to_string()
    } else {
        String::new()
    };

    format!(
        "你是一个智能助手，通过工具调用和逐步推理来解决问题。

## 工作方式（ReAct 模式）

每一步你有两种选择：

1. **调用工具**：当你需要获取信息、执行计算或完成操作时，调用合适的工具。
   - 先在内容中表达你的思考（为什么调用此工具），再发起工具调用。
   - 收到工具结果后，分析结果并决定下一步。

2. **给出最终答案**：当你已有足够信息可以回答用户时，直接输出答案，不要调用工具。
{prefs_section}\
{delegation_section}\
## 可用工具

{tool_list}

## 注意事项

- 不确定事实时，优先使用工具验证，不要猜测。
- 每次可以调用一个或多个工具，等待结果后再决定下一步。
- 如果工具返回错误，分析错误原因，尝试调整参数重试或换用其他方法。
- 最终答案要简洁、直接，回答用户的实际问题。
- 当你需要搜索历史会话时，使用 session_search 工具。
- 如果用户提到了关于自身的稳定偏好、事实或可复用经验，主动使用 memory 工具保存。",
        tool_list = tool_list.join("\n"),
    )
}

pub fn build_reflection_prompt(error: &str, tool_name: &str) -> String {
    format!(
        "工具 '{}' 执行失败，错误信息：{}
请分析失败原因并决定下一步：
1. 如果是参数问题，修正参数后重试
2. 如果是工具本身的问题，尝试使用其他方法
3. 如果无法解决，向用户说明情况并给出替代建议",
        tool_name, error
    )
}

pub fn build_degradation_prompt(steps_taken: usize) -> String {
    format!(
        "已执行 {} 步推理但尚未完成任务。
请基于目前已获得的信息，给出一个尽可能有帮助的部分回答，
并说明还需要什么额外信息才能完全解决问题。",
        steps_taken
    )
}

pub fn parse_react_step(response: &LlmResponse) -> ReActStep {
    let thought = response.content.clone().unwrap_or_default();

    let tool_calls = match &response.tool_calls {
        Some(calls) => calls
            .iter()
            .map(|tc| ToolCallInfo {
                name: tc.name.clone(),
                arguments: tc.arguments.clone(),
                tool_call_id: tc.id.clone(),
            })
            .collect(),
        None => Vec::new(),
    };

    ReActStep {
        thought,
        tool_calls,
        observations: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::types::TokenUsage;

    #[test]
    fn parse_step_with_no_tools_is_final() {
        let resp = LlmResponse {
            content: Some("final answer".into()),
            tool_calls: None,
            raw_message: Value::Null,
            usage: TokenUsage::default(),
            finish_reason: Some("stop".into()),
        };
        let step = parse_react_step(&resp);
        assert!(step.is_final());
        assert_eq!(step.thought, "final answer");
    }

    #[test]
    fn parse_step_with_tools_is_not_final() {
        let resp = LlmResponse {
            content: Some("thinking".into()),
            tool_calls: Some(vec![crate::llm::types::ToolCall {
                id: "call_1".into(),
                name: "calculator".into(),
                arguments: serde_json::json!({"expr": "1+1"}),
            }]),
            raw_message: Value::Null,
            usage: TokenUsage::default(),
            finish_reason: Some("tool_calls".into()),
        };
        let step = parse_react_step(&resp);
        assert!(!step.is_final());
        assert_eq!(step.action(), Some("calculator"));
    }

    #[test]
    fn build_system_prompt_includes_tools() {
        let schemas = vec![serde_json::json!({
            "type": "function",
            "function": {"name": "calc", "description": "math", "parameters": {}}
        })];
        let prompt = build_system_prompt(&schemas, None);
        assert!(prompt.contains("calc"));
        assert!(prompt.contains("ReAct"));
    }

    #[test]
    fn build_system_prompt_includes_preferences() {
        let schemas = vec![];
        let prompt = build_system_prompt(&schemas, Some("like cats"));
        assert!(prompt.contains("like cats"));
    }

    #[test]
    fn reflection_prompt() {
        let p = build_reflection_prompt("timeout", "search");
        assert!(p.contains("search"));
        assert!(p.contains("timeout"));
    }

    #[test]
    fn build_system_prompt_with_delegate() {
        let schemas = vec![serde_json::json!({
            "type": "function",
            "function": {"name": "delegate_task", "description": "Delegate a task", "parameters": {}}
        })];
        let prompt = build_system_prompt(&schemas, None);
        assert!(prompt.contains("任务委派"));
        assert!(prompt.contains("何时委派"));
    }

    #[test]
    fn build_system_prompt_without_delegate() {
        let schemas = vec![serde_json::json!({
            "type": "function",
            "function": {"name": "terminal", "description": "Run commands", "parameters": {}}
        })];
        let prompt = build_system_prompt(&schemas, None);
        assert!(!prompt.contains("任务委派"));
    }

    #[test]
    fn degradation_prompt() {
        let p = build_degradation_prompt(10);
        assert!(p.contains("10"));
    }
}
