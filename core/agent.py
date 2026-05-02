from config import Config
from core.react import (
    ReActStep,
    build_degradation_prompt,
    build_reflection_prompt,
    build_system_prompt,
    parse_react_step,
)
from llm.client import LLMClient, LLMError
from memory.conversation import ConversationMemory
from memory.storage import LongTermStorage
from tools.base import Tool
from tools.registry import ToolRegistry, ToolResult
from utils.logger import get_logger

logger = get_logger(__name__)


class _SaveMemoryTool(Tool):
    def __init__(self, storage: LongTermStorage):
        self._storage = storage

    @property
    def name(self) -> str:
        return "save_memory"

    @property
    def description(self) -> str:
        return "将重要信息以 key-value 形式保存到长期记忆中，下次对话仍可访问。"

    @property
    def parameters(self) -> dict:
        return {
            "type": "object",
            "properties": {
                "key": {"type": "string", "description": "记忆的键名，如 'user_name'"},
                "value": {"type": "string", "description": "要保存的内容"},
            },
            "required": ["key", "value"],
        }

    def run(self, key: str, value: str) -> str:
        self._storage.save_fact(key, value)
        return f"已保存：{key} = {value}"


class _RecallMemoryTool(Tool):
    def __init__(self, storage: LongTermStorage):
        self._storage = storage

    @property
    def name(self) -> str:
        return "recall_memory"

    @property
    def description(self) -> str:
        return "从长期记忆中搜索之前保存的信息。"

    @property
    def parameters(self) -> dict:
        return {
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "搜索关键词"},
            },
            "required": ["query"],
        }

    def run(self, query: str) -> str:
        results = self._storage.search(query)
        if not results:
            return f"记忆中未找到与 '{query}' 相关的内容"
        lines = [f"{k}: {v}" for k, v in results]
        return "找到以下记忆：\n" + "\n".join(lines)


class Agent:
    def __init__(
        self,
        config: Config,
        llm: LLMClient,
        memory: ConversationMemory,
        storage: LongTermStorage,
        registry: ToolRegistry,
    ):
        self._config = config
        self._llm = llm
        self._memory = memory
        self._storage = storage
        self._registry = registry

        registry.register(_SaveMemoryTool(storage))
        registry.register(_RecallMemoryTool(storage))

        self._update_system_prompt()
        memory.set_summarizer(self._summarize_messages)

    def _update_system_prompt(self) -> None:
        prefs = self._build_user_preferences()
        system_prompt = build_system_prompt(
            self._registry.list_schemas(),
            user_preferences=prefs,
        )
        self._memory.set_system_prompt(system_prompt)

    def _build_user_preferences(self) -> str | None:
        facts = self._storage.list_all()
        if not facts:
            return None
        lines = [f"- {k}: {v}" for k, v in facts.items()]
        return "\n".join(lines)

    def _summarize_messages(self, messages: list[dict]) -> str:
        try:
            msgs_text = []
            for m in messages:
                role = m.get("role", "unknown")
                content = m.get("content", "")
                if content:
                    msgs_text.append(f"[{role}] {content[:300]}")

            if not msgs_text:
                return "（无内容）"

            summary_prompt = "请用中文简洁总结以下对话内容，保留关键信息和结论：\n\n" + "\n".join(msgs_text)
            resp = self._llm.chat(
                messages=[
                    {"role": "system", "content": "你是一个对话总结助手。请简洁地总结对话内容，保留所有重要事实。"},
                    {"role": "user", "content": summary_prompt},
                ],
                tools=None,
            )
            return (resp.content or "（总结失败）").strip()
        except Exception as e:
            logger.warning("Summary generation failed: %s", e)
            return "（历史对话摘要生成失败）"

    def run(self, user_input: str) -> str:
        self._update_system_prompt()
        self._memory.add("user", user_input)

        for step_num in range(1, self._config.max_react_steps + 1):
            logger.info("ReAct step %d/%d", step_num, self._config.max_react_steps)

            try:
                response = self._llm.chat(
                    messages=self._memory.get_messages(),
                    tools=self._registry.list_schemas(),
                )
            except LLMError as e:
                logger.error("LLM call failed: %s", e)
                return f"抱歉，AI 服务暂时不可用：{e}"

            step: ReActStep = parse_react_step(response)

            if step.is_final:
                final_answer = step.thought or ""
                self._memory.add("assistant", final_answer)
                logger.info("Final answer (step %d, %d tokens)", step_num, response.usage.total_tokens)
                return final_answer

            self._memory.add_raw(response.raw_message)

            if len(step.tool_calls) == 1:
                tc = step.tool_calls[0]
                observation = self._registry.execute(tc.name, tc.arguments)
                step.observations = [observation]
                logger.info("Executed tool '%s'", tc.name)
            else:
                calls = [
                    (tc.name, tc.arguments, tc.tool_call_id)
                    for tc in step.tool_calls
                ]
                results: list[ToolResult] = self._registry.execute_batch(calls)
                step.observations = [r.output for r in results]
                logger.info("Executed %d tools in parallel", len(calls))

            for tc, obs in zip(step.tool_calls, step.observations):
                self._memory.add(
                    role="tool",
                    content=obs,
                    tool_call_id=tc.tool_call_id,
                    name=tc.name,
                )

                if self._is_error_observation(obs):
                    reflection = build_reflection_prompt(obs, tc.name)
                    self._memory.add("system", reflection)
                    logger.info("Added reflection for failed tool '%s'", tc.name)

        logger.warning("Max steps (%d) reached", self._config.max_react_steps)
        return self._graceful_degradation(step_num)

    @staticmethod
    def _is_error_observation(obs: str) -> bool:
        error_prefixes = (
            "工具", "执行出错", "执行超时", "参数校验失败",
            "请求失败", "请求超时", "安全限制", "不允许的",
            "计算失败", "文件不存在", "无法打开", "翻译过程中出错",
            "搜索失败",
        )
        return obs.startswith(error_prefixes)

    def _graceful_degradation(self, steps_taken: int) -> str:
        degradation_msg = build_degradation_prompt(steps_taken)
        self._memory.add("system", degradation_msg)

        try:
            response = self._llm.chat(
                messages=self._memory.get_messages(),
                tools=None,
            )
            answer = response.content or ""
            if answer:
                self._memory.add("assistant", answer)
                return answer
        except LLMError as e:
            logger.error("Degradation LLM call failed: %s", e)

        return "抱歉，我在规定步骤内未能完成任务，请尝试更具体地描述你的需求。"

    def get_token_usage(self) -> dict:
        usage = self._llm.total_usage
        return {
            "prompt_tokens": usage.prompt_tokens,
            "completion_tokens": usage.completion_tokens,
            "total_tokens": usage.total_tokens,
        }
