import json
import random
import time
from dataclasses import dataclass, field

import requests

from config import Config
from utils.logger import get_logger

logger = get_logger(__name__)

_RETRIABLE_STATUS_CODES = {429, 500, 502, 503, 504}


class LLMError(Exception):
    pass


@dataclass
class TokenUsage:
    prompt_tokens: int = 0
    completion_tokens: int = 0
    total_tokens: int = 0

    def add(self, other: "TokenUsage") -> None:
        self.prompt_tokens += other.prompt_tokens
        self.completion_tokens += other.completion_tokens
        self.total_tokens += other.total_tokens


@dataclass
class ToolCall:
    id: str
    name: str
    arguments: dict


@dataclass
class LLMResponse:
    content: str | None
    tool_calls: list[ToolCall] | None
    raw_message: dict = field(default_factory=dict)
    usage: TokenUsage = field(default_factory=TokenUsage)


class LLMClient:
    def __init__(self, config: Config):
        self._config = config
        self._url = f"{config.api_base_url}/chat/completions"
        self._headers = {
            "Authorization": f"Bearer {config.api_key}",
            "Content-Type": "application/json",
        }
        self._total_usage = TokenUsage()

    @property
    def total_usage(self) -> TokenUsage:
        return self._total_usage

    def chat(self, messages: list[dict], tools: list[dict] | None = None) -> LLMResponse:
        payload: dict = {
            "model": self._config.model,
            "messages": messages,
            "temperature": self._config.temperature,
        }
        if tools:
            payload["tools"] = tools
            payload["tool_choice"] = "auto"

        max_attempts = self._config.max_retries + 1
        last_error: Exception | None = None

        for attempt in range(max_attempts):
            try:
                response = requests.post(
                    self._url,
                    headers=self._headers,
                    json=payload,
                    timeout=(10, self._config.timeout),
                )

                if response.status_code in _RETRIABLE_STATUS_CODES:
                    last_error = LLMError(f"API returned {response.status_code}")
                    wait = self._backoff_time(attempt, response)
                    logger.warning(
                        "API %d, retry %.1fs (%d/%d)",
                        response.status_code, wait, attempt + 1, max_attempts,
                    )
                    time.sleep(wait)
                    continue

                response.raise_for_status()
                data = response.json()
                return self._parse_response(data)

            except requests.exceptions.Timeout as e:
                last_error = e
                wait = self._backoff_time(attempt)
                logger.warning("Timeout, retry %.1fs (%d/%d)", wait, attempt + 1, max_attempts)
                time.sleep(wait)

            except requests.exceptions.ConnectionError as e:
                last_error = e
                wait = self._backoff_time(attempt)
                logger.warning("Connection error, retry %.1fs (%d/%d)", wait, attempt + 1, max_attempts)
                time.sleep(wait)

            except requests.exceptions.HTTPError as e:
                raise LLMError(
                    f"HTTP error {response.status_code}: {response.text[:500]}"
                ) from e

            except json.JSONDecodeError as e:
                raise LLMError(f"Invalid JSON in API response: {e}") from e

            except requests.exceptions.RequestException as e:
                raise LLMError(f"Request failed: {e}") from e

        raise LLMError(f"Failed after {self._config.max_retries} retries: {last_error}")

    def _backoff_time(self, attempt: int, response: requests.Response | None = None) -> float:
        if response is not None and response.status_code == 429:
            retry_after = response.headers.get("Retry-After")
            if retry_after:
                try:
                    return float(retry_after)
                except ValueError:
                    pass
        return min(2 ** attempt + random.uniform(0, 1), 60)

    def _parse_response(self, data: dict) -> LLMResponse:
        choices = data.get("choices")
        if not choices or not isinstance(choices, list):
            raise LLMError("API response missing or empty 'choices'")

        message = choices[0].get("message")
        if not message or not isinstance(message, dict):
            raise LLMError("API response missing 'message' in first choice")

        content: str | None = message.get("content")
        tool_calls: list[ToolCall] | None = None

        if message.get("tool_calls"):
            tool_calls = []
            for tc in message["tool_calls"]:
                raw_args = tc.get("function", {}).get("arguments", "{}")
                try:
                    args = json.loads(raw_args)
                except json.JSONDecodeError:
                    args = {"_raw": raw_args}
                tool_calls.append(ToolCall(
                    id=tc.get("id", ""),
                    name=tc.get("function", {}).get("name", "unknown"),
                    arguments=args,
                ))

        usage_data = data.get("usage") or {}
        usage = TokenUsage(
            prompt_tokens=usage_data.get("prompt_tokens", 0),
            completion_tokens=usage_data.get("completion_tokens", 0),
            total_tokens=usage_data.get("total_tokens", 0),
        )
        self._total_usage.add(usage)

        logger.debug(
            "Token usage: prompt=%d completion=%d total=%d",
            usage.prompt_tokens, usage.completion_tokens, usage.total_tokens,
        )

        return LLMResponse(
            content=content,
            tool_calls=tool_calls,
            raw_message=message,
            usage=usage,
        )
