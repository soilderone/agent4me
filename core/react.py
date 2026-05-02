from dataclasses import dataclass, field

from llm.client import LLMResponse


@dataclass
class ToolCallInfo:
    name: str
    arguments: dict
    tool_call_id: str


@dataclass
class ReActStep:
    thought: str
    tool_calls: list[ToolCallInfo] = field(default_factory=list)
    observations: list[str] = field(default_factory=list)

    @property
    def is_final(self) -> bool:
        return len(self.tool_calls) == 0

    @property
    def action(self) -> str | None:
        return self.tool_calls[0].name if self.tool_calls else None

    @property
    def action_input(self) -> dict | None:
        return self.tool_calls[0].arguments if self.tool_calls else None

    @property
    def tool_call_id(self) -> str | None:
        return self.tool_calls[0].tool_call_id if self.tool_calls else None


def build_system_prompt(
    tool_schemas: list[dict],
    user_preferences: str | None = None,
) -> str:
    tool_list = "\n".join(
        f"- {s['function']['name']}: {s['function']['description']}"
        for s in tool_schemas
    )

    prefs_section = ""
    if user_preferences:
        prefs_section = f"\n## 用户偏好\n\n{user_preferences}\n"

    return f"""你是一个智能助手，通过工具调用和逐步推理来解决问题。

## 工作方式（ReAct 模式）

每一步你有两种选择：

1. **调用工具**：当你需要获取信息、执行计算或完成操作时，调用合适的工具。
   - 先在内容中表达你的思考（为什么调用此工具），再发起工具调用。
   - 收到工具结果后，分析结果并决定下一步。

2. **给出最终答案**：当你已有足够信息可以回答用户时，直接输出答案，不要调用工具。
{prefs_section}
## 可用工具

{tool_list}

## 注意事项

- 不确定事实时，优先使用工具验证，不要猜测。
- 每次可以调用一个或多个工具，等待结果后再决定下一步。
- 如果工具返回错误，分析错误原因，尝试调整参数重试或换用其他方法。
- 最终答案要简洁、直接，回答用户的实际问题。
- 当你不确定如何继续时，使用 recall_memory 工具查看是否有相关的历史信息。
- 如果用户提到了关于自身的偏好或信息，主动使用 save_memory 工具保存。
"""


def build_reflection_prompt(error: str, tool_name: str) -> str:
    return (
        f"工具 '{tool_name}' 执行失败，错误信息：{error}\n"
        "请分析失败原因并决定下一步：\n"
        "1. 如果是参数问题，修正参数后重试\n"
        "2. 如果是工具本身的问题，尝试使用其他方法\n"
        "3. 如果无法解决，向用户说明情况并给出替代建议"
    )


def build_degradation_prompt(steps_taken: int) -> str:
    return (
        f"已执行 {steps_taken} 步推理但尚未完成任务。\n"
        "请基于目前已获得的信息，给出一个尽可能有帮助的部分回答，"
        "并说明还需要什么额外信息才能完全解决问题。"
    )


def parse_react_step(response: LLMResponse) -> ReActStep:
    thought = response.content or ""

    if not response.tool_calls:
        return ReActStep(thought=thought)

    tool_calls = [
        ToolCallInfo(
            name=tc.name,
            arguments=tc.arguments,
            tool_call_id=tc.id,
        )
        for tc in response.tool_calls
    ]

    return ReActStep(thought=thought, tool_calls=tool_calls)
