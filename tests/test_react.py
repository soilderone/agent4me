from core.react import (
    ReActStep,
    ToolCallInfo,
    build_degradation_prompt,
    build_reflection_prompt,
    build_system_prompt,
    parse_react_step,
)
from llm.client import LLMResponse, ToolCall


class TestParseReActStep:
    def test_final_answer_no_tool_calls(self):
        response = LLMResponse(
            content="The answer is 42",
            tool_calls=None,
            raw_message={"role": "assistant", "content": "The answer is 42"},
        )
        step = parse_react_step(response)
        assert step.is_final is True
        assert step.thought == "The answer is 42"
        assert step.action is None
        assert step.action_input is None
        assert step.tool_call_id is None
        assert len(step.tool_calls) == 0

    def test_final_answer_empty_tool_calls(self):
        response = LLMResponse(
            content="Done",
            tool_calls=[],
            raw_message={"role": "assistant", "content": "Done"},
        )
        step = parse_react_step(response)
        assert step.is_final is True

    def test_single_tool_call(self):
        response = LLMResponse(
            content="Let me calculate",
            tool_calls=[
                ToolCall(id="call_1", name="calculator", arguments={"expression": "2+2"}),
            ],
            raw_message={"role": "assistant", "content": "Let me calculate"},
        )
        step = parse_react_step(response)
        assert step.is_final is False
        assert step.action == "calculator"
        assert step.action_input == {"expression": "2+2"}
        assert step.tool_call_id == "call_1"
        assert len(step.tool_calls) == 1

    def test_multiple_tool_calls(self):
        response = LLMResponse(
            content="Let me search and calculate",
            tool_calls=[
                ToolCall(id="call_1", name="search", arguments={"query": "weather"}),
                ToolCall(id="call_2", name="calculator", arguments={"expression": "1+1"}),
            ],
            raw_message={"role": "assistant", "content": "Let me search and calculate"},
        )
        step = parse_react_step(response)
        assert step.is_final is False
        assert len(step.tool_calls) == 2
        assert step.tool_calls[0].name == "search"
        assert step.tool_calls[1].name == "calculator"
        assert step.action == "search"
        assert step.tool_call_id == "call_1"

    def test_none_content(self):
        response = LLMResponse(
            content=None,
            tool_calls=None,
            raw_message={"role": "assistant"},
        )
        step = parse_react_step(response)
        assert step.is_final is True
        assert step.thought == ""


class TestBuildSystemPrompt:
    def test_basic_prompt_contains_tools(self):
        schemas = [
            {
                "type": "function",
                "function": {
                    "name": "calculator",
                    "description": "Calculate math",
                    "parameters": {},
                },
            }
        ]
        prompt = build_system_prompt(schemas)
        assert "calculator" in prompt
        assert "Calculate math" in prompt
        assert "ReAct" in prompt

    def test_with_user_preferences(self):
        prompt = build_system_prompt([], user_preferences="Name: Alice\nLanguage: Chinese")
        assert "Name: Alice" in prompt
        assert "用户偏好" in prompt

    def test_without_user_preferences(self):
        prompt = build_system_prompt([], user_preferences=None)
        assert "用户偏好" not in prompt

    def test_empty_preferences(self):
        prompt = build_system_prompt([], user_preferences="")
        assert "用户偏好" not in prompt


class TestBuildReflectionPrompt:
    def test_reflection_contains_error_info(self):
        prompt = build_reflection_prompt("timeout 30s", "http_request")
        assert "http_request" in prompt
        assert "timeout 30s" in prompt
        assert "分析失败原因" in prompt


class TestBuildDegradationPrompt:
    def test_degradation_contains_steps(self):
        prompt = build_degradation_prompt(5)
        assert "5" in prompt
        assert "部分回答" in prompt


class TestReActStep:
    def test_empty_step_is_final(self):
        step = ReActStep(thought="hello")
        assert step.is_final is True
        assert step.action is None

    def test_step_with_tools_not_final(self):
        step = ReActStep(
            thought="thinking",
            tool_calls=[ToolCallInfo(name="calc", arguments={}, tool_call_id="id1")],
        )
        assert step.is_final is False
        assert step.action == "calc"
        assert step.tool_call_id == "id1"

    def test_backward_compat_properties(self):
        step = ReActStep(
            thought="",
            tool_calls=[
                ToolCallInfo(name="search", arguments={"q": "test"}, tool_call_id="c1"),
                ToolCallInfo(name="calc", arguments={"expr": "1+1"}, tool_call_id="c2"),
            ],
        )
        assert step.action == "search"
        assert step.action_input == {"q": "test"}
        assert step.tool_call_id == "c1"
