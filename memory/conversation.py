from __future__ import annotations

from typing import Callable

from utils.logger import get_logger

logger = get_logger(__name__)


class ConversationMemory:
    """
    短期对话记忆，滑动窗口 + 可选摘要压缩。
    index 0 始终保留 system prompt。
    当消息数接近上限时，自动调用 summarizer 对旧消息做摘要压缩。
    """

    def __init__(self, max_messages: int = 20):
        self._max = max_messages
        self._summary_threshold = max(int(max_messages * 0.75), 4)
        self._messages: list[dict] = []
        self._summarizer: Callable[[list[dict]], str] | None = None

    def set_system_prompt(self, prompt: str) -> None:
        if self._messages and self._messages[0]["role"] == "system":
            self._messages[0]["content"] = prompt
        else:
            self._messages.insert(0, {"role": "system", "content": prompt})

    def set_summarizer(self, fn: Callable[[list[dict]], str]) -> None:
        self._summarizer = fn

    def add(self, role: str, content: str, **extra) -> None:
        message: dict = {"role": role, "content": content}
        message.update(extra)
        self._messages.append(message)
        self._trim()

    def add_raw(self, message: dict) -> None:
        self._messages.append(message)
        self._trim()

    def get_messages(self) -> list[dict]:
        return list(self._messages)

    def clear(self) -> None:
        system = [m for m in self._messages if m["role"] == "system"]
        self._messages = system

    def message_count(self) -> int:
        return len(self._messages)

    def _trim(self) -> None:
        if len(self._messages) > self._summary_threshold and self._summarizer:
            self._summarize_old()

        while len(self._messages) > self._max:
            for i, msg in enumerate(self._messages):
                if msg["role"] != "system":
                    self._messages.pop(i)
                    break
            else:
                break

    def _summarize_old(self) -> None:
        system_msgs = [m for m in self._messages if m["role"] == "system"]
        non_system = [m for m in self._messages if m["role"] != "system"]

        if len(non_system) <= 4:
            return

        cutoff = len(non_system) // 2
        old_msgs = non_system[:cutoff]
        recent_msgs = non_system[cutoff:]

        try:
            summary_text = self._summarizer(old_msgs)  # type: ignore
            summary_msg = {"role": "assistant", "content": f"[对话摘要] {summary_text}"}
            self._messages = system_msgs + [summary_msg] + recent_msgs
            logger.info("Summarized %d old messages into a summary block", len(old_msgs))
        except Exception as e:
            logger.warning("Failed to summarize old messages: %s", e)
